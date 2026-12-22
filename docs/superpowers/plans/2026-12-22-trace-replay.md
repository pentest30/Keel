# Trace replay: does a sketch explain what a program did?

**Goal.** Given a sketch file and a trace observed on a real program, say whether the model can
explain the trace and, if not, show the first event it does not explain.

**What it is for.** `src/sourcing.rs` checks that the code a model cites exists. Nothing yet checks
that a real execution is one of the model's. Replay comes before any extraction of models from
code, because it is what will judge an extracted model.

## Three files

| File | Holds | Knows about |
|---|---|---|
| `*.sketch.json` | the model | nothing outside itself |
| `*.trace.json` | what the program did, in the program's own words | neither the sketch nor its step keys |
| `*.map.json` | which event each step of the sketch looks like from outside | both |

The trace stays free of the sketch's names so that it can be judged by another sketch later. The
sketch language does not change: what is observable is said in the map.

**Trace.** `{format, program, recorded?, traces: [{name, events}]}`. An event is
`{event, values?}`, or `{gap: "why"}` where the recording is known to be incomplete. Events are in
the order they happened (one total order). Replies are recorded as events, like commands.

**Map.** `{format, sketch, steps: [{step, event, values?}], invisible: [step], ends: [event]}`.

- Each step key of the sketch is in `steps` or in `invisible`, once. A key left out is an error: an
  invisible step makes the model accept more, so it must be written down.
- Several steps may give the same event: the first read and the read after a timeout are both
  `FIND`.
- `values` are templates of the sketch language, read in the scope of the step's label, at the same
  moment. `{"id": "{i}"}` is the identifier the step handles.
- `ends` lists the events that end the program's work.

**An event is explained by a step** when the map gives the step that event's name and every value
of the map equals the value observed, as text.

## The calculation

`C0` is the initial state closed under invisible steps. `Ci` is every state reached from `Ci-1` by
a step that explains event `i`, closed the same way. All compatible states are kept.

- **Concrete states only.** The symmetry reduction would make `id-1` and `id-2` the same.
- **Budget**: the number of (position, state) pairs kept, initial state included. Its default is
  the sketch's `max_states`.
- **Missing information widens the set.** Across a `gap`, any step may happen. A value the map
  needs and the event lacks matches any value. If the set still empties, the trace is incompatible;
  if it does not, the result is INCONCLUSIVE.

| Result | When |
|---|---|
| COMPATIBLE, complete | every event explained, and the last one is in `ends` |
| COMPATIBLE, prefix | every event explained, the last one not in `ends` |
| INCOMPATIBLE | some `Ci` is empty after an exhaustive search: longest explained prefix, states just before, events expected, event received |
| INCONCLUSIVE | budget reached with no witness path, or information missing |

An event no step gives is incompatible, and the report says the map does not know it. No result is
called VERIFIED. The report ends with its scope: accepted traces do not prove that the model covers
the program, and a rejected one refutes the sketch, its configuration and the map together.

**In the code.** The sketch's format and language do not change, but its compiler takes the map's
templates (`compile_seen`) and each successor carries their values (`Succ::seen`). Without a map
there are none.

## The command

`keel sketch replay <sketch> <map> <trace> [--design <code>] [--<param> <n>] [--faults <list>]
[--<flag>] [--assume <h>] [--withdraw <h>] [--max-states <n>] [--json]`, next to `keel sketch check`.
Without `--design`, the design as built. JSON gives a witness path per trace.

## Steps, one commit each

1. This plan.
2. The account sketch, its map, the traces and the expected results, frozen with their SHA-256,
   before any replay code exists.
3. The engine (`src/sketch_replay.rs`) and the command, with the known-answer test and the engine's
   own tests: invisible steps, two compatible states a later event separates, identity kept on
   symmetric indices, gaps, budget.
4. `README.md` and `docs/trace-format.md`.

## The known-answer test

Two small teaching programs, one in C# and one in Java, follow the same table: 9 states, 14
transitions. A driver played the remote service and the store. This is a test whose answers are
known, not a prediction.

- The 28 recorded traces (14 each) are compatible and complete.
- 6 mutated programs diverge at a known event. No recording of these exists: the traces are written
  by hand from the table of mutations, up to the first divergence.
- Every strict prefix of a recorded trace is a compatible prefix, not a complete trace.
- A budget too small gives INCONCLUSIVE.

The account model is deterministic and fully observed, so this test alone would pass with an engine
that keeps one state. Hence the engine's own tests in step 3.

## What the sketch format could not say

Found while writing the account sketch. Nothing is added to the language here.

1. **A program's step cannot wait for a reply.** A run always takes its next step, and an `if` reads
   no shared state. The program's sends are therefore actions guarded by a position variable, not
   steps of a run. Two or more handlers would need that position per index.
2. **A step has no free result.** `cases` are deterministic, so each possible reply is an action.
3. **A variable cannot hold an index.** The identifier received is kept as a set of one element.
4. **One initial state.** A trace that starts in the middle of a run has nothing to start from.
5. **Nothing says what is observable.** That is the map's role.
