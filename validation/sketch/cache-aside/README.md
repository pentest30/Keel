# Cache-aside: predictions made before the first run

The model is [`docs/sketches/cache-aside.sketch.json`](../../../docs/sketches/cache-aside.sketch.json),
written on 19/12/2026 and only read by `keel sketch check` until now. These predictions were
worked out by hand from that file, with no exploration and no other program.

| File | Sizes | The hypothesis `fills_before_invalidation` |
|---|---|---|
| `predictions-1x1.json` | 1 reader, 1 writer | explored both ways |
| `predictions-2x2-withdrawn.json` | 2 readers, 2 writers | withdrawn |
| `predictions-2x2-assumed.json` | 2 readers, 2 writers | assumed |

**These patterns are public.** The race of `after+plain` is well known: that Keel finds it is a
control, not a discovery. Deleting before the update, deleting twice and the lease are also
described in public, with their weaknesses. What is tested is whether the file, as written, and
the reasoning by hand give the same verdicts for every combination.

**The 54 verdicts are not 54 independent tests.** They rest on five arguments:

1. A fill that comes after the last delete keeps the old value, and a delete takes the version
   away with the entry (`plain`, `versioned`).
2. With `before`, nothing deletes the entry after the update.
3. With a lease, the last delete refuses every fill that began before it.
4. The hypothesis has the same effect as a lease on the last delete.
5. A writer that stops between its update and its last delete leaves the old value, whatever
   the fill does.

## Predicted in addition, not in the frozen format

No hash covers these: the date of the commit does. They hold at both sizes above.

- **The smallest designs that hold, without a fault:** `after+lease` when the hypothesis is
  withdrawn; the design as built, `after+plain`, when it is assumed. With a crash, none, either
  way.
- **The length of the shortest counterexamples**, as the number of steps in `counterexample`, the
  same with the hypothesis withdrawn or assumed when both fail: 7 for every failing verdict of
  `after` and `before`; 8 for `double`, whose writer has one more step.
- **The budget:** every check ends within the file's 4 million states.

This file is not changed after the first run. The results are in another file.
