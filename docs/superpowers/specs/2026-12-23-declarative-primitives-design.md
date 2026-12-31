# The catalogue's primitives, written in the sketch language

Date: 2026-12-23. Status: **approved the same day, with its six decisions. Slice 0a is built; nothing
else is.**

Preconditions set when this was planned: the declarative sketches are finished (M5 is pull
request 45, open at this date) and the common run report exists (`7a58bd9`, merged). The first
one must be merged before slices 0b and 1. Slice 0a does not depend on it.

## Decisions of the maintainer

All six were approved as recommended.

1. **Two wrong VERIFIED are repaired first**, whatever is decided on the rest (slice 0a).
2. **The Rust model is then made uniform** (slice 0b), rather than keeping a list of tolerated
   differences. It moves state counts, and no verdict is expected to move.
3. **A primitive says what its program does with an error it sees** (`on_error`). The plan allowed
   nothing about failures. This is the code's reaction, not the failure's effect.
4. **The 19 properties stay in Rust** and read a short list of facts the library defines. One of
   them, "the event can still be published", is a declared meaning (section 6).
5. **A mechanism given by a file is never VERIFIED on its declaration alone** (section 7).
6. **Slices 0 and 1, then a decision on measured numbers,** rather than a commitment to all eight.

Smaller departures from the plan: no `requires`/`provides` fields (reads and writes say it); no
"in transit" class (section 1); an operation may give its own condition for a refusal or an
unknown outcome (section 3); a mechanism given by a file is not simulated.

## Why

The catalogue's primitives (`db_commit`, `append`, the outbox relay...) are Rust enums
(`src/protocol.rs`), and their meaning is Rust code (`src/model.rs`, 1,769 lines). Each new
mechanism changes the engine: 19 commits touched `model.rs` between 6 and 17 December 2026.
`dispatch` (`3138b3b`) needed three more commits to get its traces right (`1018831`, `40490b3`,
`2164ef8`).

The goal is that a mechanism is **a declaration, in the language of the sketches**, and that the
engine deduces what failures do to it.

The rule that makes this worth doing: **a primitive never says what a failure does to it.** An
author who could write "a crash keeps this row" would make Keel verify under a promise nobody
checked.

## What the reading of the engine shows

### Every failure of the model falls under four headings

`model.rs` emits an unfair transition (a failure, a retry, a worst case) at 34 places. All of
them, with their lines at `3403475`:

| Heading | Places | Lines |
|---|---|---|
| **An engine rule is enough** | 13 | 522, 581, 611, 1019, 1047, 1093, 1101, 1148, 1156, 1170, 1179, 1192, 1224 |
| **An engine rule, plus what the program does when it sees an error** | 7 | 1038, 1253, 1263, 1420, 1428, 1702, 1737 |
| **The worst case of a named hypothesis** | 12 | 603, 631, 654, 671, 713, 725, 1007, 1311, 1323, 1335, 1405, 1750 |
| **Neither** | 2 | 879 (the client retries), 1283 (the relay marks a row while a dispatch is sending it) |

So 20 of the 34 are deduced. The 12 worst cases stay named hypotheses. The last two are not
failures of a primitive: a move of the client, and an interleaving that one step folds.

### One thing was missing from the plan: the reaction to an error

Seven places cannot be deduced from the state alone. They are the primitives Keel models for what
they lose, and `dispatch`:

| Mechanism | What its code does when it sees the error |
|---|---|
| `swallows_errors` (a commit) | goes on inside the transaction |
| `unconfirmed` (a relay) | does not look, and marks the row sent |
| `acks_failures` (a consumer) | goes on, and acknowledges |
| `gives_up` (a relay) | marks the row failed |
| `dispatch` | leaves the step, and the handler answers success |

This is not "what a failure does to the primitive". It is **what the code does with an error it
sees**: a `catch` block, which can be read and cited. The two must not be mixed:

- **forbidden:** what the failure leaves in a store. The engine deduces it;
- **allowed, and required when it is not the default:** `on_error`, what the program does next.

### Two wrong VERIFIED in the engine of today

Holding the Rust code against these rules, by reading, showed two. Both were then checked with the
build of that day (`model/2`). Slice 0a repaired them (`model/3`): what follows describes `model/2`.

**1. A commit with one write, whose code swallows the error.** The reference design `commit-gated`,
the failures of `examples/db-first.json` (one crash, client retries, lost ACKs, rollbacks, outages),
every other hypothesis with a source:

| What Keel is told | Answer |
|---|---|
| the sources contradict `commit_errors_propagate` | **VERIFIED** |
| nothing is known about `commit_errors_propagate` | **VERIFIED**, and the report does not say it was not established |
| the design itself says `swallows_errors`, every hypothesis has a source | **REJECTED**: INV-05, INV-06, LIV-02 |
| `keel unknowns` on that hypothesis, when it does not hold | **REJECTED**: INV-05, INV-06, LIV-02 |

