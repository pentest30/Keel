# MassTransit v8.5.13: the bus outbox's publication path

The second library run through the same circuit as CAP (`../cap/REPORT.md`): model from the
code, a source for every asserted hypothesis, a fault test for every premise without a source
or contradicted, then a classification of each premise.

The model was re-run with the vocabulary of 2026-12: see the last section.

## The library and the version

- **MassTransit v8.5.13**, tag `v8.5.13`, commit `42e28676e3037acdf496b36b35b959bfe6318802`,
  the NuGet packages of the same version (`bench/Bench.csproj`). v8 is the last
  Apache-licensed line.
- **Path:** the *bus outbox* of `MassTransit.EntityFrameworkCore`, with the PostgreSQL lock
  statements and the RabbitMQ transport, default options.
- **Why this one:** its outbox is a different design from CAP's. CAP sends right after the
  commit on the caller's thread, then retries in a separate pass. MassTransit never sends on the
  caller's thread: a single background loop, `BusOutboxDeliveryService`, delivers everything, in
  order, under a row lock. Wolverine's durable outbox was the other candidate; its path goes
  through a sending agent, circuit breakers and a leader-elected reassignment of envelopes
  between nodes, so it is much longer.

## The path, as the code has it

| Step | Code |
|---|---|
| `Send`/`Publish` from a scope adds an `OutboxState` (once per scope and commit) and an `OutboxMessage` to the caller's `DbContext`; nothing is sent | `EntityFrameworkScopedBusContext.cs:59-81` |
| the caller's `SaveChanges` writes them with the business rows, in one transaction | EF Core's transactional `SaveChanges` |
| after a commit, the next message goes to a new outbox | `EntityFrameworkScopedBusContext.cs:64-71` |
| each pass locks **the oldest** outbox: `ORDER BY "Created" LIMIT 1 FOR UPDATE SKIP LOCKED` | `PostgresLockStatementFormatter.cs:29` |
| in that transaction, the messages are sent in sequence order; each is removed once `Send` returned | `BusOutboxDeliveryService.cs:117-149`, `222-341` |
| sends await the broker's confirmation (publisher confirms on, `AwaitAck` true); a nack or a return is an exception | `ConfigurationHostSettings.cs:28`, `RabbitMqMessageSendContext.cs:19`, `RabbitMqChannelContext.cs:56-63` |
| a send fault ends the outbox's delivery (`break`), and a pass that delivered nothing ends; the loop waits `QueryDelay` and starts again | `BusOutboxDeliveryService.cs:296-302`, `171-186`, `72-98` |
| nothing is ever given up or expired: no retry count is stored; only delivered outboxes are removed | `BusOutboxDeliveryService.cs:61`, `72-98`, `206-220` |

Keel's design (`masstransit.design.json`): `DB_COMMIT[effect+outbox]` and one
`outbox_relay`, confirmed, not giving up, not ordered (`Created` is set before the commit, and
instances skip each other's rows), declared `batched`. No cleanup worker, no consumer (publish
path only).

**`message_ids_unique` (added 2026-12, with the hypothesis).** Keel's worst case without it
is a commit whose outbox row has another message's id, so the insert does nothing and no row is
written. Here the hypothesis is asserted with a source, because the rows the relay reads are not
keyed by an id the application chooses:

- **`OutboxState`.** Keyed by `OutboxId` (`EntityFrameworkOutboxConfigurationExtensions.cs:288-289`).
  The library sets it with `NewId.NextGuid()` in a private field and adds the row as an insert
  (`EntityFrameworkScopedBusContext.cs:45`, `64-77`).
- **`OutboxMessage`.** Keyed by `SequenceNumber`
  (`EntityFrameworkOutboxConfigurationExtensions.cs:324-325`), which no code of the integration
  sets, so the database assigns it (`EntityFrameworkOutboxExtensions.cs:24-61`).
- **`MessageId`.** Defaults to `NewId.Next()` (`MessageSendContext.cs:33-35`), but the
  application can set it. It is a plain column with no unique index
  (`EntityFrameworkOutboxConfigurationExtensions.cs:327`; both unique indexes, `349-354` and
  `367-371`, include `SequenceNumber`), so a repeated `MessageId` is still written.

