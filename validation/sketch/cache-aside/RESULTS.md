# Cache-aside: results

Run on 23/12/2026, after the predictions of [README.md](README.md) were frozen and committed. The
sketch file and the Rust code were not changed in between.

```bash
S=docs/sketches/cache-aside.sketch.json; P=validation/sketch/cache-aside
keel sketch $S --predictions $P/predictions-1x1.json
keel sketch $S --predictions $P/predictions-2x2-withdrawn.json
keel sketch $S --predictions $P/predictions-2x2-assumed.json
```

**54 predictions, 54 right.** So were the three others: the smallest designs, the length of the
shortest counterexamples (7 and 8 steps) and the budget (at most 1,239 states for one check).

| Design | No fault | A crash |
|---|---|---|
| `after+plain`, as built | CONDITIONAL | fails |
| `after+versioned` | CONDITIONAL | fails |
| **`after+lease`** | **holds** | fails |
| `before+plain`, `before+versioned`, `before+lease` | fails | fails |
| `double+plain`, `double+versioned` | CONDITIONAL | fails |
| `double+lease` | holds | fails |

The verdicts are the same with one reader and one writer as with two of each. CONDITIONAL always
means the same here: fails without `fills_before_invalidation`, holds with it.

## What this says

- **The lease is the smallest change that holds without a fault.** It needs no hypothesis on how
  long a reader takes.
- **A second delete adds nothing** in this model, where nothing says how long to wait before it.
- **A versioned fill changes no verdict.** The delete removes the version with the entry, so an old
  fill finds nothing to compare with.
- **No design survives a crash** between the update and the delete. The model has no expiry: in a
  real cache, an entry that expires bounds how long the old value stays.

## What it does not say

- **The score is not worth 54 proofs.** The verdicts rest on five arguments, and these patterns are
  public. It shows that the file means what its author thought, and that the reasoning holds for
  every combination.
- **Nothing about a real program.** The file cites no code, and nobody measured how often the race
  happens.
- **Nothing beyond the sizes:** at most two readers, two writers and one crash, each reader and each
  writer acting once.
- With one reader, `versioned` never has anything to compare: only the runs with two readers test it.

## The time it took

The spec asks for the time from writing the file to the first verdict. Only a part of it is known:

| Part | Time |
|---|---|
| Writing the sketch file, on 19/12/2026 | not recorded |
| Reading it again, working out the 54 predictions, freezing them | 6 minutes, by an AI assistant |
| The first 18 verdicts | 0.14 seconds |
| All verdicts, both sizes | 2 seconds |

About 50 minutes went by between the freezing and the run: the computer was kept free for another
measurement.
