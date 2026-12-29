# The transactional outbox in the sketch language: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or
> superpowers:executing-plans to implement this plan task by task. Steps use checkbox (`- [ ]`) syntax.

**Goal:** `db_commit`, `publish`, the outbox relay, the cleanup and the consumer are declarations in a
library file, and one engine that names none of them gives the same graph as `src/model.rs`.

**Architecture:** the language of the sketches gets a second kind of file (`format: 2`, a library). Its
expressions, statements and templates go through the existing parser, compiler and evaluator. A new
module, `src/library.rs`, links a design (a list of elements with their parameters) to the library, and
deduces the failures. Only tests use it: `verify` and the commands keep the Rust model.

**Tech stack:** Rust 2024, `serde_json`. No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-23-declarative-primitives-design.md`, slice 1.

## Global constraints

- The comparison is on the **ordered list** of steps of each state: label, fairness, next state.
- **No engine rule names a primitive.** If one has to, the slice stops.
- **At most 3 times the time and twice the memory** of the Rust version. Beyond, the slice stops, and
  approach D stands.
- A difference with the Rust version is fixed there first, in a commit of its own, or stops the slice.
- `format: 1` files read as before. The frozen files of `cache-aside` are not touched.
- No verdict moves. No command and no report changes, except the engine version (decision 2).
- The suite's test job is near 21 of its 30 minutes: these tests may add 60 seconds at most here. The
  long comparisons are `#[ignore]`, run by hand, and their results are written in the design.

## Decisions to review

Reading `model.rs` against the design, then measuring on 2026-12-29, showed five points it leaves open
or gets wrong.

**1. A rule of section 3 is too wide.** It says that a failure reaching the same state as the outcome it
replaces is no step, and that `model.rs` already does so. It does not, in four places:

| Outcome | Failure that reaches the same state, and that Rust keeps | When |
|---|---|---|
| the relay re-sends a row held behind an earlier one | the ACK is lost | `lost_acks` |
| the relay sends and marks | the broker drops the message, the row is marked | two copies already out |
| `DB_COMMIT` replayed | a write fails and the error is swallowed | the first commit made that write |
| the consumer applies and acknowledges | its handler fails, it acknowledges | two effects already counted |

*Proposed:* narrow the rule to what Rust does. **A refusal is left out only when the program stops on it
and the step already ended as failed** (a `RELEASE` without evidence, slice 3). The others stay: a second
step between the same two states changes no verdict, and its label tells what happened. For the same
reason F3 is offered when the last operation *has* writes, not when they change a value. The alternative,
removing the four steps from Rust, gives the same verdicts and moves the recorded step counts.

**2. One order of the steps in Rust has to change.** The engine lists a step's outcomes one after the
other, each followed by its failures. Rust does the same, except for a relay whose mark covers a range:
with three operations it lists "sent" for each other row, then "dropped" for each. *Proposed:* swap the
two loops, in a commit of its own, as `model/5`. The states and the steps stay the same; with three
operations, `unconfirmed` and `relay_marks_only_sent_rows` withdrawn, another counterexample of the same
length may be shown. Bundles made before are then refused, with the usual message.

**3. What "a hypothesis applies" means.** "A step reads it" is not enough: every relay's operation reads
`relay_loses_only_in_outage`, which changes nothing unless the relay is `unconfirmed` or `gives_up`.
*Proposed:* a hypothesis applies when it is written in a part of the design that can act, once the
parameters are known:

- an element whose guard can never hold does not count (a variable no element writes keeps its first value);
- the refusal of a worker or a consumer counts only if it says what it does with an error (`on_error`);
- what a false parameter guards does not count. An alternative to a true one does: in
  `swallows_errors || !commit_errors_propagate`, the hypothesis is still about this step.

**4. What is in, and what is not.**