The first and the third lines describe the same code. The counterexample is `STAGE`, a commit whose
only write failed, then `RELEASE`: the event is visible and the effect was never made.

The statement of the hypothesis says that the code does not "commit the **other** writes", and
`Hypothesis::applies` follows it: only commits with more than one write are concerned, so the
ablation never withdraws the hypothesis here. The model (`model.rs`, 1023-1042) goes further, and it
is right: a handler that ignores the failure of its only write still goes on to the next step. The
statement and the rule are to be corrected, not the model.

**2. The response of a `STAGE`.** Design `STAGE → DB_COMMIT[check+effect] → RELEASE`, no resolver,
two operations that both fit in the stock, every failure off. Every hypothesis has a source except
`send_outcome_known` ("a send the broker accepted is never reported to the handler as failed"),
which the sources contradict. Keel answers **VERIFIED**. Yet the broker can accept the `STAGE` while
the handler sees a failure and stops: the event stays staged for good, and LIV-05 ("staged events
are eventually resolved") is false. `PUBLISH`, `APPEND` and `JOURNAL` have this trace, `STAGE` and
`RELEASE` were never given it. The state is a bad one for Keel too: with one crash allowed, its
counterexample to LIV-05 is `STAGE`, then the crash. The scope is narrow: a resolver discards the
event.

Both are the kind of omission this design removes: the failure variants, and where a hypothesis
applies, are deduced once instead of being copied by hand for each primitive. Slice 0a checked the
other modeled hypotheses the same way, and found no
other case within the bounds given there.

## Goals

1. The catalogue's primitives, workers and consumer are declarations in the sketch language, read
   by **one** interpreter: the sketches'.
2. The engine deduces crash, refusal, lost acknowledgement and unknown outcome from where each
   variable lives.
3. The declarative version gives **the same graph** as the Rust one, on every design compared.
4. `dispatch` can be removed and written again with **no change to a `.rs` file**, tests apart.
5. Problem files, design files and reports keep their format.

## Non-goals

- **The simulator.** `src/sim/engine.rs` has its own meaning of each primitive (time, stations,
  queues). It stays in Rust. A mechanism known only to the library is not simulated, and a
  comparison that needs it is refused with the reason, never approximated.
- The outbox and saga sketches in Rust, the C# reader.
- A new verdict on an existing design, apart from slice 0a.
- Synthesis does not propose a mechanism added by a file, unless the file says so.

## Anti-goals

- **An engine rule that names a primitive.** If `relay` or `stage` appears in the interpreter, the
  design has failed.
- **A keyword whose meaning hides in the interpreter** (the plan's examples: `committed`,
  `preserve_previous_state`).
- **A difference with the Rust version that is tolerated in silence.** It is fixed in the Rust
  version first, or it stops the slice.

## Approaches

**A. A library in the sketch language, one interpreter, the state in the library.** Recommended. It is
the only one that reaches goal 4: a mechanism that needs a new record declares it.

**B. The same library, writing into the Rust state (`Durable`).** Less work, and the same
comparison. But a mechanism with a new record (`skips_aged` needed `Row::Aged`) still changes
Rust. Rejected: it pays most of the price without the goal.

**C. Rust generated from the declarations at build time.** The fastest at run time. A new
mechanism needs a rebuild, and a second program (the generator) must be trusted. Rejected.

**D. No migration: slice 0 only.** The rules below are applied by hand to `model.rs`, once. It
repairs the two wrong VERIFIED for a small cost, and gives nothing for the next mechanism. **This is
the fallback** if slice 1 fails its limits, and slice 0 is useful whatever comes after.

## Design

### 1. Where each variable lives

A variable of the library says where it is kept:

| Place | Meaning | Examples |
|---|---|---|
| a **store** (`database`, `broker`, `journal`, `consumer_database`) | survives every crash | `row`, `published`, `seen` |
| the **memory of a process** (`application`, `resolver`) | lost when that process crashes | the handler's position, `read_ok` |
| **`facts`** | kept for the properties only: no program can read it | `stale_delivery`, `applied` |

- `authority` stands for the store of the design's authority: that is where the decision is.
- **Messages in transit need no place of their own.** In this model a message exists once the
  broker accepted it, so it is in the `broker` store. What is lost in transit is an
  acknowledgement, which rule F2 covers. This differs from the plan, which listed "in transit" as
  a third class.
- `keel library check` refuses a guard that reads a `facts` variable. A mechanism that decides on
  something no program can see cannot be implemented.

A store says when it can refuse a call, and which hypothesis excludes an unknown outcome. An
operation may replace either condition by its own:

```json
{ "name": "broker", "refuses": "broker_unavailable", "outcome_known": "send_outcome_known" }
```

### 2. A step is a list of operations

One step stays one transition. It lists its **operations** in order. An operation is atomic, on
one store:

```json
"operations": [
  { "in": "broker",   "do": ["publish(e)"] },
  { "in": "database", "do": ["row[e] = sent"] }
]
```

- An operation that writes a variable of another store is refused (`facts` excepted).
- A step of the handler that writes nothing says which store it asked: `"asks": "database"`. A call
  that answers "no" is still a call, and can fail. `keel library check` refuses a case that reads a
  store and has neither an operation nor `asks`.
- A transaction may list `writes` that can fail one by one, for a program that catches the error
  inside it.

### 3. The failures, deduced

These are all the rules. They name no primitive.

- **F1, refusal.** The first operation (or the store the step `asks`) may refuse, when its store
  can. Nothing is written, and the program sees an error.
- **F2, cut.** A step with several operations may stop after any of them but the last. With
  `lost_acks` this is free. Otherwise it costs one crash.
- **F3, unknown outcome.** The last operation may be done while the handler sees an error, when it
  changed its store. The store's hypothesis excludes it. (An append gives its own condition: it also
  loses its response when the deduplication window is modelled.)
