# The log, the change history and the journal in the sketch language: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or
> superpowers:executing-plans to implement this plan task by task. Steps use checkbox (`- [ ]`) syntax.

**Goal:** `read_check`, `append`, `journal`, the projector, the log's expiry, the history relay and its
expiry, the journal projector, relay and expiry are declarations in `library/keel.json`, and the engine
of slice 1 gives the same graph as `src/model.rs` for every design made of them and of slice 1's.

**Architecture:** the library of slice 1 grows; the engine grows by one rule, the store of the
authority (decision 1). Only tests use it: `verify` and the commands keep the Rust model.

**Tech stack:** Rust 2024, `serde_json`. No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-23-declarative-primitives-design.md`, slice 2 ("Then", item 2).
**Model:** `docs/superpowers/plans/2026-12-29-library-outbox.md`.

## Global constraints

- The comparison is on the **ordered list** of steps of each state: label, fairness, next state. Two
  library states never translate to one Rust state. The list of the hypotheses that apply is compared too.
- **No engine rule names a primitive** (`the_engine_names_no_primitive` reads the new names). If one has
  to, the slice stops.
- **At most 3 times the time and twice the memory** of the Rust version. Beyond, the slice stops.
- A difference with the Rust version is a question: fixed in Rust first, in a commit of its own, when Rust
  is wrong; otherwise the slice stops until the maintainer decides.
- `format: 1` files read as before. The frozen files of `cache-aside` are not touched.
- No verdict moves, no command and no report changes. The engine version stays `model/5` unless Rust
  changes.
- These tests add 60 seconds at most to the suite. The long comparisons are `#[ignore]`d, run by hand,
  and their results go in the design.
- Every new shape of declaration goes through `no_hypothesis_is_missed` (`tests/library_engine.rs`).
- Each test says which states it must reach, and checks that it reached them (Task 6): two tests of
  slice 1 stopped too early.

## What the reading of `model.rs` shows

The slice covers three steps of the request and seven workers (`model.rs`, at `59b41a6`):

| Rust | Lines | What it needs that slice 1 does not have |
|---|---|---|
| `Step::ReadCheck` | 894-925 | the store it reads is the authority's, which the design chooses |
| `Step::Append { guard }` | 1078-1130 | a broker record `log`; the deduplication window; a late retry that writes a second record; `A` when the broker decides |
| `Step::Journal { guard }` | 1131-1185 | a store `journal`, its record and its refusal; the same window and late retry |
| `Worker::Projector`, `JournalProjector` | 1529-1540, 1691-1702 | nothing new: one operation in the database |
| `Worker::LogExpiry`, `HistoryExpiry`, `JournalExpiry` | 1541-1552, 1584-1597, 1725-1738 | nothing new: the shape of the outbox cleanup |
| `Worker::HistoryRelay { ordered, positional }` | 1553-1583 | a checkpoint; a positional variant read with `earlier_unconfirmed` |
| `Worker::JournalRelay { ordered, after_projection }` | 1703-1724 | a checkpoint |
| the append window lapsing | 704-717 | an environment element that reads the request's status |

`ordered` is read once for every worker (`model.rs` 1405, `Worker::is_ordered`): the library writes it in
each guard, as the outbox relay does.

The designs: the 10 reference designs that use them, and their weaker forms (every `swallows_errors`,
`acks_failures`), counted 20: `outbox-unchecked`, `listen-to-yourself`, `listen-to-yourself-unchecked`,
`cdc-reconstruction`, `cdc-unsafe-retention`, `cdc-ordered`, `event-sourcing-journal`,
`event-sourcing-journal-db-first`, `event-sourcing-journal-unguarded`, `journal-unsafe-retention`. Two
branches no reference design reaches get a variant of their own: a positional history relay (from
`cdc-ordered`) and an ordered journal relay (from `event-sourcing-journal`). With slice 1's 16, the
comparison runs on 40 designs.

