# Vocabulary gaps (dispatch, batch split, age-out, message ids) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add four pieces of vocabulary to Keel (a `dispatch` step, `batch_read_isolated` / `batch_process_isolated` instead of `batch_items_isolated`, a relay that `skips_aged` rows, `message_ids_unique`), each with its worst case by default, then re-run the CAP, MassTransit and Brighter models with them.

**Architecture:** Each hypothesis is a variant of `Hypothesis` (`src/hypotheses.rs`) whose absence adds transitions in `src/model.rs`; each documented loss is a `Behavior` (`src/exceptions.rs`) that an exception can set aside. The new step is a `Step` variant (`src/protocol.rs`) handled in `model.rs::handler`. Catalog scenarios assert `Hypothesis::ALL` (`src/catalog.rs:481`), so new hypotheses are asserted there automatically and catalog verdicts must not move.

**Tech Stack:** Rust 2024 crate `keel`, serde/serde_json, `cargo test --release`.

**Spec:** `docs/superpowers/specs/2026-12-17-vocabulary-gaps-design.md`

## Global Constraints

- Worst case by default: every new trace exists unless its hypothesis is asserted or its behavior is excepted.
- No verdict of the catalog or the reference scenarios changes (`tests/honest.rs::the_catalog_states_every_hypothesis_and_keeps_its_verdict` and the catalog tests stay green unchanged).
- The benchmark-2 encodings under `tests/benchmark-2/` are not edited.
- Synthesis never proposes `dispatch` or `skips_aged`; repair may remove them (a scored edit), never adds them.
- `batch_items_isolated` is refused with a message naming `batch_read_isolated` and `batch_process_isolated`.
- Library reports keep their history: the re-run is a new section "Re-run with the vocabulary of 2026-12", not an edit of earlier verdicts.
- Every commit message ends with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. Never `git stash`; never push or merge without the user.
- `cargo fmt --check` and `cargo clippy --release --all-targets -- -D warnings` pass at the end of every task.

## Review Focus

1. **The old key in an evidence or contradiction map** (`"assumes.batch_items_isolated"`, `contradicted_by.batch_items_isolated`): a user upgrading expects a clear refusal naming the new keys, not a silent ignore. Test in Task 1.
2. **`dispatch` placed before the outbox commit, or in a design without one**: expected a validation error with the reason. Test in Task 2.
3. **`skips_aged` on an `ordered` relay**: an aged earlier row must not hold later rows of the aggregate forever (head-of-line moves on, as for `gives_up`). Test in Task 3.
4. **`message_ids_unique` with one operation**: no collision trace, the hypothesis does not apply. Test in Task 4.
5. **A batched consumer** (not only a relay) under `batch_process_isolated`: the items behind the failing one wait, the others are applied. Test in Task 1.

---

### Task 1: Split `batch_items_isolated` into `batch_read_isolated` and `batch_process_isolated`

**Files:**
- Modify: `src/hypotheses.rs`, `src/model.rs`, `src/mcp/schema.rs`, `README.md`, `plugin/skills/model-codebase/SKILL.md`
- Modify (mechanical key migration only, verdicts re-examined in Tasks 5-7): `validation/library/{cap,masstransit,brighter}/*.problem.json`, `tests/library_{cap,masstransit,brighter}.rs`, `tests/batch.rs`
- Test: `tests/batch.rs`

**Interfaces:**
- Produces: `Hypothesis::BatchReadIsolated` (key `batch_read_isolated`), `Hypothesis::BatchProcessIsolated` (key `batch_process_isolated`); `Hypothesis::BatchItemsIsolated` removed. `State.stalled: u16` (component bits, like `blocked`), `Durable.behind: u16` (component bits), `State::is_stalled(c: Component) -> bool`, `State::is_behind(c: Component, e: usize) -> bool`. Labels: read block keeps today's `BATCH:` label; the process block uses `"BATCH: a record that fails at every processing enters the {c}'s batch; the records the pass reaches after it do not advance"` and `"{op}: its record sorts after the failing record in the {c}'s batch"`.