- **F4, crash.** A process loses its memory and its runs in progress. It costs one crash, and is
  offered when there is something to lose.
- **F5, crash inside a step.** F2 and F4 together, for a process that has memory.

**`on_error`** says what the program does next:

| Value | Meaning | After |
|---|---|---|
| `stop` (default) | the program ends: the request has failed; a worker starts again later | F1, F2, F3 |
| `leave` | it leaves the step and goes on with the next one | F1, F2 |
| `ignore` | it goes on inside the step, as if the operation had succeeded | F1 |
| statements | what the `catch` writes (`row[e] = failed`) | F1 |

Each may carry a `when` that reads parameters, hypotheses and the state. All those that hold are
offered.

Some failures would add nothing. They are left out by these rules, which `model.rs` already
follows case by case:

- a worker that stops after a refusal wrote nothing and keeps nothing: no step;
- a failure of a program that goes on after it is not told apart from the outcome: F3 followed by
  `leave` or `ignore` gives no step. Nor does a refusal, when the program stops on it and the outcome
  already ended as failed: a `RELEASE` refused for lack of evidence. **Any other failure is a step,
  even when it reaches the state of another one** (decided on 2026-12-29: `model.rs` lists both, and
  a shorter rule would have changed its steps);
- with `lost_acks`, F2 has no crash variant for a process without memory: it would reach the same
  state for one more crash;
- two steps with the same label and the same next state are one.

The rules apply to every outcome of a step, worst cases included.

**A known limit.** The answer of a call that wrote nothing can be lost too. That gives the state of
F1: the handler failed, the stores unchanged. When the store cannot refuse and F3 is not excluded,
this trace exists in a real system and the model leaves it out. The outcome hypotheses speak of what
was committed or accepted, so none of them covers it.

### 4. Hypotheses and settings are values

Today a sketch's hypothesis can only hold a run back (`blocks`). The catalogue's hypotheses do
something else: without them, traces appear. A guard may therefore read a hypothesis, and the
problem's settings (`lost_acks`, `per_key_order`, `dedup`, the documented exceptions), as booleans.

- The 12 hypotheses Keel models move to the library. The other 22 have no trace: they stay in
  Rust, and give UNKNOWN as today.
- A modeled hypothesis **applies** to a design when a part of it that can act reads the hypothesis,
  once the parameters are known (decided on 2026-12-29; `src/library/applies.rs` has the rules). This
  is deduced; `Hypothesis::applies` lists it by hand, and wrong VERIFIED 1 comes from there. A fact
  counts, since the properties read it.
- `commit_replay_is_noop` replaces an outcome (skip) by another (commit again). It does not only
  add traces. The library keeps this as it is.

### 5. What the language gains

