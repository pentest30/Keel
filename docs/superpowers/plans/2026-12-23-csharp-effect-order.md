# Order and conditions of the effects: plan

Status: definitions fixed on 2026-12-23, before any code. The format as built goes to
`docs/effects-format.md`.

**Goal.** For the entries of an inventory, say between the effects already listed:

1. the order: A always before B, A maybe before B, or unknown with the reason;
2. the conditions an effect depends on, quoted with file and line;
3. the windows: two lasting writes, and what can stop the program between them.

**Why.** The inventory says that a call exists, not when it runs. A flow that saves in two places and
stops in between is a defect of order, and nothing in the inventory shows it.

**Not here.** Extracting a model, proving anything about the program, values of data, Java.

## Who does what

- **The reader writes facts**: for each method followed, a graph of points (calls, tests, exits), in a
  new optional field `flows` of the inventory. Format 1 stays; an inventory without it is read as before.
- **Keel computes** order, conditions and windows from the graph and its catalogue: the reader does not
  know which call writes. Rust tests need no .NET, and another reader could write the same field.

The graph is per method and linear in its calls. Order between two paths is composed through the ids,
never listed by the reader.

## Roslyn's `ControlFlowGraph`: tried, not used

It unfolds `foreach`, `using`, `lock`, `??`, `?.`, `||`, `switch`. What matters here is missing or
gets in the way:

- a `finally` is on no edge: it must be copied on each way that crosses it, and once for exceptions;
- a throw has no edge: every call needs one to the catches that surround it, then out;
- a lambda or a local function is a graph of its own, to be placed where it runs;
- its operations are copies: a call no longer matches the one the inventory lists.

So the reader follows the operations it already reads for the inventory, from the end to the start
(`Flows.cs`). The definitions and the frozen answers below did not change with this choice.

## Definitions

1. **Over** means returned, and awaited when the call gives a task. `ConfigureAwait` is seen through.
   A task kept in a variable assigned once is over where it is awaited; one given to `Task.WhenAll`,
   where that is awaited; one returned without `await`, at the end of the method.
2. **A always before B**: no way reaches B without A being over. **Maybe**: some way has A over, then B.
   **Unknown**: B may start while A is not over, or the reader does not know when one of them runs.
   Otherwise A is never before B. It is about ways through the code: two tests of the same value are
   two tests.
3. **Through methods**: the relation is the one of the two calls where the paths part. "Always" also needs
   A to be over each time every method above it ends normally; otherwise "maybe".
4. **One call, several bodies**: implementations of an interface are alternatives, never both. The
   handlers of an event all run, in an unknown order. What a call is declared to lead to starts after
   it, and nobody says when it ends: unknown from there.
5. **A function given to a library** starts after it is given; when it ends is unknown. Three families are known
   to run it before they are over: `Task.Run`, EF Core's execution strategies, Polly (which may end
   without it).
6. **Refused, so unknown with a reason**: a call not awaited, a sequence written with `yield` outside of the loop
   that reads it, a function given to a method of the code, a call that the graph does not hold.
7. **A condition** of an effect is a test from which one side always leads to it and another may not
   (control dependence). An early return is one. A whole `a || b` is one condition, a `switch` too.
8. **A lasting write** is a kind of the catalogue (`db.write`, `http`, `message.*`, `file`), less the
   methods that only read. In doubt it lasts. An `unknown` call may write too: the report names them.
9. **A window** is told in the method where the two writes part, between neighbours: A, then B, with
   nothing that writes in between. Three writes in a row give two windows. Marked, never dropped: in a
   transaction, only after an exception, from one turn of a loop to the next.
10. **A stop** is a way out between the two that no longer leads to B: a test that leaves, a call that
    throws and is not caught on the way. The process may stop anywhere: said once.

Made precise while building, the frozen answers unchanged: a test that is only read after the effect, in
the next turn of a loop, is no condition of it (7); reading or setting a plain `{ get; set; }` property
cannot throw (10).

## Known answers

`tests/fixtures/effects/trips/`, a program on the base library alone, one entry per construct. Expected
answers written by hand and frozen with SHA-256 before the code, with those of five changes: two writes
swapped, an early return added, an `await` removed, two calls put in a `WhenAll`, a write moved to a
`finally`. If a result differs, the difference is explained; the expected answer stays.

`detours/` came later, for the ways that are less straight: `break` through a `finally`, `goto`, a nested
`try`, a loop that leaves a sequence before its end. Its answers were written by hand before the reader
ran on it, and are not frozen: two windows that the hand had forgotten were added, as the file says.

## Steps

1. This plan, the program, its answers, frozen.
2. The reader's `flows`, the inventories in the repository written again.
3. Keel: order, conditions, windows; `keel sketch order <effects> [--json]`.
4. The five changes, in `check.sh` and in the Rust tests.
5. Docs. A trial on a private code base: read what it shows, and say whether noise hides the useful window.