## Decisions to review

**1. The store `read_check` asks is the authority's.** `AUTHORIZE` reads the database, the broker or the
journal, by the design's authority, and is refused by that store's failure (`db_rollback`,
`broker_unavailable`, `journal_unavailable`). Today `asks` names a store of the library.

- *Proposed:* `asks` and `in` accept `authority`. `Setup` gets `authority: String`, the name of a store of
  the library, checked when linking; the engine reads that store's `refuses` and `outcome_known`. It names
  no primitive: `authority` is already a place (variables any operation may write).
- *Alternative:* no engine change, six outcomes in the library (`when: decides_in_broker && ...`, `asks:
  broker`), one per authority and verdict. It costs 4 more outcomes, and the next element that reads the
  authority writes them again.

**2. `read_ok` is not declared.** `Volatile::read_ok` (`model.rs` 175) is written by `AUTHORIZE` and read
nowhere. It holds exactly when the request is running past a `read_check`.

- *Proposed:* the translation of a state (`tests/primitives.rs`) derives it from the position. No variable
  in the library, no change in Rust.
- *Alternatives:* remove the field from Rust (a commit of its own; the graphs do not change, since it is
  derived), or give the library a place for a process's memory, which nothing else needs yet.

**3. Where the new variables live.**

| Variable | Rust | Place proposed | Why |
|---|---|---|---|
| `log` | `Durable::log` | `broker` | the broker's record |
| `journal` | `Durable::journal` | a new store `journal` (`refuses: journal_unavailable`, `outcome_known: send_outcome_known`) | Rust refuses with `journal_unavailable`, and loses the answer under `send_outcome_known` |
| `history_ckpt` | `Durable::history_ckpt` | `database` | written by the second operation of the relay, whose refusal no rule reads: the place changes no graph |
| `journal_ckpt` | `Durable::journal_ckpt` | `journal` | the same |
| `window_lapsed` | `Durable::window_lapsed` | `authority` | read by `append` and by `journal`. The synthesis keeps an append only under the broker's authority and a journal only under the journal's (rules S03, S11): the window is always in the authority's store |
| `duplicate_record` | `Durable::dup_entry` | `facts` | read only by INV-11 (`verify.rs` 271); the spec's list of facts names it |

- *Cost if wrong:* a design file that holds both an append and a journal shares one window, as Rust does
  today. Two separate windows would need two variables and a change in Rust.

**4. The answer of an append.** Rust loses it when `append_window() || !send_outcome_known`
(`spec.rs` 304). *Proposed:* the operation's own `outcome_known`,
`!append_dedup_window && append_dedup_unbounded && send_outcome_known`, which reads a setting and two
hypotheses only, as the rule allows.

- **One known difference in the list of hypotheses that apply.** With the failure `append_dedup_window`
  on, the answer is always lost, and no step reads `send_outcome_known`: the library leaves it out, and
  `Hypothesis::applies` lists it for every design that sends. No scenario of the catalogue sets this
  failure, so the designs compared do not show it.
- *Proposed:* as for the shorter lists of slice 1, a test records the difference, Rust does not change, and
  slice 6 changes the reports. The withdrawn hypothesis changes no graph there, so no verdict depends on it.
- *Alternative:* narrow `Hypothesis::applies` in Rust now, in a commit of its own. That moves the
  "depends on" lines of the reports for that failure.

**5. The order of the statements of an append.** Rust marks the order of deliveries after the whole
transition (`mark_stale_deliveries`, with the rank given by `authorize`). The library's `publish(self)` reads
the rank where it is called. *Proposed:* `authorize(self)` before `publish(self)`, as in `db_commit`. A
test where the broker decides with `per_key_order` must show `stale_delivery` set; otherwise this order is
wrong and nothing else sees it.

**6. The speed.** Measured on the candidates of the syntheses `journal` and `journal-db-first`, and on
those of `db-first` and `ordered-db-first` left out of slice 1 that use only slices 1 and 2. Their numbers
are counted in Task 7, before the first measure.

