# Closing the vocabulary gaps found on CAP, MassTransit and Brighter

Date: 2026-12-17. Status: approved approach, design for review.

## Why

Three real libraries went through Keel's circuit (`validation/library/{cap,masstransit,brighter}`).
Each time, part of the verdict came from approximations the vocabulary forced, not from the
code:

- **The first send and the retry pass are one worker.** CAP and Brighter send a message right
  after the commit (CAP's immediate publish, Brighter's `ClearOutbox`) and leave the rest to a
  background pass. Keel has only the relay, so a stopped batch also stops first sends in the
  model, which CAP and Brighter do not do. Both reports carry this over-approximation.
- **`batch_items_isolated` does not say which part of the pass fails.** Brighter isolates each
  send (confirmed by two bench tests) but not the read (the defect of #4878); before #4836 its send
  loop was not isolated either (#4823). One hypothesis cannot be sourced on one part and
  contradicted on the other.
- **Nothing sets a row aside at read time.** PR #4725's `MaxAge` leaves old rows out of the
  sweeper's query. Keel's `gives_up` happens after a failed send, inside the stopped pass, so it
  cannot end the block; the Brighter variant had to model the age limit as a deletion.
- **Message ids are assumed unique.** On PostgreSQL, Brighter drops a second message with an id
  already in the outbox, without an error, while its business write commits (bench
  `duplicate-id`). Keel has one id per operation and cannot say it.

The goal is the same as for the honest semantics (`README.md`, hypotheses): the model must
contain at least the real traces. Each gap becomes vocabulary with a worst case by default.

## Goals

1. A handler step that sends its own outbox row after the commit, outside any batch.
2. Two hypotheses instead of `batch_items_isolated`: one for the read of a batch, one for each
   item's processing.
3. A relay that leaves rows older than an age out of its read, with the age-out as a documented
   behavior that an exception can accept.
4. A hypothesis that message ids are unique per message, with its worst case on the producer and
   on the consumer.
5. The three library models rewritten with the new vocabulary, their reports saying what
   changed and why.

## Non-goals

- No new library, no benchmark, no blind comparison (that is the separate track 2).
- No speed work on the ablation or the state budget (track 3).
- The benchmark-2 encodings stay frozen (`tests/benchmark-2/`); they do not use the changed
  names.
- Synthesis does not propose the new step or the new relay flag: they are latency or retention
  choices, not fixes. In repair, they are part of the current design: removing one is an
  ordinary scored edit (dropping `skips_aged` can be the repair for LIV-01), adding one is never
  proposed (my call).

## Anti-goals

- **No verdict of the catalog or of the reference scenarios changes.** They assert every
  hypothesis today; they assert the new ones too.
- **No new vocabulary that only passes.** Each addition has a worst case that the model explores
  when its hypothesis is not asserted, or a documented behavior that only an exception with a
  source can set aside.
- **The library reports keep their history.** Brighter's report says the study was done with the
  vocabulary frozen; the rewrite is a new section with the new verdicts, not an edit of the old
  ones.

## Approaches

Discussed and chosen in the conversation:

- **Four separate changes, in this order:** first send, batch split, age-out, ids. The first two
  change the library verdicts the most; the age-out builds on the batch split (it ends a
  stopped read); the ids are independent. Chosen.
- *Rejected:* keep `batch_items_isolated` and add only a send-level hypothesis next to it. Its
  meaning would shift from "the whole pass" to "the items", and the three models that cite it as
  contradicted by a read loop would then cite the wrong thing.
- *Rejected:* model the age limit as a deletion (what the Brighter variant does). It turns a row
  kept in the database into a loss, and it cannot represent "no archiver" or an archiver that
  stores.

## Design

### 1. `dispatch`: the handler sends its own row after the commit

- New handler step `{"primitive": "dispatch"}`. Valid only after a `db_commit` with
  `outbox: true` in the same design; validation refuses it otherwise, with the reason.
- Transitions, for the operation's own row while it is `Pending`:
  - send, broker confirms, row marked sent (`[P]`, `Row::Sent`);
  - broker unavailable (when `failures.broker_unavailable`): the send fails, the row stays
    pending, the handler goes on;
  - lost acknowledgement (when `failures.lost_acks`): published, the row stays pending;
  - crash before marking: published, the row stays pending (the usual crash rules apply).
- **`dispatch` is an ordinary last step of the handler** (my call, from the code: Brighter's
  application calls `ClearOutboxAsync` after its commit and before it answers; CAP flushes on
  commit, in the request). A failed dispatch still answers success: the failure is logged, not
  reported. A crash during the dispatch leaves the client without an answer, so with
  `client_retries` the usual crash and retry rules apply, and a retry replays the commit. That
  trace is real; with `commit_replay_is_noop` not asserted it can reject INV-13, INV-04 or INV-08
  because of the dispatch, and that is wanted.
- A blocked batch does not stop `dispatch`: it reads its own row by id. **But** an unreadable
  record read by id fails the same way (Brighter's `ClearOutbox` of the poisoned message): that
  case belongs to the read hypothesis below and stays out of `dispatch`, since the record that
  fails is not one of the modeled operations.
- The relay may pick a row that `dispatch` is still sending: both publish, the message goes out
  twice. This is the real overlap of `ClearOutbox` and the sweeper, and it is now a trace instead
  of only `single_instance(outbox_relay)`.
- Compact notation, describe text, synthesis letter codes: the builder adds them where other
  steps have them (`protocol.rs`, `synthesis.rs`, `recognize.rs`, `migrate.rs` as needed).

### 2. `batch_items_isolated` replaced by `batch_read_isolated` and `batch_process_isolated`

- **`batch_read_isolated`:** "a record that cannot be read does not fail the read of its batch".
  Without it: today's trace. A record that fails at every pass enters the batch; the pass stops,
  no record of the batch advances (`blocked` bit, `model.rs:494-516`).
- **`batch_process_isolated`** (named `batch_send_isolated` in the conversation; "process"
  because a batched consumer applies rather than sends): "an item whose processing fails (its
  send, its apply) does not stop the processing of the items after it".
  Without it: a record that fails at every processing enters the batch; the records the pass
  reaches after it do not advance. The read order is not modeled, so Keel explores every split:
  any pending record may be on either side, and a record committed later may land on either side
  too. Records before it keep advancing.
  - The builder chooses the representation (a per-component bit plus a per-operation "behind"
    mark, chosen nondeterministically at entry and at commit, is one way) and keeps the state
    space small.
- Both apply to every component in `batched`, as today, and affect the same properties
  (LIV-01..LIV-05 by component).
- **The old key is refused** at validation with a message that names the two new ones and what
  each means; problem files are migrated by hand (three library models, tests). The JSON schema,
  MCP schema, skill and README list the two new names.
- The hypothesis text, `worst_case`, `affects` and `applies` follow the patterns in
  `hypotheses.rs`; both are modeled.

### 3. `skips_aged`: a relay that leaves old rows out of its read

- New relay flag `skips_aged` (`{"worker": "outbox_relay", "skips_aged": true}`), meaning the
  relay's read leaves out rows older than an age (PR #4725's `MaxAge`).
- New documented behavior **`relay_skips_aged`** in `exceptions.rs` (it loses work: the row is
  never sent), with `statement`, `in_design` (the relay has the flag) and the usual exception
  handling.
- Transitions, unless the behavior is excepted for the property being checked:
  - **a `Pending` row may age out at any moment** (my call). Keel does not model time, and a row
    can reach its age without any stall: a sweeper slower than the age, or an age at or below the
    sweeper's minimum message age (raised in PR #4725's review). The worst case is any moment;
    the exception is how a model says the age is long enough not to matter. When it ages out: it stays in the outbox, marked so the relay never reads it again
    (`Row::Failed` has that meaning today: held, never sent again; the builder decides between
    reusing it and a distinct `Row::Aged` if labels or INV-03 need it). INV-03 holds: the row is
    still durable.
  - the record that stopped the batch ages out (read-blocked or item-blocked): the block ends.
