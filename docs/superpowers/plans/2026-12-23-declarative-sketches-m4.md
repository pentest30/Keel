# Declarative sketches, M4: hypotheses, sources, predictions

**Goal.** On a sketch file, a hypothesis that no source settles is explored both ways, and a verdict that rests on it is CONDITIONAL. Sources, the export and frozen predictions work as they do on the native presence sketch.

**Spec.** `docs/sketch-format.md`, sections 7 and 8, and the declarative sketches spec (kept outside the repository): section 4 (hypotheses, predictions, unchanged outputs), A1 (CONDITIONAL and predictions), A5 (sources and export).

## What changes for a user

- **`keel sketch <file>`, with a hypothesis neither chosen nor sourced.** It was withdrawn, a rule M1 set "until M4". It is now explored both ways, as native does. `--withdraw` gives the former result.
- **`keel sketch replay` keeps its rule**: a hypothesis not given is withdrawn. A replay asks whether the sketch allows what was observed, and withdrawing a restriction allows the most.
- **New options of `keel sketch <file>`**: `--sources`, `--export`, `--every-end`, `--predictions`, with the native meaning.
- **`keel predictions freeze <file> --sketch <sketch file>`** also records the SHA-256 of the sketch file.

## Decisions

1. **`src/sketch_presence.rs` does not change.** It is the oracle. The types of `src/sourcing.rs` it fills with constants take a lifetime instead of `&'static str`; its text stays the same.
2. **The ways to run** are the product of the values of each hypothesis, first declared in the outer loop, closed under `implies`, each once, weakest first. A combination that makes a withdrawn hypothesis true is dropped. Assumed and withdrawn by implication is an input error. This is native `runs` for any number of hypotheses.
3. **Unsettled** means that the value changes from one way to another. A hypothesis with no source can still have one value: an assumed one implies it, or it implies a withdrawn one. Its line says so. Native calls it "explored both ways" and runs it one way: only the text differs.
4. **At most 6 unsettled hypotheses** (64 ways, each a whole matrix). More is an input error that says how to settle some.
5. **The JSON has the native shapes**: with one way, what it was; with several, `{unsettled, verdicts, checks}` for a design and `{unsettled, verdicts, runs}` for the matrix.
6. **The export's `fields` stay empty.** The file describes a state with one template, not part by part. The format already allows it.
7. **The sketch file's SHA-256 goes into the freezing record**, `<file>.sha256`, as a third line. Freezing also checks every name of the predictions against the sketch, since a typing error could not be corrected afterwards.
   - `--sketch` is required, except for `presence`, which is also a native sketch.
   - A sketch file that changed since is refused, as changed predictions are.
   - Predictions frozen without it are compared, and the comparison says that nothing shows whether the file changed. Those frozen before this format stay comparable.
   - The native sketch refuses predictions frozen for a sketch file.
8. **Predictions get `params`**, the sizes by name. `connections` stays, for the parameter of that name. M5 needs two sizes for the cache-aside, and cannot change the format once its predictions are frozen.

## Out of M4

- `--report` and `--every-value`: the spec does not ask for them on a file.
- **The cache-aside is still never explored.** Its predictions are frozen at M5, before any calculation. The tests of what presence does not have (three hypotheses, two sizes) use the tiny sketch.
- What a mechanism guarantees (spec section 12) comes after M5.

## How it is checked

| What | Against |
|---|---|
| The ways to run | native `runs`, on the nine uses of its two hypotheses; the tiny sketch with three |
| The verdict over the ways | native `overall`, on every list of one to three verdicts |
| The matrix and one design, nothing settled, 1 connection | the native command's JSON, in the CI |
| The same at 2 connections, 240 verdicts | the native command's JSON, run locally: each way is already compared by M2 |
| Sources, export, wrong ends | the native command, with the demo sources of the tests |
| Predictions | the native comparison; a changed sketch file; a record without its SHA-256 |

**Tests that change**, because they state the rule of M1: `cli_runs_the_matrix` and `cli_matrix_json` in `tests/sketch_interp.rs` now withdraw the hypotheses by name.