## The order of the steps

Unchanged from slice 1. For a state: for each operation, its request's step or its client; then the crash;
then each worker, for each operation; then, for each operation, the consumer and the environment, in the
order of the file: the append window, then the consumer's dedup record. That is the order of
`successors_of` (`model.rs` 699-731).

## Review focus

- `read_check` under each of the three authorities, and its refusal by each store. *Tasks 1 and 2.*
- The late retry of an append, guarded and not, with its lost answer; the same for a journal, whose
  unguarded retry writes only a fact. *Tasks 3 and 5.*
- The positional history relay: a change held behind an earlier one, its cut, and the two together.
  *Task 4.*
- `stale_delivery` when the broker decides (decision 5). *Task 3.*
- Every test reaches the states it names. *Task 6.*

## Tasks

### Task 1: the store of the authority

**Files:** modify `src/library.rs` (`Setup`, linking), `src/sketch_file/library.rs` (`asks`, `in`); test
`tests/library_engine.rs`.

- [ ] **Tests**, on the test's library, with its own names: a step that `asks: authority` is refused by
  the store `Setup::authority` names, and only by it; its unknown outcome follows that store's
  `outcome_known`; a `Setup` that names no store of the library is refused when linking, with the name; a
  library whose `asks` names neither a store nor `authority` is refused with its path.
- [ ] **`no_hypothesis_is_missed`:** a hypothesis read by the authority's store (`refuses`,
  `outcome_known`), by an operation's own `outcome_known`, and by an environment guard through a derived
  value. Each is listed; each, removed from the reader, makes the test fail (seen once, by hand).
- [ ] Run them: they fail. Implement. Run `cargo test --release --test library_engine --test sketch_file`.
  Expected: all pass.
- [ ] Commit.

### Task 2: the translation, and `read_check`

**Files:** modify `tests/primitives.rs` (`setup`, `state`, `Part`, the designs), `library/keel.json`.

- [ ] Extend the translation: the settings `decides_in_broker`, `decides_in_journal`,
  `journal_unavailable`, `append_dedup_window`; `Setup::authority`; the variables of decision 3;
  `read_ok` derived (decision 2); `Part::has` knows `PROJECT`, `RECONSTRUCT` and `append dedup window`.
- [ ] **Test** `reads_give_the_same_steps`: `outbox-unchecked` and its weaker form, the request's steps
  only, on the 9 scenarios; then `read_check` followed by each of the 32 forms of `db_commit`, under the
  database's authority.
- [ ] Run it: it fails, no `read_check`. Declare it. Expected: it passes.
- [ ] Commit.

### Task 3: the append, the projector, the log's expiry, the window

**Files:** modify `library/keel.json`, `tests/primitives.rs`.

- [ ] **Test** `the_log_gives_the_same_graph`: `listen-to-yourself` and `listen-to-yourself-unchecked`,
  their weaker forms, the 9 scenarios, every hypothesis, each modeled one withdrawn, all withdrawn.
- [ ] **Test** `a_late_retry_gives_the_same_steps`: `append_dedup_window` on, client retries, both guards,
  from the states where the window has lapsed (the walk goes there first, by a score, as slice 1's deep
  tests do).
- [ ] **Test** `the_broker_orders_its_decisions`: decision 5, `per_key_order`, two operations on one
  aggregate. It must reach a state with `stale_delivery`.
- [ ] Run them: they fail. Declare `append`, `projector`, `log_expiry` and the window. Expected: they pass.
- [ ] Commit.

### Task 4: the change history

**Files:** modify `library/keel.json`, `tests/primitives.rs`.

- [ ] **Test** `the_history_gives_the_same_graph`: the three `cdc-*` designs, the positional variant, their
  weaker forms, as in Task 3.