The consumer side of the hypothesis (the inbox's alternate key on `MessageId, ConsumerId`,
`EntityFrameworkOutboxConfigurationExtensions.cs:245-249`) is outside this model, which has no
consumer.

Unlike CAP, Keel's relay matches the code here without over-approximation: there is no
separate first send, every message goes through the delivery loop, so a stopped loop stops
everything.

## Keel's verdict

`keel verify --problem masstransit.problem.json --protocol-file masstransit.design.json` gives
**REJECTED**:

| Property | Verdict | Why |
|---|---|---|
| INV-01, INV-02, INV-07, INV-08, INV-13 | VERIFIED | they hold with every hypothesis withdrawn |
| INV-03 recoverable publication gap | VERIFIED | rests on `commit_errors_propagate`, `relay_marks_only_sent_rows`, `workers_keep_no_volatile_state`, `single_instance(outbox_relay)`, each with a source |
| INV-05 database-first visibility, INV-06 | VERIFIED | rest on `commit_errors_propagate` (and INV-06 on `workers_keep_no_volatile_state`), with sources |
| LIV-01 eventual publication | REJECTED, contradicted premise | needs `batch_items_isolated`, which the code contradicts: the trace is two commits, then a record that fails at every pass, after which nothing is sent |
| LIV-02, LIV-05 | CONDITIONAL | `fair_progress` has no source |

No exception is declared: MassTransit documents no loss on this path (no give-up, no expiry,
confirms on by default). The LIV-01 counterexample therefore has no `until`: nothing in the
library ends the situation.

Worst case, every hypothesis withdrawn (for information): REJECTED on INV-03, INV-05, INV-06,
LIV-01 and LIV-02.

`tests/library_masstransit.rs` keeps this verdict as a test.

## The premises

The bench (`bench/`, results in `bench/results.txt`) runs MassTransit unmodified against
PostgreSQL 16 and RabbitMQ 4 in Docker. One option differs from the defaults: `QueryDelay`
1 s instead of 5 s.

| Premise | Status | Evidence |
|---|---|---|
| `commit_errors_propagate` | **confirmed by the code** | `Send` only adds entities and returns its task (`EntityFrameworkScopedBusContext.cs:59-81`); the caller's `SaveChanges` is one transaction (EF Core documentation) |
| `relay_marks_only_sent_rows` | **confirmed by the code**, and by a test | removal and position only after a confirmed send (`BusOutboxDeliveryService.cs:281-318`); one outbox per commit, so no late commit behind the position (`EntityFrameworkScopedBusContext.cs:64-77`). `kill-mid-delivery` |
| `workers_keep_no_volatile_state` | **confirmed by the code and by a test** | progress lives in the lock transaction (`BusOutboxDeliveryService.cs:117-149`). `kill-mid-delivery`: a process killed after 3 of 5 confirmed sends loses nothing; the 3 are sent again (8 deliveries, 5 distinct), the documented at-least-once |
| `single_instance(outbox_relay)` | **confirmed by the code, the documentation and a test** | the row lock is held for the whole delivery (`PostgresLockStatementFormatter.cs:29`); the documentation says instances "coexist without a conflict". `two-instances`: two delivery services drain 40 outboxes together (36 and 44 messages), none twice |
| `fair_progress` | **no source; one case confirmed by a test** | `broker-outage`: 5 outboxes committed while the broker is stopped are delivered 2 s after it comes back, without a restart. A finite test does not establish that every step eventually succeeds, so the premise stays without a source |
| `batch_items_isolated` | **contradicted by the code, reproduced** | see below |
| unconfirmed send (design claim, not a hypothesis) | **confirmed by the code and by a test** | `full-queue`: a message the broker nacks stays in the outbox and is delivered once the queue has room |

## The head-of-line block (`batch_items_isolated`)

**What the code does.** Every pass locks the oldest outbox. When a send fails, the delivery of
that outbox stops and the pass ends; the next pass, `QueryDelay` later, locks the same oldest
outbox again. One outbox whose message fails every time therefore stops the delivery of every
later outbox, to every destination, for as long as it stays.

**Reproduced twice.**