- **Aging is fair** (it must happen eventually to a row that stays pending). Time passes: a row that stays pending long enough reaches its age. So a
  stopped batch on a relay with `skips_aged` ends in every fair run, and LIV-01 fails through the
  aged rows instead. With `relay_skips_aged` excepted on LIV-01, Keel checks LIV-01 without
  aging: the stopped batch is back, REJECTED, and the counterexample's `until` names the age-out.
  This is what the Brighter #4725 variant needed.
- What becomes of an aged row afterwards stays with the existing workers: an archiver that
  deletes is `outbox_cleanup` with `require_sent: false` (`expiry_before_done`); without it the
  row stays.

### 4. `message_ids_unique`

- **Hypothesis** `message_ids_unique`: "two distinct messages never share an id, or a write
  whose id is already there fails its transaction". Modeled.
- **Applies** when there are at least two operations and the design has a `db_commit` with an
  outbox (producer side) or a consumer with deduplication (consumer side).
- **Worst case without it:**
  - *Producer:* the commit of an operation whose id collides with another operation's row
    commits its decision and effect, and writes no outbox row (`[A, D]` without the row):
    nothing durable left to publish from (INV-03), never published (LIV-01).
  - *Consumer:* a copy whose id collides with another operation's dedup record is taken for a
    duplicate, acknowledged without its effect (LIV-03).