From writing `db_commit`, the outbox relay and the consumer on paper
([appendix](#appendix-three-primitives-on-paper)):

| Addition | Why |
|---|---|
| places, stores, `operations`, `writes`, `asks`, `on_error` | sections 1 to 3 |
| `outcomes`: every one that holds is offered, with `for f in op` | today's `cases` take the first; the range a relay marks and an id collision are choices |
| hypotheses and settings in guards | section 4 |
| `count` (none, one, more) with `more(x)` and an order | `published > consumed`, saturating at 2 |
| numbers as **constants** of the problem, and their sum over an index | `available = stock - sum of what is authorized`; no number is stored in the state, which stays finite |
| ordinals **per aggregate** | a global order would tell apart states that only differ in the order of two unrelated aggregates |
| `def`: a named list of statements | `publish(e)` is used by eight steps and workers, and keeps the order facts up to date |
| text for the deduced failures | words only; without it, the engine writes a plain sentence |

These are additions to one grammar (`format: 2`), documented in `docs/sketch-format.md`. A
`format: 1` file reads as before, so the frozen sketch files and their predictions do not move.

**Composition.** A sketch has fixed programs with holes. A catalogue design is a list of any
length: steps, workers, a consumer. The design files already say it
(`{"primitive": "db_commit", "check": true}`): the name finds the declaration, the other fields
are its parameters. The library is compiled **once**, each variant of a primitive once, and a
design is a list of references to them. A synthesis verifies up to 32,556 designs, most of them
tiny: compiling each one could cost more than exploring it. A name Rust does not know becomes a
generic step: the name and its parameters.

### 6. The properties stay in Rust, and read facts

The 19 properties (`src/verify.rs`) keep their identifiers, which reports, exceptions, hypotheses
and the interface all use. They stop reading `Durable`, and read a short list of values that the
library must define:

`authorized`, `aborted`, `effect` (D), `published` (P), `effects` (N), `applied`, `staged`,
`rank` (the order of decisions), `duplicate_record`, `stale_delivery`, `last_applied`,
`told_rejected`, `passed_over` (a relay went on without this one, which INV-09 reads),
`can_still_publish` (R), `can_still_materialize`.

`can_still_publish` is the delicate one: it is a **declared meaning**. An author who adds a record
to it says "the event can still be published from here". If that is wrong, INV-03 (nothing is
lost) passes when it should not. The risk is bounded: LIV-01 (everything is published in the end)
does not read it, and fails, when the problem requires publication. This is already so in Rust,
where a row marked failed still counts and "LIV-01 reports that".

### 7. What else knows the primitives

| Part | What happens to it |
|---|---|
| `model.rs`, transitions | replaced; kept as the oracle, for tests |
| `verify` | reads the facts of section 6 instead of `Durable` |
| `ablation` | reads "applies" from the declarations; the rest is unchanged |
| `Hypothesis::affects` (which properties a hypothesis can change) | stays a list in Rust. For a modeled hypothesis it only feeds the "depends on" lines; a test checks it against the ablation |
| `liveness`, `migrate`, `unknowns` | unchanged: they read graphs, verdicts and design files |
| `repair` | its lines about `dispatch` and aged rows ("part of the design, never proposed") read a mark of the declaration |
| `describe`, required capabilities, MCP schema, words of the interface | read from the declaration (text, `needs`, parameters) |
| the 22 hypotheses without traces | stay in Rust; a declaration names those it rests on (`rests_on`) |
| `single_instance(<component>)`, `batched` | every worker is a component, by its name |
| documented losses (`exceptions.rs`) | an outcome that loses work on purpose names its loss (`loses: relay_skips_aged`) |
| synthesis vocabulary | the variants the library marks as proposed; the weak ones are still never proposed |
| pruning rules S01-S11, W1-W7 | stay in Rust for the known primitives. "A worker without input" and "a record nobody reads" (W1, W2) are deduced from what each declaration reads and writes, for all |
| `recognize` (pattern names) | stays; an unknown mechanism has no pattern name |
| the simulator | stays; see the non-goals |

**A mechanism given by a file must not lose its premises.** Today Rust attaches to each known
mechanism the hypotheses it rests on. An author can forget one, and a forgotten premise is a
VERIFIED that should be CONDITIONAL. Two things prevent it:

- `single_instance(<name>)` is attached to every worker by the engine;
- every mechanism that is not Keel's own gets one more premise, `faithful(<name>)`: "the
  declaration has every trace of the real mechanism". Without a source for it, the verdict is
  CONDITIONAL and says so.

The plan had `requires` and `provides` fields. Reads and writes already say it, so nothing is
declared twice.

## How we know it is right

**Same list of steps, state by state.** A test explores a design with the Rust version. At each
reachable state, it compares the two **ordered lists of steps**: label, fairness, next state. A
function translates a library state into a Rust state, and the test checks that two different
states never translate to the same one.

If the lists agree everywhere, the graphs are the same. So are the state counts, the result of each
property on them, the lengths of the counterexamples, the fingerprints that find duplicate designs,
and the results cut by the budget.

**The main verdict needs a second comparison.** It comes from the ablation, which also asks which
hypotheses apply: equal graphs would not have shown wrong VERIFIED 1. So the test also compares,
for each design, the list of hypotheses that apply and the whole judgement (each property, its
verdict, its premises).

- **On:** the 21 reference designs, on the 9 scenarios, with every hypothesis, with each modeled
  one withdrawn, with all of them withdrawn; then with each failure switched off.
- **And, for the synthesis:** the same candidates, fingerprints and minimal designs on `db-first`,
  `journal-db-first` and `ordered-db-first`.
- **The test must be seen to fail:** one changed declaration per primitive, each time.

**Limits of cost:** at most 3 times the time and twice the memory of the Rust version, on those
three syntheses. Both versions run side by side, alternately: the seconds of a busy machine are not
a reference, only the ratio is.

**Goal 4, the test of the promise.** The library is written without `dispatch`. Adding it is then
a commit that touches the library and tests only, and the comparison above must pass.

**After that, a mechanism Keel does not have,** with its predictions frozen before the first run,
as for cache-aside. A useful candidate: two instances of a relay, which today can only answer
UNKNOWN.

## Slices

One pull request each, against `main`. **A decision comes after slice 1.**

### Slice 0: the oracle's own gaps

The comparison demands equality, and an even rule gives more traces than the Rust version. The
engine must not learn the exceptions, so `model.rs` is completed first. One commit per line, test
first.

**0a. Repair the two verdicts.** Useful even if nothing else is built. **Done.**

| Change | Measured |
|---|---|
| `commit_errors_propagate` applies to a commit with one write, and its statement says so | `commit-gated`: REJECTED when the sources contradict it, CONDITIONAL when nothing is known, VERIFIED when it has a source |
| the response of `STAGE` or `RELEASE` lost (F3); `send_outcome_known` then applies to both | LIV-05 REJECTED in the case above; still VERIFIED with a resolver |
| a test: where a modeled hypothesis does not apply, withdrawing it leaves the graph unchanged | 21 designs and their weaker variants, 9 scenarios, up to 60,000 states per graph (400 in the suite): `commit_errors_propagate` was the only one to fail |
| a test: a property that a modeled hypothesis changes is in its `affects` list | one gap, in the "depends on" lines only: LIV-04 for `commit_errors_propagate` |

- In the recorded answers of the runs (`tests/fixtures/run`), no verdict and no state count moved. The
  two hypotheses are now listed where they count, and the engine version changed, with the input
  hashes that include it.
- The engine version is `model/3`. Keel refuses to replay a bundle or a comparison made before, with
  its usual message.

**0b. Make the model uniform.** A pull request of its own. **Done.**

| Missing | Expected effect on verdicts | Measured |
|---|---|---|
| two worst cases at once: the response lost of a commit that swallowed an error, or whose outbox row an id collision dropped; a range marked sent by a relay that does not look at the error | none | none, but larger graphs reach the state budget (below) |
| the response lost of a late append retry that wrote a second record | none | the same |
| a refusal when the call would write nothing: a commit refused by an ABORT or already done, an append or a journal entry already there, a `RELEASE` already done | none: only the handler's status differs | none |
| an `AUTHORIZE` read that fails | none, same reason | none |

`tests/uniform.rs` checks the rules on the states of the 21 designs, not on examples. Each of the
nine added traces, removed alone, makes it fail.

**What moved**, on the 21 designs and 9 scenarios, with the default budget of 500,000 states:

- **No verdict of a design.** On `event-sourcing-journal-unguarded`, rejected before and after, INV-01,
  INV-02 and INV-07 go from VERIFIED to CONDITIONAL in the two ordered scenarios, and INV-12 is now
  listed, CONDITIONAL.
- **17 worst cases no longer finish.** They are information, and list fewer rejected properties.
- **One finding is lost:** `listen-to-yourself-unchecked`, in `converging-idempotent`, no longer says
  that LIV-04 needs `append_dedup_unbounded` or `consumer_dedup_kept`.

**The cause is the budget, not the traces.** With 1,500,000 states, on the same designs and
scenarios, no verdict, no property and no finding moves. 15 worst cases, all above 600,000 states
before, still pass that budget, and so do two pairs of hypotheses on
`event-sourcing-journal-unguarded` in `converging-idempotent`. Of the graphs that finished within 500,000 states before the change,
26 need more now, and the largest needs 1,163,725. On five of them, measured line by line, all the new
states come from the first two lines of the table; the last two add transitions only. The last two do
add a few states elsewhere: 468 of the 3,636 candidates of the `db-first` synthesis grow, 0.2 % in all.

By these sizes, a default of 1,200,000 states finishes again every graph that finished before, with a
margin of 3 %. **The user chose it on 2026-12-24,** in a change of its own, since it also decides what
the budget cut until now. With the budget of 1,200,000 instead of 500,000, on a shared PC:

| Command | Time | Peak memory |
|---|---|---|
| `verify`, `db-first`, the 21 designs | 20.8 s to 41.7 s | 0.6 to 1.1 GB |
| `verify`, `two-aggregates`, the 21 designs | 115 s to 156 s | 0.5 to 0.6 GB |
| `verify`, `ordered-db-first`, the 21 designs | 163 s to 404 s | 1.7 to 2.6 GB |
| `synthesize`, `db-first` | no graph reaches the budget | 0.2 GB |
| `synthesize`, `ordered-db-first` | 51 s to 84 s | 1.5 to 1.6 GB |

The last one then decides the 8 candidates that 500,000 states left inconclusive: 104 distinct models
verified instead of 101.

**On the 17 library and benchmark models,** no verdict and no premise moved, and one worst case no longer
finishes (`c32`; it does again with 1,200,000 states). The state counts that moved are updated in their reports.

**The syntheses keep their answers.** Time after / before, the two binaries by turns on a shared PC:

| Synthesis | Median times | Ratio |
|---|---|---|
| `db-first` | 3.25 s, 3.19 s (12 runs each) | 0.98 |
| `journal` | 7.23 s, 7.29 s (3) | 1.01 |
| `journal-db-first` | 3.57 s, 3.75 s (4) | 1.05 |
| `ordered-db-first` | 38.4 s, 42.3 s (2) | 1.10 |

So the last two lines stay: the limit was a quarter on `db-first`. With a budget made small on purpose,
one recorded synthesis leaves 10 more candidates out of 3,636 inconclusive.

The engine version was then `model/4`.

### Slice 1: the transactional outbox

**Done**, on a local branch. The results are [below](#what-slice-1-gave).

`db_commit`, `publish`, the outbox relay (all its variants but `skips_aged`), the cleanup, the
consumer, the crash and the client's retry. It covers the dual writes and the outbox family. Used by
tests only.

- F5 and `leave` serve only `dispatch`. They are written now and tested on a small library made for
  the test, or goal 4 could not hold later.
- Id collisions wait for slice 4: until then, the comparison keeps `message_ids_unique` assumed.
- Speed is measured on the designs of the `db-first` synthesis that use only these primitives.

**It stops the project if** the limits of cost are exceeded on those designs, or if a rule of the
engine has to name a primitive. Then approach D stands, with slice 0 already merged.

#### What slice 1 gave

The library is `library/keel.json`, its engine `src/library.rs`, the comparison
`tests/primitives.rs`.

**Neither condition stops the project.**

| Condition | Measured |
|---|---|
| at most 3 times the time of Rust | 0.67 on the 84 candidates of `db-first` (2.88 s, 1.92 s), 0.45 on 39 of the 156 of `ordered-db-first` (21.3 s, 9.5 s). Medians of five runs, by turns |
| at most twice the memory | 0.63: the peak of a process that explores the largest candidate, 176,837 states, is 81.7 MB in Rust and 51.9 MB with the library |
| no rule of the engine names a primitive | none does, nor a parameter, a setting or a hypothesis: a test reads the sources |

The library is faster because its state is smaller (one byte per variable and operation), and because
linking a design replaces its parameters, its hypotheses and its constants by their values. The Rust
version was not optimised for this, so this is no claim about what Rust could do.

**The same steps, in the same order, with the same texts:**

- 16 designs (8 reference designs, and their weaker forms) on 9 scenarios, with every hypothesis,
  without each one, without any: 19,825,774 states compared, up to 60,000 per graph. The suite reads
  fewer; the longer test is `#[ignore]`d;
- each failure off, no crash, three crashes; each documented loss left out; three operations; one
  aggregate group. Two tests go straight to the states where three rows wait to be sent, and to the last
  crash allowed, which a short walk from the start does not reach;
- every list of one or two steps among a send and the 32 forms of the commit (1,122);
- the 240 candidates of the two syntheses, to the end of their graphs: 4,821,682 states.

The list of the hypotheses that apply is the same too, on the designs compared. On others it can be
shorter than the one of Rust, for instance for a relay whose commit writes no row: slice 6 will change
those reports. A second test, on the library made for the tests, changes each hypothesis that is not
listed and checks that the graph stays the same. Five changed declarations, one per primitive, are all
seen.

**What differed on the way, and changed in Rust** (each in its own commit):

- a relay that marks a range listed its steps by kind of failure, then by row: now by row. Only the
  order moved. The engine version is `model/5`, because a counterexample of the same length may differ;
- `consumer_dedup_kept` was listed for a design that sends nothing, where no consumer ever acts.

**Lines of a declaration, against `model.rs`:**

| Mechanism | Library | Rust |
|---|---|---|
| `db_commit` | 30 | 151 |
| `publish`, with the list of statements it shares | 13 | 25 |
| the outbox relay | 37 | 94 |
| the cleanup | 11 | 16 |
| the consumer | 22 | 98 |

The engine and its checks are about 3,400 lines, which these five mechanisms alone do not repay.

**Not compared:** the whole judgement (each verdict and its premises), which is a function of the
graphs and of that list; a range of stocks; `aborted`; id collisions.

### Slice 2: the log, the history and the journal

**Done**, on a local branch. The plan is `docs/superpowers/plans/2026-12-29-library-log.md`.

`append`, `read_check`, the projector, the log's expiry; history and the journal, with their relays,
projector and expiries. One thing is new in the format: the store of the authority, which a step may
ask and an operation may be in (`docs/sketch-format.md` §16).

#### What slice 2 gave

**Neither condition stops the project.**

| Condition | Measured |
|---|---|
| at most 3 times the time of Rust | from 0.45 to 0.57 on a sample of 40 candidates of each of the six syntheses that use these primitives (`db-first` 13.2 s, 6.4 s; `ordered-db-first` 117.9 s, 67.1 s; `journal` 291.6 s, 132.6 s; `journal-db-first` 233.8 s, 107.3 s; `event-first` 14.5 s, 6.6 s; `broker-only-db-first` 0.30 s, 0.15 s). Medians of five runs, by turns |
| at most twice the memory | 0.69: the peak of a process that explores the largest candidate of the `journal` sample is 599 MB in Rust and 413 MB with the library, three runs each |
| no rule of the engine names a primitive | none does: the same test reads the sources |

**The same steps, in the same order, with the same texts:**

- 42 designs: the 8 of slice 1, the 10 reference designs of the log, the history and the journal, three
  made for the test (a positional history, an ordered journal, a log that expires entries not yet
  projected), and their weaker forms. On 9 scenarios, with every hypothesis, without each one, without
  any: 52,622,572 states compared, up to 60,000 per graph. The suite reads fewer; the longer test is
  `#[ignore]`d;
- every label the model can give to a step of these primitives is reached by a walk of the suite and
  compared there: a test lists them, 73 patterns. Four of them, an append or a journal under an
  authority that does not decide there, no reference design has: the test builds two;
- 232 candidates, 40 at most of each of the six syntheses, to the end of their graphs: 35,287,683
  states. All 30,234 candidates, to the end, would take hours and more memory than a desktop has;
- fourteen changed declarations, at least one per primitive, are all seen.

The list of the hypotheses that apply is the same on every candidate of the six syntheses (an
`#[ignore]`d test; the suite reads four of them), with one known difference, recorded by its own test:
with the failure `append_dedup_window` on, the answer of an append is always lost, no step reads
`send_outcome_known`, and the library leaves it out where Rust lists it. No scenario of the catalogue
sets that failure, and the graph does not depend on that hypothesis there. Slice 6 changes the reports.

**Nothing differed on the way that needed a change in Rust.**

**Lines of a declaration, against `model.rs`:**

| Mechanism | Library | Rust |
|---|---|---|
| `read_check` | 11 | 33 |
| `append`, and its window | 31 | 53 |
| the journal | 25 | 55 |
| the projector of the log | 4 | 12 |
| the log's expiry | 11 | 12 |
| the history relay | 13 | 31 |
| the history's expiry | 11 | 14 |
| the journal's projector | 4 | 12 |
| the journal relay | 11 | 22 |
| the journal's expiry | 11 | 13 |

Rust also shares a late retry of 48 lines between the append and the journal.

**Not compared:** as in slice 1, and the candidates of the six syntheses beyond the sample.

### Then

3. `stage`, `release`, the resolver (see the first risk).
4. Batches (a record that stops or holds a pass), id collisions.
5. Names Rust does not know: steps, components, losses and premises become generic (Rust). Then
   `dispatch` and `skips_aged`, in commits that touch no `.rs` file but tests: goal 4.
6. The switch: Keel uses the library, the Rust version stays in the CI as the oracle. Removing it
   is a separate decision.
7. `--library <file>`: a mechanism given by a user, and the first new one.

## Left to the builder

- The names of the fields, as long as `docs/sketch-format.md` explains each.
- How a compiled variant is stored and shared between threads.
- Whether slices 2 to 4 are cut smaller.

## Risks

- **One known place where the two versions will not agree.** The resolver that deletes its commit
  marker keeps its progress in memory. Rust lets it forget that progress for free when ACKs can be
  lost; here F4 costs a crash, and F3 gives a shorter path. The reachable states should be the same,
  the lengths may not be. Either the Rust version changes in slice 3, or this variant is compared on
  verdicts only, and the report says so.
- **The library becomes as hard to read as the Rust.** `db_commit` takes 30 lines for 151 in
  Rust, but it has the most cases: the cleanup takes 11 for 16 ([slice 1](#what-slice-1-gave)).
- **Speed.** M3 measured 1.3 to 1.8 times the native sketch, on graphs of 58,000 to 8.5 million
  states. A synthesis is the opposite: many tiny graphs. Nothing is known there, hence the limit
  at slice 1. Measured there: the library is faster than Rust.
- **Equality hides a common error.** Both versions can be wrong together: slice 0 shows it. The
  comparison proves the migration, not the model.

## Appendix: three primitives on paper

Not run. `+` marks what today's grammar refuses; `def`, `primitive`, `params`, `worker` and
`consumer` are new too.

```text
{ "def": "publish(e)", "do": [
+   "if per_key_order && !dedup && rank[e] != none && exists f in op: (key[f] == key[e] && published[f] > zero && rank[f] != none && rank[f] > rank[e]): stale[e] = true",
+   "published[e] = more(published[e])" ],
  "note": "last_applied is kept up to date the same way" }
```

```text
{ "primitive": "db_commit",
  "params": ["check", "effect", "outbox", "history", "swallows_errors"],
  "cases": [
    { "when": "aborted[self]",
+     "asks": "database",
      "do": ["request[self] = rejected"],
      "label": "DB_COMMIT refused: ABORT already recorded for this id" },
+   { "when": "id_done[self] && commit_replay_is_noop",
+     "asks": "database",
      "label": "DB_COMMIT skipped: operation id already committed" },
+   { "when": "check && available(self) < quantity[self]",
+     "asks": "database",
      "do": ["request[self] = rejected"],
      "label": "DB_COMMIT rejected by in-transaction check" },
+   { "outcomes": [
+       { "operations": [{ "in": "database",
+           "do": ["if by_database: authorize(self)", "id_done[self] = true",
+                  "applied[self] = more(applied[self])"],
+           "writes": [
+             { "if": "effect",  "name": "D",              "do": ["effect_in_db[self] = true"] },
+             { "if": "outbox",  "name": "outbox row",     "do": ["row[self] = pending"] },
+             { "if": "history", "name": "change history", "do": ["change[self] = true"] }],
+           "on_write_error": [{ "when": "swallows_errors || !commit_errors_propagate", "then": "ignore" }] }],
          "label": "DB_COMMIT commits" },
+       { "when": "outbox && !message_ids_unique", "for": "f in op", "guard": "f != self && row[f] != absent",
          "note": "the same operation, without the outbox row", "label": "..." }] }] }
```

A program that ignores the error of one write commits the others: this gives every subset the Rust
version lists. The refusal of the whole transaction (F1) keeps the default, `stop`.

```text
{ "worker": "outbox_relay",
  "params": ["ordered", "positional", "unconfirmed", "gives_up"],
  "for": "e in op",
+ "guard": "row[e] == pending && !(ordered && earlier_unpublished(e)) && !(held(e) && published[e] > zero)",
+ "operations": [
+   { "in": "broker", "do": ["publish(e)"],
+     "refuses": "broker_unavailable || !relay_loses_only_in_outage",
+     "on_error": [
+       { "when": "unconfirmed && !held(e)", "then": "ignore" },
+       { "when": "gives_up && !held(e)", "do": ["row[e] = failed"] }] },
+   { "in": "database", "do": ["if !held(e): row[e] = sent"] }],
  "label": "RELAY outbox row -> broker, ACK received [P]" }
```

What the rules give for this relay, against `model.rs`:

| Deduced | Rust |
|---|---|
| F2: published, the row stays pending | "ACK lost", or "relay crashes before marking it" (1433) |
| F1, `ignore`: not published, the row marked sent | `unconfirmed` (1420) |
| F1, statements: the row marked failed | `gives_up` (1428) |
| F1, `stop`: no step | nothing |

```text
{ "consumer": "consumer", "for": "e in op",
+ "guard": "published[e] > consumed[e]",
  "cases": [
    { "when": "dedup && seen[e]",
+     "operations": [{ "in": "broker", "do": ["consumed[e] = more(consumed[e])"] }],
      "label": "CONSUME: duplicate id detected, ACK (no effect)" },
+   { "operations": [
+       { "in": "consumer_database",
+         "do": ["effects[e] = more(effects[e])", "if dedup: seen[e] = true"],
+         "on_error": [{ "when": "acks_failures || !consumer_redelivers_failures", "then": "ignore" }] },
+       { "in": "broker", "do": ["consumed[e] = more(consumed[e])"] }],
      "label": "CONSUME: business effect + ACK [N+1]" }] }
```

| Deduced | Rust |
|---|---|
| F2: the effect is made, the delivery is not acknowledged, and comes again | "ACK lost", or "consumer crashes before its ACK" (1706, 1755) |
| F1, `ignore`: no effect, acknowledged | `acks_failures` (1702, 1737) |