- `oversized-message`, a permanent refusal. A 17 MiB message is above RabbitMQ 4's default
  `max_message_size` (16 MiB). RabbitMQ closes the channel at every attempt
  (`PRECONDITION_FAILED - message size 17826798 is larger than configured max size 16777216`).
  For 30 s, none of 3 later outboxes, to another queue, is delivered. Once the oversized outbox
  is deleted by hand, the 3 are delivered within 1 s.
- `full-queue`, a temporary refusal. One queue is full and declared with
  `x-overflow: reject-publish`, so RabbitMQ nacks every publish to it. An outbox to another
  queue waits as long as that queue stays full; once it has room, both are delivered within
  3 s.

**What the documentation promises, and how far.** The sentence, word for word
(`doc/content/3.documentation/3.patterns/11.transactional-outbox.md:31` in MassTransit's
repository at tag `v8.5.8`, commit `c1e5caa9a49ba4e56dbad6ed1b9c8f7843a9dba5`, the last tag that
still carries the documentation; the same sentence is on the current site,
<https://masstransit.massient.com/concepts/outbox>, section "Bus Outbox Behavior"):

> The delivery service uses the _OutboxState_ table to ensure that messages are delivered to
> the broker in the order they were published/sent. The _OutboxState_ table is also used to
> lock messages so that multiple instances of the delivery service can coexist without conflict.

The sentence names no scope. Everything else points to an order **within one outbox**, that is
within one `SaveChanges`:

- `OutboxState` holds one row per outbox, and the position it keeps, `LastSequenceNumber`, is
  per outbox (`BusOutboxDeliveryService.cs:226-231`, `312-318`). The messages of an outbox are
  read in `SequenceNumber` order (lines 54-59), and the delivery stops at the first fault
  (lines 296-302), so a later message of the same outbox never overtakes an earlier one. That
  stop is what the order needs.
- Across outboxes, the code does not keep an order, by design:
  - the second sentence lets several instances run, and each skips the rows the others locked
    (`SKIP LOCKED`, `PostgresLockStatementFormatter.cs:29`);
  - within one instance, the delivery loop runs up to 10 requests at a time, each on its own
    outbox (`BusOutboxDeliveryService.cs:66-70`, `79`; `RequestRateAlgorithm.cs:394-396`). That
    concurrency was added on purpose, to deliver outboxes in parallel (MassTransit/MassTransit
    #5114).
  - `ORDER BY "Created"` only picks which outbox comes next; with several requests or instances,
    outboxes are delivered side by side.
- The consumer outbox's sentence is scoped to one consumer's messages: "delivered to the message
  broker in the order they were produced" (same file, line 47).
- No test of MassTransit checks an order between outboxes. The one test of a send that always
  fails, `Should_not_spin_when_send_repeatedly_fails`
  (`tests/MassTransit.EntityFrameworkCoreIntegration.Tests/ReliableMessaging/BusOutbox_Specs.cs:342-410`,
  after discussion #5768), checks only that the loop backs off instead of spinning; it uses a
  single outbox.
- In discussion #6180, a maintainer describes the design as running in order, about the
  messages of one outbox ("there is no mechanism to track individual messages, by design").

**Classification.** Two things, kept apart:

1. **The block between unrelated outboxes is an implementation choice that the documentation
   does not require.** The documented order holds within an outbox; across outboxes, the code
   already delivers in parallel when it has several requests or instances. The block comes from
   the loop falling back to one request at a time: a request that delivers fewer than 10
   messages halves the request count (`RequestRateAlgorithm.cs:394-396`), and a request stopped
   at the failing outbox delivers none, so the count stays at 1 and every pass starts from that
   outbox. (Read in the code: under a burst, while several requests run, later outboxes may still
   go out until the count falls back to 1. The bench ran at low load, one request.)
2. **A message that can never be delivered has no way out, and stops the whole delivery until it
   is deleted by hand: an undocumented design limit.** No retry count is kept, no dead letter or
   set-aside exists, and the documentation says nothing of this case. Each attempt is logged as a
   send fault (`S-FAULT`), and nothing marks the message undeliverable. Within its own outbox,
   stopping is what the order needs; that it also stops every other outbox is point 1.

Keel's verdict does not depend on the classification: the code stops at the failing record, so
`batch_items_isolated` stays contradicted and LIV-01 REJECTED.

**Upstream.** A search of MassTransit's issues and discussions (read-only) found nothing on this
block. The closest are send faults in a loop for other causes (#5609, #5477, discussion #5768,
whose fix added the back-off) and the delivery order within an outbox (discussion #6180).
MassTransit asks for questions in GitHub Discussions, not issues (README, "GitHub Issues"; the
issue form is for bugs only). A draft, framed as a question, is in
`issues/undeliverable-message-stops-the-bus-outbox.md`; nothing is posted.

## Observed along the way

- **Commits do not wait for the broker.** During the outage, each `SaveChanges` with its
  outbox took at most 89 ms. CAP's commits blocked for 80 to 105 s in the same situation
  (`../cap/REPORT.md`), since CAP sends on the caller's thread.
- **A message without `DestinationAddress` is skipped** with a warning, then removed with its
  outbox (`BusOutboxDeliveryService.cs:246-250`, `320-330`): a loss, but the send path always
  sets the address. Read in the code, not run.

## Limits

- One storage and one transport: PostgreSQL and RabbitMQ. The SQL Server and MySQL lock
  statements also take the oldest outbox (`SqlServerLockStatementFormatter.cs:38`,
  `MySqlLockStatementFormatter.cs:29`); read, not run.
- The consumer side (inbox, consumer outbox) is outside the model.
- Keel's bounds: 2 operations, 1 crash.

## Running it again

```powershell
cd validation/library/masstransit/bench
./run.ps1              # every test
./run.ps1 full-queue   # one test
```

It starts `keel-mt-pg` (port 55433) and `keel-mt-rmq` (port 55673), which stay up afterwards.

## Re-run with the vocabulary of 2026-12

Everything above is the study as it was done. Since then Keel gained four pieces of vocabulary
(`docs/superpowers/specs/2026-12-17-vocabulary-gaps-design.md`): a `dispatch` step, the split of
`batch_items_isolated` into `batch_read_isolated` and `batch_process_isolated`, a relay that
`skips_aged`, and `message_ids_unique`. The model is rewritten with them; the verdicts above are
left as they were.

**The premise lists of the verdict table above predate `message_ids_unique`.** INV-03 and LIV-01
now rest on it too, with a source: see the dated paragraph "`message_ids_unique` (added 2026-12,
with the hypothesis)" in "The path, as the code has it". That paragraph is part of this re-run.

### What changed in the model

- **`masstransit.design.json`:** still `DB_COMMIT[effect+outbox]` and one `outbox_relay`; **no
  `dispatch`**. After the commit, the scope only wakes the delivery service
  (`EntityFrameworkScopedBusContext.cs:51-57`, `66-68`): `BusOutboxNotification.Delivered`
  cancels the `QueryDelay` wait of `WaitForDelivery` (`BusOutboxNotification.cs:44-48`, `20-42`).
  Nothing is sent on the caller's thread. That citation is added to `design.steps[0]`.
- **`masstransit.problem.json`:**
  - `batch_process_isolated` stays contradicted, with the same citations: the oldest-outbox
    lock (`PostgresLockStatementFormatter.cs:29`), the send fault's `break`
    (`BusOutboxDeliveryService.cs:296-302`) and the bench tests `oversized-message` and
    `full-queue`. The block reproduced above is a failure of the processing: the send fails, and
    the messages of the same outbox sent before it are removed and committed (`304`, `312-318`,
    `337-338`), as Keel's worst case for the processing has it ("those before it still do").
  - `batch_read_isolated` is **contradicted, by reading the delivery loop**. The messages of the
    locked outbox are read (`BusOutboxDeliveryService.cs:230-232`), then each one's `Headers` and
    `Properties` are deserialized (`244`) before the per-message `try` (`253-302`). A message that
    cannot be deserialized throws out of the delivery: the lock transaction is rolled back and the
    exception rethrown (`161-165`), so the removals of the messages already sent from that
    outbox are undone and no record of the pass advances. The loop retries the pass for every
    exception, up to 1000 times, 3 s to 30 s apart (`Retry.cs:133-137`;
    `BusOutboxDeliveryService.cs:61`, `79`), then logs it and starts again (`94-97`), and every
    new pass locks the same oldest outbox (`PostgresLockStatementFormatter.cs:29`). The record:
    `Headers` and `Properties` are parsed as JSON (`OutboxMessage.cs:75-95`,
    `SerializerContextExtensions.cs:90-106`, `SystemTextJsonMessageSerializer.cs:127-128`), so text
    that is not JSON throws at every pass. MassTransit writes both with its own serializer, from a
    case-insensitive dictionary (`EntityFrameworkOutboxExtensions.cs:50-57`,
    `SerializerContextExtensions.cs:75-88`), so no row it wrote was found that throws there: only
    a row written or changed outside it. This was read, not run: no bench test, no issue.
  - `message_ids_unique`: asserted with its four sources since the hypothesis was added
    (paragraph above); unchanged here, each citation read again.
  - `skips_aged` does not apply. The lock statement takes the oldest outbox whatever its age
    (`PostgresLockStatementFormatter.cs:29`), and the messages query filters on the outbox and the
    position only (`BusOutboxDeliveryService.cs:54-59`). A message's `ExpirationTime` only becomes
    the time-to-live of its send (`OutboxMessageSendPipe.cs:51-52`).
  - The note of the bench test `two-instances` now gives the split of `bench/results.txt`
    (36 and 44 messages); it gave the split of an earlier run.
- **`bench/Program.cs`:** the comments of `oversized-message` and `full-queue` name
  `batch_process_isolated`; no line moved, so the cited ranges hold.

### What each piece changes

**No dispatch, so nothing to undo.** In Brighter and CAP the dispatch removed an
over-approximation: a stopped batch no longer stopped first sends. Here there is no first send
outside the delivery loop, so a stopped loop does stop everything, as `oversized-message` showed
(3 later outboxes, to another queue, never delivered while the oversized one stays). LIV-01's
counterexample needs no crash and no failed send before the stop.

**The read and the processing are told apart.** LIV-01 needs both, and the pinned code
contradicts both. The two map onto MassTransit's two ways out of a delivery: a deserialization
failure leaves by an exception and rolls back the whole outbox (the read), a send fault leaves by
the `break` and keeps what was sent before it (the processing).

- With every citation, LIV-01 is REJECTED **on the read**, the first contradicted premise Keel
  reports. The trace is the one of the frozen vocabulary: `op1: DB_COMMIT commits [A, D, outbox
  row]`, `op2: DB_COMMIT commits [A, D, outbox row]`, then `BATCH: a record that fails at every
  pass enters the outbox relay's batch; the pass stops at it, and no record of the batch
  advances`.
- Before this re-run (the model as the split of `batch_items_isolated` and the addition of
  `message_ids_unique` left it), LIV-01 was REJECTED **on the processing**, with the trace `op1:
  DB_COMMIT commits [A, D, outbox row]`, `op2: DB_COMMIT rolls back`, the processing stall, `op1:
  its record sorts after the failing record`, and `batch_read_isolated` was needed without a
  source. The verdict does not move; its headline citation does, from the block the bench
  reproduced to a code reading. The reproduced block is still there, as the contradicted
  processing premise with its citations and its own trace
  (`the_oldest_outbox_lock_contradicts_batch_process_isolated`).
- Without the read's citations, LIV-01 is REJECTED on the processing, as before the re-run
  (`without_the_read_citations_the_bench_block_still_rejects`). Without any citation, it is
  CONDITIONAL, both premises needed and without a source.

**The id premise.** `message_ids_unique` is needed by INV-03 and LIV-01: without it, a second
operation whose id collides commits its business write and writes no outbox row (`op2: DB_COMMIT
commits [A, D]; its outbox row has op1's id: the insert does nothing, no row`). The rows the relay
reads are keyed by an `OutboxId` the library makes and a `SequenceNumber` the database assigns,
so it is sourced, and INV-03 stays VERIFIED. With the model as it was before the hypothesis had a
source, INV-03 was CONDITIONAL on it.

### The new verdict

`keel verify --problem masstransit.problem.json --protocol-file masstransit.design.json`:
**REJECTED**, the same verdict per property as above.

| Property | As above | Same model, Keel of 2026-12 before the rewrite | Rewritten model |
|---|---|---|---|
| INV-01, INV-02, INV-07, INV-08, INV-13 | VERIFIED | VERIFIED | VERIFIED |
| INV-03 | VERIFIED | CONDITIONAL, `message_ids_unique` needed, no source | VERIFIED; `message_ids_unique` needed, source |
| INV-05, INV-06 | VERIFIED | VERIFIED | VERIFIED |
| LIV-01 | REJECTED on `batch_items_isolated` | REJECTED on `batch_process_isolated`; `batch_read_isolated` and `message_ids_unique` needed, no source | REJECTED on `batch_read_isolated`; `batch_process_isolated` needed, contradicted; `message_ids_unique` needed, source |
| LIV-02, LIV-05 | CONDITIONAL on `fair_progress` | same | same |

"Same model" is the problem file of the study with only `batch_items_isolated` renamed
`batch_process_isolated`, the rename the split made.

The ablation of the rewritten model, every hypothesis asserted, then one withdrawn at a time (the
hypotheses that are `-` everywhere are left out: `commit_replay_is_noop`, `commit_outcome_known`,
`broker_keeps_accepted`, `consumer_redelivers_failures`, `single_instance(consumer)`). It is the
same as before this re-run; only the support of `batch_read_isolated` changed:

| | commit_errors_propagate | message_ids_unique | relay_marks_only_sent_rows | workers_keep_no_volatile_state | batch_read_isolated | batch_process_isolated | fair_progress | single_instance(outbox_relay) |
|---|---|---|---|---|---|---|---|---|
| INV-03 | needed | needed | needed | unmodeled | - | - | - | unmodeled |
| INV-05 | needed | - | - | - | - | - | - | - |
| INV-06 | needed | - | - | unmodeled | - | - | - | - |
| LIV-01 | needed | needed | needed | unmodeled | **needed** | **needed** | unmodeled | unmodeled |
| LIV-02 | needed | - | - | unmodeled | - | - | unmodeled | - |
| LIV-05 | - | - | - | unmodeled | - | - | unmodeled | - |

States, every hypothesis asserted / every hypothesis withdrawn (information) / ablation runs:

| Model | Baseline | Worst case | Runs |
|---|---|---|---|
| As above | 674 | 19,744 | 27 |
| Same model, Keel of 2026-12 before the rewrite | 674 | 71,552 | 42 |
| Rewritten model | 674 | 71,552 | 42 |

Every run is complete; the largest with pairs, without `commit_errors_propagate` and
`batch_process_isolated`, is 8,222 states. A citation changes the support of a premise, not the
graph, so the rewrite leaves the counts as they were. After the branch's final review, a
collision records which operation's row took the id, so the runs without `message_ids_unique`
grow (the worst case is now 72,488 states); the verdicts and every premise are unchanged.

Since the engine `model/4` (2026-12-24), a response can also be lost when a write was swallowed or an
id collided: the worst case has 130,140 states, and the largest run with pairs, without
`commit_outcome_known` and `commit_errors_propagate`, 9,799. The verdicts and every premise are
unchanged.

### Limits of the re-run

- The contradiction of `batch_read_isolated` was read, not run, and its trigger is narrower than
  the processing's: a message whose headers or properties are not JSON, which MassTransit does not
  write itself. The bench was not run again.
- The read of the message rows by EF Core (`BusOutboxDeliveryService.cs:230-232`) is outside the
  per-message `try` too; it is not cited as a failure source, since no row was found that fails
  it.
- As for the processing (point 1 of the classification above), several concurrent requests may
  still deliver later outboxes while the count of requests falls back to 1; the code was read at
  one request, as the bench ran.
- The consumer side is still outside the model, so the inbox half of `message_ids_unique` is not
  used.
- When a message throws out of the delivery (`244`), the messages of the same outbox sent before
  it are already on the broker, but their removals (`304`, saved only at `338`) are rolled back
  with the lock transaction (`161-165`): each retried pass sends them again.

`cargo test --release --test library_masstransit` checks the verdict, each batch premise with its
trace, the id premise, and that the design has no dispatch and no age-out.