- Labels say which operation it collides with, as the range-marking trace does.
- **In the library models** (my call): where the library generates the id, the hypothesis is
  asserted with that code as its source (CAP's Snowflake ids, MassTransit's `NewId`, to be
  checked by the builder). Where the application chooses it (Brighter: `request.Id`), it is
  asserted **without a source**: the library cannot cause a collision, the application can, so
  the properties it affects are CONDITIONAL on it, named. The `duplicate-id` bench test is cited
  in its note as what a collision does, not as evidence that one happens; it does not go in
  `contradicted_by`.

### Everywhere

- Reference scenarios and the catalog assert `batch_read_isolated`, `batch_process_isolated` and
  `message_ids_unique`; `tests/honest.rs`'s "every hypothesis" checks cover them.
- `README.md` (hypotheses table, worst cases), `plugin/skills/model-codebase/SKILL.md` (how to
  source each one, when to use `dispatch` and `skips_aged`), the MCP schema and its tests.
- Tests for each piece in the style of `tests/batch.rs` and `tests/exceptions.rs`: the trace
  without the hypothesis, the verdict kept with it, validation and JSON round trip.

### The library models

Rewrite each model with the new vocabulary, from its pinned code, and record the change in its
report under a new heading ("Re-run with the vocabulary of 2026-12"):

- **CAP 10.1.0:** `dispatch` after the commit (its immediate publish); the read of the retry
  pass contradicts `batch_read_isolated` (the #1827 loop); the item side as the code shows. The
  over-approximation note goes away if the new verdict shows first sends are no longer stopped.
- **MassTransit 8.5.13:** no `dispatch` (every send goes through the delivery service); the
  blocking oldest outbox is an item that fails every time, so the item hypothesis is the one
  its code bears on. The builder checks which one the code contradicts.
- **Brighter 10.8.2:** `dispatch` (`ClearOutbox`); `batch_read_isolated` contradicted by the read
  loop and the bench; `batch_process_isolated` sourced by the send pipeline and the two
  `poison-*` tests, and by #4836 on master; `message_ids_unique` without a source (Brighter
  drops a duplicate in silence; uniqueness is the application's) unless a source is found.
  The #4725 variant test switches from `outbox_cleanup` to `skips_aged` with `relay_skips_aged`
  excepted, and keeps a second case with the deleting archiver.
- Each model's tests (`tests/library_*.rs`) are updated to the new verdicts; every asserted
  hypothesis keeps a source.

## Left to the builder

- The state representation of the item-level block and of aged rows, as long as the traces
  above exist and the catalog's state counts do not grow beyond what the existing tests allow.
- Exact labels, the compact notation of the new step and flag, and file placement.
- Whether `Row::Failed` serves for aged rows or a new variant is clearer.
- The order of commits inside each of the four pieces.

## Done when

- The four pieces are in, each with its tests; the catalog and reference scenario verdicts are
  unchanged; `fmt`, `clippy -D warnings` and the full suite pass.
- CAP, MassTransit and Brighter are re-run with the new vocabulary, with what changed and why in
  each report.
- The Brighter #4725 variant gets its `until` from `relay_skips_aged`, without modeling a
  deletion.