- [ ] **Step 1: Write the failing tests** in `tests/batch.rs`:
  - `the_read_block_stops_the_whole_batch`: outbox design with `batched: [outbox_relay]`, every hypothesis but `batch_read_isolated` → LIV-01 REJECTED, trace contains the read `BATCH:` label.
  - `the_process_block_stops_only_what_sorts_after_it`: every hypothesis but `batch_process_isolated` → LIV-01 REJECTED, trace contains the process `BATCH:` label and a `sorts after the failing record` step; and a run where some operation is still published after the block exists (search the graph or assert the lasso's prefix publishes one op while another is stuck, with 2 operations).
  - `a_batched_consumer_holds_only_the_items_behind`: consumer in `batched`, every hypothesis but `batch_process_isolated` → LIV-03 REJECTED.
  - `the_old_name_is_refused_with_the_new_ones`: parsing a problem with `"assumes": ["batch_items_isolated"]`, with `"evidence": {"assumes.batch_items_isolated": [...]}` and with `"contradicted_by": {"batch_items_isolated": [...]}` each fails, and the error contains both `batch_read_isolated` and `batch_process_isolated`.
  - Rename the existing `tests/batch.rs` uses of `BatchItemsIsolated` to `BatchReadIsolated` (their expectations are the read block's).

- [ ] **Step 2: Run** `cargo test --release --test batch` → fails to compile on the new variants.

- [ ] **Step 3: Implement.**
  - `hypotheses.rs`: replace the variant in the enum, `ALL` (size 33), `key`, `statement` (spec §2 texts), `modeled` (both), `worst_case`, `applies` (both: `d.batched.iter().any(|c| c.in_design(d))`), `affects` (both `&[Liv01, Liv02, Liv03, Liv04, Liv05]`). In `Deserialize` and `parse` callers, map `"batch_items_isolated"` to an error: `"'batch_items_isolated' was split: batch_read_isolated (a record that cannot be read does not fail the read of its batch) and batch_process_isolated (an item whose processing fails does not stop the items after it)"`. Make sure the evidence-key check (`src/evidence.rs::check_problem`) reports the same message for `assumes.batch_items_isolated`.
  - `model.rs`: the existing block at `model.rs:494-516` keys on `BatchReadIsolated`. Add, without `BatchProcessIsolated`: per batched component not stalled, a non-fair transition setting the `stalled` bit; while stalled, per operation not yet behind and whose work for that component is still pending, a non-fair transition setting its `behind` bit. Worker and consumer actions skip an operation that is behind for their component (next to the existing `is_blocked` checks at `model.rs:518-528`). Before the stall, `behind` is all zero, so the state space of designs without `batched` is unchanged.
  - Migrate the three library problem files and their tests: `batch_items_isolated` → `batch_read_isolated` (CAP, Brighter: read loops) and → `batch_process_isolated` for MassTransit only if its cited code is the delivery of one outbox (read `masstransit.problem.json` notes; the delivery service sends outboxes one after the other, so `batch_process_isolated` is expected). Keep each test's verdict assertions; adjust only the hypothesis names and the expected label text.
  - Docs: README hypotheses table and worst cases, SKILL.md (how to source each: cite the read loop for the first, the per-item catch for the second), MCP schema text and its enumeration test.

- [ ] **Step 4: Run** `cargo test --release --test batch --test library_cap --test library_masstransit --test library_brighter --test honest --lib` → all pass.

- [ ] **Step 5: Commit** `Split batch_items_isolated into the read and the processing of a batch`.

---

### Task 2: `dispatch`, the handler's own send after the commit

**Files:**
- Modify: `src/protocol.rs` (enum, `describe`, `validate`, `required_capabilities`), `src/model.rs::handler`, `src/synthesis.rs` (letter code, never generated), `src/repair.rs` (removable, never added), plus every exhaustive `match` on `Step` the compiler points to (`recognize.rs`, `migrate.rs`, `report.rs`, `bundle.rs` as needed), `README.md`, `SKILL.md`, `src/mcp/schema.rs`
- Test: create `tests/dispatch.rs`

**Interfaces:**
- Consumes: nothing from Task 1.
- Produces: `Step::Dispatch` (serde `{"primitive": "dispatch"}`), describe text `"DISPATCH(own outbox row)"`, synthesis letter `"D"` only if free (else builder picks). Labels: `"DISPATCH own outbox row -> broker, ACK received [P]"`, `"DISPATCH fails: broker unavailable (row stays pending)"`, `"DISPATCH own outbox row -> broker, ACK lost (row stays pending)"`.

- [ ] **Step 1: Write the failing tests** in `tests/dispatch.rs`, on the catalog's outbox design with `dispatch` appended after its `db_commit`, `db_first_problem()` (every hypothesis asserted):
  - `dispatch_publishes_without_the_relay`: a trace exists where an operation is published with the relay never having run (find a state with `published > 0` reached only through `DISPATCH` labels; or assert LIV-01 VERIFIED and that `DISPATCH ... ACK received` appears in the explored labels).
  - `a_stopped_read_does_not_stop_dispatch`: with `batched: [outbox_relay]` and `batch_read_isolated` withdrawn, a run publishes every operation through `dispatch` (LIV-01's counterexample, if any, starts with a failed dispatch: assert the trace contains `DISPATCH fails` or `ACK lost` before the `BATCH:` step).
  - `dispatch_and_the_relay_can_both_send`: with `dedup: none` and `at_most_once_effect`, INV-04 REJECTED, trace contains both a `DISPATCH` and a `RELAY` step for the same operation.
  - `a_crash_in_dispatch_lets_the_client_retry`: `client_retries` on, `commit_replay_is_noop` withdrawn → INV-13 REJECTED with a crash at `DISPATCH` in the trace.
  - Review Focus 2: `dispatch_needs_an_earlier_outbox_commit`: `steps: [dispatch, db_commit{outbox}]` and a design without an outbox commit both fail `Protocol::validate` with a message containing `dispatch`.
  - `synthesis_never_proposes_dispatch`: no candidate of `keel::synthesis` (the public entry the catalog tests use) contains `Step::Dispatch`.

- [ ] **Step 2: Run** `cargo test --release --test dispatch` → compile failure.

- [ ] **Step 3: Implement** `Step::Dispatch` in `model.rs::handler`: acts on `s.durable[e].outbox == Row::Pending` only (else it just advances); ACK → `publish()`, `Row::Sent`, advance; broker unavailable → advance, row pending (the handler answers success); lost ack (`p.failures.lost_acks`) → `publish()`, advance, row pending. Crashes come from the existing crash transition, which already applies at any `pc`. Not gated by `blocked`/`stalled`. Validation per Review Focus 2. Synthesis: never emitted. Repair: a design's `Dispatch` can be removed by the existing step-removal edits; check `MAX_REPAIR_STEPS` still covers designs with it.

- [ ] **Step 4: Run** `cargo test --release --test dispatch --test honest --test repair --lib` → pass.

- [ ] **Step 5: Commit** `Add dispatch: the handler sends its own outbox row after the commit`.

---

### Task 3: `skips_aged` and the `relay_skips_aged` behavior

**Files:**
- Modify: `src/protocol.rs` (`Worker::OutboxRelay { skips_aged: bool }` with `#[serde(default, skip_serializing_if = "std::ops::Not::not")]`, `describe`), `src/exceptions.rs` (`Behavior::RelaySkipsAged`, key `relay_skips_aged`, `statement`: `"the outbox relay leaves out of its read a row older than an age, and never sends it"`, `in_design`: relay with the flag), `src/model.rs`, `src/synthesis.rs`, `src/repair.rs`, docs
- Test: create `tests/aged.rs`

**Interfaces:**
- Consumes: Task 1's `stalled`, `behind`, `blocked` and their bits.
- Produces: `Behavior::RelaySkipsAged`. Labels: `"{op}: its outbox row ages out: the relay leaves it out of its read (row kept, never sent)"` and `"BATCH: the failing record in the {c}'s batch ages out; the pass reads past it"`.

- [ ] **Step 1: Write the failing tests** in `tests/aged.rs` (outbox design, relay with `skips_aged: true`, every hypothesis asserted unless said):
  - `an_aged_row_is_kept_but_never_sent`: LIV-01 REJECTED, trace ends with the age-out label; INV-03 VERIFIED (the row is still durable).
  - `with_the_exception_the_row_is_sent`: LIV-01 excepted for `relay_skips_aged` with a source → LIV-01 VERIFIED, `exceptions` lists `relay_skips_aged`.
  - `aging_ends_a_stopped_read`: `batched: [outbox_relay]`, `batch_read_isolated` withdrawn, exception `relay_skips_aged` on LIV-01 → LIV-01 REJECTED with a non-empty `until` naming `relay_skips_aged` (the Brighter #4725 shape, without `outbox_cleanup`).
  - Review Focus 3: `an_aged_row_does_not_hold_its_aggregate`: `ordered: true`, `per_key_order`, two operations on one key: after the first row ages out, the second is still published (LIV-01 for op2 holds once op1 is excepted; or `earlier_unpublished` ignores aged rows).
  - `synthesis_never_proposes_skips_aged`.

- [ ] **Step 2: Run** `cargo test --release --test aged` → fails.

- [ ] **Step 3: Implement** in `model.rs`, unless `p.excepts(Behavior::RelaySkipsAged)`: for a relay with the flag, per `Pending` row a **fair** transition to the aged state (reuse `Row::Failed` unless a distinct `Row::Aged` is clearer; `earlier_unpublished` already skips `Row::Failed`), and while the relay is `blocked` or `stalled` a **fair** transition clearing its bit (and the `behind` bits for it). Aging being fair is the spec's call: a row that stays pending eventually ages. Check that `verify.rs`'s `until` computation lists `relay_skips_aged` in the stopped cycle. Repair may drop the flag (a scored edit) and never sets it.

- [ ] **Step 4: Run** `cargo test --release --test aged --test exceptions --test batch --test honest` → pass.

- [ ] **Step 5: Commit** `Add skips_aged: a relay that leaves aged rows out of its read`.

---

### Task 4: `message_ids_unique`

**Files:**
- Modify: `src/hypotheses.rs`, `src/model.rs` (the `db_commit` arm near `model.rs:661`, the consumer at `model.rs:1280`), docs, MCP schema
- Test: create `tests/message_ids.rs`

**Interfaces:**
- Produces: `Hypothesis::MessageIdsUnique` (key `message_ids_unique`, modeled; `applies`: `p.domain.quantities.len() >= 2` and (an outbox `db_commit` or `dedup != None`); `affects`: `&[Inv03, Liv01, Liv03]`). Labels: `"DB_COMMIT commits [A, D]; its outbox row has {other}'s id: the insert does nothing, no row"` and `"CONSUME: its id is {other}'s, already recorded: taken for a duplicate, ACK (no effect)"`.

- [ ] **Step 1: Write the failing tests** in `tests/message_ids.rs`:
  - `a_colliding_outbox_row_is_dropped`: outbox design, two operations, every hypothesis but `message_ids_unique` → INV-03 REJECTED with the producer label.
  - `a_colliding_copy_is_taken_for_a_duplicate`: atomic dedup consumer, `eventual_consumer_effect` → LIV-03 REJECTED with the consumer label.
  - `with_the_hypothesis_nothing_changes`: same designs, every hypothesis → the catalog verdicts.
  - Review Focus 4: `one_operation_has_nothing_to_collide_with`: one operation, hypothesis withdrawn → it is listed as not applicable by `keel ablate` / `Hypothesis::applies` is false.

- [ ] **Step 2: Run** `cargo test --release --test message_ids` → fails.

- [ ] **Step 3: Implement.** Producer: in the `db_commit` arm with `outbox`, when another operation `f` has (or had) an outbox row (`s.durable[f].outbox != Row::Absent` or `p()`), add a non-fair transition committing as usual but leaving `outbox` unwritten. Consumer: with dedup, when another operation's `dedup` is set, add a non-fair transition consuming `e`'s copy as a duplicate (`consumed += 1`, no effect, no dedup record). If per-aggregate grouping (`verify.rs::aggregate_groups`) treats operations as independent, disable it when the hypothesis is not asserted, as `groups_for` does for other cross-operation traces.

- [ ] **Step 4: Run** `cargo test --release --test message_ids --test honest --lib` → pass.

- [ ] **Step 5: Commit** `Add message_ids_unique, on the producer and on the consumer`.

---

### Task 5: Brighter 10.8.2 re-run

**Files:**
- Modify: `validation/library/brighter/brighter.design.json`, `brighter.problem.json`, `REPORT.md`, `tests/library_brighter.rs`
- Source: Brighter at tag 10.8.2 (`d79d5cd7`); a clone may exist under the session scratchpad `libs/b1082`; otherwise `git clone --depth 1 --branch 10.8.2 https://github.com/BrighterCommand/Brighter`.

**Interfaces:** consumes Tasks 1-4.

- [ ] **Step 1: Update the model.** Add `dispatch` after the commit (evidence: `CommandProcessor.cs:1398-1450`, `OutboxProducerMediator.cs:449-514`). `contradicted_by.batch_read_isolated`: the read loop and bench (already migrated in Task 1). Assert `batch_process_isolated` with sources `OutboxProducerMediator.cs:1314-1366`, `1584-1589`, bench `poison-other-topic`/`poison-same-topic`, and #4836 on master (its note says 10.8.2's lookup at `:1321` was outside the pipeline, #4823). Assert `message_ids_unique` **without a source**; note cites `PostgreSqlQueries.cs:16` and bench `duplicate-id` as what a collision does.
- [ ] **Step 2: Update tests.** In `tests/library_brighter.rs`: INV-03 and LIV-01 now list `message_ids_unique` as an unsourced premise; LIV-01's stopped-batch trace no longer stops first sends (assert a `DISPATCH ... ACK received` exists in the explored labels and the counterexample starts with a failed dispatch); the #4725 variant becomes `skips_aged: true` with `relay_skips_aged` excepted on LIV-01, `until` naming it, INV-03 not REJECTED; keep a second case with `outbox_cleanup` `require_sent: false` and `expiry_before_done` on both properties (today's test).
- [ ] **Step 3: Run** `cargo test --release --test library_brighter` → pass; run `keel verify` and `keel ablate` on the model and copy the verdict table and state counts.
- [ ] **Step 4: Report.** New section "Re-run with the vocabulary of 2026-12": what each new piece changes (first sends no longer stopped, read vs processing, the id premise, #4725 as an age-out), the new verdict table, and the earlier sections left as they were.
- [ ] **Step 5: Commit** `Brighter: re-run with dispatch, the batch split, skips_aged and message ids`.

---

### Task 6: CAP 10.1.0 re-run

**Files:** `validation/library/cap/{cap.design.json,cap.problem.json,REPORT.md}`, `tests/library_cap.rs`. Source: tag `v10.1.0`, commit `601a52ac`; clone under scratchpad `libs/cap` if present.

- [ ] **Step 1: Update the model.** The relay that represents the immediate send (`ICapTransaction.PostgreSql.cs:41-56`, `IDispatcher.Default.cs:89-106`) becomes `dispatch`; the relay stays for the retry pass. `batch_read_isolated` contradicted by `IDataStorage.PostgreSql.cs:367-376` (#1827). `batch_process_isolated`: read the retry loop (`IProcessor.NeedRetry.cs`) and cite what isolates or not each send. `message_ids_unique`: source the id generator (Snowflake) if the code generates every id; otherwise unsourced.
- [ ] **Step 2: Update tests and run** `cargo test --release --test library_cap` → pass. The documented exceptions (abandon, expiry, unconfirmed by default) stay.
- [ ] **Step 3: Report.** New section as in Task 5. State whether the over-approximation note ("a stopped batch also stops first sends") is gone, from the new verdict.
- [ ] **Step 4: Commit** `CAP: re-run with dispatch, the batch split and message ids`.

---

### Task 7: MassTransit 8.5.13 re-run, docs check, full suite

**Files:** `validation/library/masstransit/{masstransit.design.json,masstransit.problem.json,REPORT.md}`, `tests/library_masstransit.rs`. Source: tag `v8.5.13`, commit `42e28676`; clone under scratchpad `libs/MassTransit` if present.

- [ ] **Step 1: Update the model.** No `dispatch` (every send goes through the delivery service). Decide from the code which batch hypothesis the oldest-outbox lock contradicts (expected `batch_process_isolated`: one outbox that fails every delivery holds the ones after it) and whether the read is isolated. `message_ids_unique` sourced by `NewId` if MassTransit generates the message id.
- [ ] **Step 2: Update tests and run** `cargo test --release --test library_masstransit` → pass. Report section as in Task 5.
- [ ] **Step 3: Docs check.** `README.md` and `SKILL.md` mention every new name; no remaining `batch_items_isolated` outside the refusal message, the reports' historical sections and `tests/batch.rs::the_old_name_is_refused_with_the_new_ones`: `rg batch_items_isolated` shows only those.
- [ ] **Step 4: Full verification.** `cargo fmt --check`, `cargo clippy --release --all-targets -- -D warnings`, `cargo test --release` (about 15 minutes; run it in the background) → all pass, with the catalog and benchmark-2 tests unchanged.
- [ ] **Step 5: Commit** `MassTransit: re-run with the batch split and message ids`.