| In | Not yet |
|---|---|
| `db_commit` with its five parameters, `publish`, the relay but `skips_aged`, the cleanup, the consumer with and without dedup | `aborted` and the refusal of a commit (slice 3), id collisions (slice 4) |
| one aggregate group alone (`verify` explores `two-aggregates` this way) | a range of stocks: `verify` already makes one run per value |
| the four documented losses these primitives read (`relay_gives_up`, `relay_unconfirmed`, `expiry_before_done`, `consumer_acks_failures`) | the properties read from the library (slice 6) |
| the graph, and the list of hypotheses that apply | the whole judgement (each verdict, its premises): `ablation` still calls the Rust model. It is a function of the graphs and of that list, both compared here |
| | the command `keel library check` (slice 7). Its checks run when a library is read |

**5. The designs compared.** Eight of the 21: `dual-write-db-first`, `dual-write-publish-first`, `outbox`,
`outbox-no-dedup`, `outbox-unsafe-cleanup`, `outbox-ordered`, `outbox-ordered-no-dedup`,
`outbox-positional-no-dedup`. `outbox-unchecked` reads before it commits: slice 2. Each also in its weaker
form (every `swallows_errors`, `unconfirmed`, `gives_up`, `acks_failures`). Speed is measured on 84 of the
3,636 candidates of `db-first` and 156 of the 19,696 of `ordered-db-first`; `journal-db-first` has none:

| Synthesis | Candidates | States | Largest | Rust, one run |
|---|---|---|---|---|
| `db-first` | 84 | 515,234 | 47,466 | 4.7 s |
| `ordered-db-first` | 156 | 4,306,448 | 176,837 | 48.5 s |

## The order of the steps

One rule for every element, checked against `handler`, `worker` and `consumer`:

1. for each outcome that holds: the outcome; its unknown outcome (F3); each proper subset of its failable
   writes, in bitmask order, with its own F3; its refusal (F1), once per reaction that holds, in the
   order of the file; its cut (F2);
2. two steps of one element with the same label and the same next state are one, the first.

And for a state: for each operation, its handler or the client's retry; then the crash (F5 for each
handler, then F4); then each worker, for each operation; then, for each operation, the consumer and the
expiry of its record. An operation out of the group being explored takes no step.

## Format 2, as this slice needs it

| Field | Content |
|---|---|
| `format`, `library` | `2`, its name |
| `index`, `enums`, `derived` | as in format 1. The size of an index is given at link time. `derived` may take an index (`for`), and is then read `available[e]` |
| `constants` | `{name, type}`: `number`, `op -> number`, or `op -> key` (compared with `==` only) |
| `settings`, `hypotheses` | names read as booleans |
| `stores` | `{name, refuses?, outcome_known?}` |
| `state` | `{name, type, in, per?}`: `in` is a store, or `facts`. `per: "key"` numbers an ordinal within one key |
| `defs` | `{def: "publish(e in op)", do}`: called as a statement |
| `primitives`, `workers`, `consumer`, `client` | the elements: `{name, params, let?, guard?, cases or outcomes}` |

| Expression | Meaning |
|---|---|
| `count` with `zero`, `one`, `many`, `more(x)`, `<`, `>` | a counter that stops at `many` |
| `stock - sum f in op if P: quantity[f]`, `<`, `>=` | numbers: constants and their sums only, never stored |
| `request[self] = rejected` | ends the program. `running`, `completed`, `rejected`, `failed`, `crashed` belong to the engine |

An operation is `{in, do?, writes?, on_write_error?, refuses?, on_error?, text?}`. `text` holds the words of
its failures: `refused`, `unknown`, `cut` (`{lost_ack, crash}`). They may use `{label}`, and after `writes`,
`{done}`, `{lost}` and `nothing_done`. A `let` reads the state before the step. An outcome or a reaction
may carry `loses: <documented loss>`. The engine puts `op1: ` before the label of an element.

A library is refused, with the path and the column, when: a guard, a `when` or a `let` reads a fact; an
operation writes a variable of another store (`facts` excepted); a case reads a store with neither an
operation nor `asks`; a name is unknown or declared twice.

## Review focus

- A library error found only while exploring (a `none` read as a value): the run stops with the element's
  name, never a graph that looks complete. *Task 2.*
- An element or a parameter the library does not have: refused by name when linking, never ignored. *Task 2.*
- Three operations, where the order of the outcomes shows. *Tasks 1 and 5.*
- Two aggregates: ranks numbered apart, no false "earlier". *Task 5.*
- Zero crashes allowed, or three. *Task 5.*