- [ ] **Test** `a_held_change_gives_the_same_steps`: the positional variant, three operations on one
  aggregate, from the states where a change is held behind an earlier one.
- [ ] Run them: they fail. Declare `history_relay` and `history_expiry`. Expected: they pass.
- [ ] Commit.

### Task 5: the journal

**Files:** modify `library/keel.json`, `tests/primitives.rs`.

- [ ] **Test** `the_journal_gives_the_same_graph`: the four journal designs, the ordered variant, their
  weaker forms, as in Task 3, and a late retry as in Task 3.
- [ ] Run it: it fails. Declare `journal`, `journal_projector`, `journal_relay`, `journal_expiry`. Expected:
  it passes.
- [ ] Commit.

### Task 6: everything of slice 1 on the new designs, and the states reached

**Files:** modify `tests/primitives.rs`.

- [ ] Run slice 1's tests on the 40 designs: each failure off; `max_crashes` 0 and 3; each documented loss
  left out; three operations; one aggregate group; the hypotheses that apply, on the designs and on the
  candidates of Task 7. Expected: the same lists, apart from decision 4's case, recorded by its own test.
- [ ] **What a test reaches:** each comparison returns the labels it compared, as Rust wrote them, with the
  operation's name taken out. A test lists the labels it must see (for instance `APPEND retry after the
  dedup window: appended again [second record], response to client lost`), and fails when one is missing.
  The union over the suite must hold every label `model.rs` writes for the elements of slices 1 and 2.
- [ ] `a_changed_declaration_is_seen`: one changed declaration per new element (ten): a check that reads
  the wrong side, an append that writes no record, a late retry that writes none, a journal that never
  authorizes, a projector that leaves `applied`, an expiry of unprojected entries, a relay that never
  checkpoints, a positional relay that never holds, a journal relay that ignores `after_projection`, a
  window that never lapses. Each must make a comparison fail.
- [ ] Commit.

### Task 7: the cost, the documents, the answer

**Files:** modify `docs/sketch-format.md` (section 16: `authority` in `asks` and `in`), the design (results of
slice 2).

- [ ] `the_candidates_of_the_syntheses` (`#[ignore]`): count the candidates of decision 6, then compare them
  to the end of their graphs.
- [ ] Time: the same candidates, each version by turns, five times, medians and ratio. Memory: the peak of a
  process that explores the largest one, with one version only.
- [ ] The long comparison (`#[ignore]`) on the 40 designs, up to 60,000 states per graph.
- [ ] Whole suite, three test programs at a time, in the background, with no build meanwhile;
  `cargo fmt --check`; `cargo clippy --release --all-targets -- -D warnings`.
- [ ] Write in the design: what slice 2 gave, the ratios, the lines per declaration against `model.rs`, what
  differed on the way, decision 4's difference, and whether the two conditions hold.
- [ ] Commit. Then one review of the whole branch by a fresh reviewer, and a pass of fixes.

## What changed while it was carried out

The plan above is left as it was approved. The code differs from it on these points; the design records
the results ("What slice 2 gave").

- `Setup.authority` is an `Option<String>`: the libraries of the tests of slice 1 give no authority. A
  design that names none links if nothing of it that can act uses the authority's store; an element of
  the environment that can never act is left out when linking.
- 42 designs, not 40: a log that expires entries not yet projected, which no reference design has.
- The tests `the_log_gives_the_same_graph`, `the_history_gives_the_same_graph` and
  `the_journal_gives_the_same_graph` are folded into `the_same_graph_as_the_rust_model` and its deep form.
- Decision 5 is moot: the rank `authorize` gives an accepted append is always the newest, so `publish`
  before or after it gives the same graph. The test stays, as a comparison.
- The candidates are compared to the end on a sample of 40 per synthesis (232); the hypotheses that
  apply, on all 30,234 (`#[ignore]`d), and on four syntheses in the suite.
- The journal's variable is `journal_entry`, the guard's parameter `expected_version`.
