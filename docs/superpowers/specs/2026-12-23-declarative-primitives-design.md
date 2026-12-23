# The catalogue's primitives, written in the sketch language

Date: 2026-12-23. Status: **design for review. Nothing is built.**

Preconditions set when this was planned: the declarative sketches are finished (M5 is pull
request 45, open at this date) and the common run report exists (`7a58bd9`, merged). The first
one must be merged before any code of this design.

## Decisions for the maintainer

Each has a recommendation, and the rest of the document follows it.

1. **The traces the Rust model lacks are added to it first** (slice 0), rather than tolerated in a
   list. One of them is a wrong VERIFIED.
2. **A primitive says what its program does with an error it sees** (`on_error`). The plan allowed
   nothing about failures. This is the code's reaction, not the failure's effect.
3. **The 19 properties stay in Rust** and read a short list of facts the library defines, rather
   than moving to the library too.
4. **Slices 0 and 1, then a decision on measured numbers,** rather than a commitment to all eight.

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

### The rule finds traces the engine lacks

Applied evenly, the deduction gives traces `model.rs` does not have. One of them changes a
verdict **today**:

> Design `STAGE → DB_COMMIT[check+effect] → RELEASE`, no resolver, two operations that both fit in
> the stock. No crash, no lost ACK, no
> rollback, no outage. Every hypothesis has a source, except `send_outcome_known` ("a send the
> broker accepted is never reported to the handler as failed"), which the sources contradict.
> **Keel answers VERIFIED**, LIV-05 included. Yet the broker can accept the `STAGE` and the
> handler see a failure: the event is staged, nothing will ever release or discard it, and LIV-05
> ("staged events are eventually resolved") is false.

`PUBLISH`, `APPEND` and `JOURNAL` have the "response lost" variant. `STAGE` and `RELEASE` were
never given one. The scope is narrow: the catalogue's commit-gated design has a resolver, which
discards the event, and with one crash allowed Keel already rejects this design. It is still a
wrong VERIFIED.

The full list is under [Slice 0](#slice-0-the-oracles-own-gaps).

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
- A new verdict on an existing design, apart from slice 0.
- Synthesis does not propose a mechanism added by a file, unless the file says so.

## Anti-goals

- **An engine rule that names a primitive.** If `relay` or `stage` appears in the interpreter, the
  design has failed.
- **A keyword whose meaning hides in the interpreter** (`committed`, `preserve_previous_state`).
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
repairs the wrong VERIFIED for a small cost, and gives nothing for the next mechanism. **This is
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

A store says when it can refuse a call, and which hypothesis excludes an unknown outcome:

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
- **F3, unknown outcome.** The last operation may be done while the handler sees an error. The
  store's hypothesis excludes it. An operation can give its own condition: an append also loses its
  response when the deduplication window is modelled.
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
- F3 followed by `leave` or `ignore` is the success itself: no step;
- with `lost_acks`, F2 has no crash variant for a process without memory: it would reach the same
  state for one more crash;
- two steps with the same label and the same next state are one.

The rules apply to every outcome of a step, worst cases included.

### 4. Hypotheses and settings are values

Today a sketch's hypothesis can only hold a run back (`blocks`). The catalogue's hypotheses do
something else: without them, traces appear. A guard may therefore read a hypothesis, and the
problem's settings (`lost_acks`, `per_key_order`, `dedup`, the documented exceptions), as booleans.

- The 12 hypotheses Keel models move to the library. The other 22 have no trace: they stay in
  Rust, and give UNKNOWN as today.
- A modeled hypothesis **applies** to a design when one of its steps reads it. This is deduced,
  where `Hypothesis::applies` lists it by hand.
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
does not read it, and fails, when the problem requires publication. This is already so in Rust, where a row marked failed still counts
and "LIV-01 reports that".

### 7. What else knows the primitives

| Part | What happens to it |
|---|---|
| `model.rs`, transitions | replaced; kept as the oracle, for tests |
| `verify` | reads the facts of section 6 instead of `Durable` |
| `liveness`, `ablation`, `migrate`, `unknowns` | unchanged: they read graphs, verdicts and design files |
| `repair` | its lines about `dispatch` and aged rows ("part of the design, never proposed") read a mark of the declaration |
| `describe`, required capabilities, MCP schema, words of the interface | read from the declaration (text, `needs`, parameters) |
| synthesis vocabulary | the variants the library marks as proposed; the weak ones are still never proposed |
| pruning rules S01-S11, W1-W7 | stay in Rust for the known primitives. "A worker without input" and "a record nobody reads" (W1, W2) are deduced from what each declaration reads and writes, for all |
| `recognize` (pattern names) | stays; an unknown mechanism has no pattern name |
| the simulator | stays; see the non-goals |

The plan had `requires` and `provides` fields. Reads and writes already say it, so nothing is
declared twice.

## How we know it is right

**Same list of steps, state by state.** A test explores a design with the Rust version. At each
reachable state, it compares the two **ordered lists of steps**: label, fairness, next state. A
function translates a library state into a Rust state, and the test checks that two different
states never translate to the same one.

If the lists agree everywhere, the graphs are the same. So are the verdicts, the state counts, the
lengths of the counterexamples, the fingerprints that find duplicate designs, and the results cut
by the budget. This is stronger than comparing verdicts and counts, and simpler.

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
engine must not learn the exceptions. So the missing traces are added to `model.rs` first, one
commit each, test first:

| # | Missing | Expected effect on verdicts |
|---|---|---|
| 1 | the response of `STAGE` or `RELEASE` lost (F3) | **LIV-05 changes** in the case above; `send_outcome_known` then applies to both |
| 2 | two worst cases at once: the response lost of a commit that swallowed an error, or whose outbox row an id collision dropped; a range marked sent by a relay that does not look at the error | none expected: each alone already breaks the same properties |
| 3 | the response lost of a late append retry that wrote a second record | none expected |
| 4 | a refusal when the call would write nothing: a commit refused by an ABORT or already done, an append or a journal entry already there, a `RELEASE` refused or already done | none expected: only the handler's status differs |
| 5 | an `AUTHORIZE` read that fails | none expected, same reason |

"None expected" is reasoning, not a result: the slice runs the whole suite, and lists every verdict
and state count that moves. If 4 and 5 make the `db-first` synthesis more than a quarter slower,
they are dropped, `asks` stays only where the Rust version has a refusal today, and the format says
that this is a known limit.

### Slice 1: the transactional outbox

`db_commit`, `publish`, the outbox relay (all its variants but `skips_aged`), the cleanup, the
consumer, the crash and the client's retry. It covers the dual writes and the outbox family. Used by
tests only.

- F5 and `leave` serve only `dispatch`. They are written now and tested on a small library made for
  the test, or goal 4 could not hold later.
- Id collisions wait for slice 4: until then, the comparison keeps `message_ids_unique` assumed.
- Speed is measured on the designs of the `db-first` synthesis that use only these primitives.

**It stops the project if** the limits of cost are exceeded on those designs, or if a rule of the
engine has to name a primitive. Then approach D stands, with slice 0 already merged.

### Then

2. `append`, `read_check`, the projector, the log's expiry; history and the journal, with their
   relays, projector and expiries.
3. `stage`, `release`, the resolver. The variant that deletes its marker is the one place where
   the two versions differ in shape: Rust lets it forget its progress for free when ACKs can be
   lost, where F4 costs a crash and F3 gives a shorter path. The reachable states should be the
   same, the lengths may not be. To settle there.
4. Batches (a record that stops or holds a pass), id collisions.
5. Generic steps in the design files (Rust), then `dispatch` and `skips_aged` in commits that touch
   no `.rs` file but tests: goal 4.
6. The switch: Keel uses the library, the Rust version stays in the CI as the oracle. Removing it
   is a separate decision.
7. `--library <file>`: a mechanism given by a user, and the first new one.

## Left to the builder

- The names of the fields, as long as `docs/sketch-format.md` explains each.
- How a compiled variant is stored and shared between threads.
- Whether slices 2 to 4 are cut smaller.

## Risks

- **The library becomes as hard to read as the Rust.** `db_commit` takes about 30 lines below for
  about 140 in Rust, but it has the most cases. Measured at slice 1.
- **Speed.** M3 measured 1.3 to 1.8 times the native sketch, on graphs of 58,000 to 8.5 million
  states. A synthesis is the opposite: many tiny graphs. Nothing is known there, hence the limit
  at slice 1.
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
+   { "when": "committed[self] && commit_replay_is_noop",
+     "asks": "database",
      "label": "DB_COMMIT skipped: operation id already committed" },
+   { "when": "check && available(self) < quantity[self]",
+     "asks": "database",
      "do": ["request[self] = rejected"],
      "label": "DB_COMMIT rejected by in-transaction check" },
+   { "outcomes": [
+       { "operations": [{ "in": "database",
+           "do": ["if by_database: authorize(self)", "committed[self] = true",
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