## Tasks

### Task 1: the order of a ranged mark in Rust

**Files:** modify `src/model.rs` (`mark_range`), `src/lib.rs` (`model/5`), `tests/fixtures/run/*`; test
`tests/uniform.rs`.

- [ ] **Test** `a_ranged_mark_lists_each_row_with_its_failures`: quantities `[10, 10, 10]`, design `outbox`
  with `unconfirmed`, only `relay_marks_only_sent_rows` withdrawn, the first state with three pending
  rows. For `op1`, the labels that contain `the range it marks sent` are, in order: op2 "ACK received", op2
  "no confirmation awaited", op3 "ACK received", op3 "no confirmation awaited".
- [ ] Run `cargo test --release --test uniform`. Expected: this test fails on the order.
- [ ] Swap the loops: for each other row, its "sent" step, then its "dropped" one.
- [ ] Rewrite the fixtures (`KEEL_UPDATE_FIXTURES=1 cargo test --release --test run_fixtures`). Expected:
  only the engine version and the digests that include it differ, compared value by value.
- [ ] Commit.

### Task 2: the language, and an engine for one operation

**Files:** modify `src/sketch_lang.rs`, `src/sketch_file/compile.rs`, `src/sketch_file/ir.rs`,
`src/sketch_interp.rs`; create `src/sketch_file/library.rs`, `src/library.rs`; test
`tests/library_engine.rs`.

**Produces:**

```rust
// src/library.rs
pub struct Library;                       // compiled once
pub fn read(json: &str) -> Result<Library, Vec<CheckError>>;
pub struct Element { pub name: String, pub params: BTreeMap<String, bool> }
pub struct Design { pub steps: Vec<Element>, pub workers: Vec<Element>, pub consumer: Element }
pub struct Setup {
    pub ops: usize,
    pub constants: BTreeMap<String, Vec<i32>>,
    pub settings: BTreeMap<String, bool>,
    pub hypotheses: BTreeMap<String, bool>,
    pub left_out: BTreeSet<String>,       // documented losses the run leaves out
    pub lost_acks: bool,
    pub max_crashes: u8,
    pub active: Option<Vec<bool>>,
}
impl Library { pub fn link(&self, d: &Design, s: &Setup) -> Result<Linked<'_>, String>; }
impl Linked<'_> {
    pub fn value(&self, s: &[u8], name: &str, op: usize) -> u8;
    pub fn applies(&self) -> BTreeSet<String>;
    pub fn error(&self) -> Option<String>;
}
impl System for Linked<'_> { type State = Box<[u8]>; type Label = String; }
```

Linking replaces parameters, settings, hypotheses and constants by their values, once per element and
setup, so that exploring reads only the state.

- [ ] **Tests of the language:** `more` stops at `many`; a sum of constants under a condition, negative
  results included (`20 - 60 < 0`); a `def` call; a rank numbered per key; each addition refused in a
  `format: 1` file with the message it has today; each refusal of the section above, with its path.
- [ ] **Tests of the engine,** on a library of the test whose names are not Keel's (`put`, `tell`): the
  exact list of steps for F1 with `stop`, F3 excluded or not, failable writes with `ignore`, F4 at the
  limit of crashes, a client's retry, `asks` on a step that writes nothing.
- [ ] `an_unknown_element_is_refused`, `an_unknown_parameter_is_refused`, `a_run_time_error_stops_the_run`.
- [ ] Run them: they fail. Implement. Run `cargo test --release --test library_engine --test sketch_lang
  --test sketch_file --test sketch_interp --test sketch_differential`. Expected: all pass.
- [ ] Commit.

### Task 3: `publish` and `db_commit`, and the first measure

**Files:** create `library/keel.json`, `tests/primitives.rs` (with the translation of a problem, a design
and a state).

**Produces:** in `tests/primitives.rs`, `setup(&Problem, &Protocol) -> Setup`, `design(&Protocol) -> Design`
(from the design's own JSON: its name and its fields), `state(&Linked, &[u8]) -> model::State`, and
`same_graph(&Problem, &Protocol, limit: usize) -> Result<usize, String>`, which compares state by state and
names the first difference.

- [ ] **Test** `commits_and_sends_give_the_same_steps`: the two dual writes, without a consumer's step
  (their graphs are cut before it by `same_graph`, which compares the handler's and the crash's steps),
  then every list of one or two steps among `publish` and the 32 variants of `db_commit` (1,122 lists, at
  most 400 states each).
- [ ] Run it: it fails, no library. Write `library/keel.json`. Expected: it passes, and two library states
  never translate to one Rust state.
- [ ] **Measure now:** the time to explore these handler-only graphs, both versions by turns, five times.
  Record the ratio in the design. Above 3, look for the cause before Task 4 (texts first: a label is
  rendered at each step).
- [ ] Commit.

### Task 4: several operations, reactions, and `leave`

**Files:** modify `src/library.rs`; test `tests/library_engine.rs`.

- [ ] **Tests** on the test's library: F2 with and without `lost_acks` and at the limit of crashes; F1 with
  `ignore`, with statements, with `stop` in a worker (no step); a `loses` that is left out; outcomes with
  `for f in op`; one step for the same label and state; `leave` after F1 and F2; F5 before F4, for a
  handler whose step has two operations.
- [ ] Run them: they fail. Implement. Expected: all pass.
- [ ] Commit.

### Task 5: the relay, the cleanup and the consumer

**Files:** modify `library/keel.json`, `tests/primitives.rs`.

- [ ] **Test** `the_same_graph_as_the_rust_model`: the 8 designs and their weaker forms (counted: 16), the 9
  scenarios, every hypothesis; each modeled one withdrawn; all withdrawn but `message_ids_unique`. At most
  400 states per graph in the suite. `#[ignore]`d with 60,000.
- [ ] `the_same_graph_without_each_failure`: each failure of `FailureModel` off, then `max_crashes` 0 and 3.
- [ ] `the_same_graph_with_each_documented_loss_left_out`: the four, one by one.
- [ ] `the_same_graph_with_three_operations` and `the_same_graph_for_one_aggregate_group`.
- [ ] Run: they fail. Write the three declarations. Expected: they pass.
- [ ] `a_changed_declaration_is_seen`: five changed libraries, one per primitive (a commit that forgets the
  row, a publish that adds no copy, a relay that marks nothing, a cleanup of pending rows, a consumer that
  records no id). Each must make `same_graph` fail.
- [ ] Commit.

### Task 6: which hypotheses apply, and no primitive in the engine

**Files:** modify `src/library.rs`, `tests/primitives.rs`.

- [ ] `the_same_hypotheses_apply`: on the designs of Task 5 and the 240 candidates, `Linked::applies()`
  equals the modeled hypotheses for which `Hypothesis::applies` holds, less `message_ids_unique`.
- [ ] `the_engine_names_no_primitive`: no name of an element or a parameter of `library/keel.json` is a word
  of `src/library.rs`, `src/sketch_file/library.rs` or `src/sketch_interp.rs`.
- [ ] Run: the first fails. Implement `applies` as in decision 3. Expected: both pass.
- [ ] Commit.

### Task 7: the cost, the documents, the answer

**Files:** modify `docs/sketch-format.md` (format 2), the design (section 3, the results of slice 1).

- [ ] `the_candidates_of_the_syntheses` (`#[ignore]`): the 84 and 156 candidates to the end, same graph.
- [ ] Time: the same candidates explored by each version, by turns, five times, medians and ratio. Memory:
  the peak of a process that runs one version only.
- [ ] Whole suite, `cargo fmt --check`, `cargo clippy --release --all-targets -- -D warnings`.
- [ ] Write in the design: rule 3 as decided, the measured ratios, the lines `library/keel.json` takes for
  each primitive against `model.rs`, what differed on the way, and whether the slice's two conditions hold.
- [ ] Commit. Then one review of the whole branch by a fresh reviewer.

**After it,** the design asks for a decision on the numbers: go on with slices 2 to 7, or stop at approach D.
