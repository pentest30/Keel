# The sketch format

**Status:** validated by the maintainer on 19/12/2026, with the hypothesis
`fills_before_invalidation` kept in cache-aside. M1 is done: read by `keel sketch check` and
`keel sketch FILE`; equal to the native sketch at 1 connection (720 checks). M2 is done: the
exact symmetry reduction and the matrix; equal to the native sketch at 2 connections
(verdicts, minimal designs, state counts, lengths of the counterexamples). M3 is done: equal to
the native sketch at 3 connections, for two designs, within the limits of time and memory
([section 14](#14-what-a-file-costs-against-the-native-sketch)). M4 is done: a hypothesis no
source settles is explored both ways, and sources, the export, wrong ends and frozen
predictions work on a file ([section 15](#15-sources-export-and-predictions)). M5 is done:
cache-aside, explored after its predictions were frozen
([results](../validation/sketch/cache-aside/RESULTS.md)), and a guide,
[writing-a-sketch.md](writing-a-sketch.md): start there to write a file. This document is the
reference. It covers the declarative sketches' format, and two cases written in it:

- [`sketches/presence.sketch.json`](sketches/presence.sketch.json), the presence case of
  `src/sketch_presence.rs`;
- [`sketches/cache-aside.sketch.json`](sketches/cache-aside.sketch.json), the new case (A3).

A third file, [`sketches/account.sketch.json`](sketches/account.sketch.json), states no property: it
is replayed against the traces of real programs ([trace-format.md](trace-format.md)).

The decisions behind it, as validated on 19/12/2026:

- **D1.** The file is JSON. Guards and effects are short expressions in strings, read by a
  small hand-written parser.
- **D2.** Step 1 covers sketches shaped like presence: fixed programs, and holes that choose
  between variants. The saga and outbox sketches stay in Rust.
- **D3.** The language is closed. A file holds no Rust. A missing construct is added to the
  language, with its tests.

The last section maps every construct of `advance` and `successors` in
`src/sketch_presence.rs` to a line of the presence file.

## 1. The file, field by field

**Arrays wherever order matters.** Keel's `serde_json` is built without `preserve_order`, so
the keys of a JSON object come back sorted, and a duplicate key silently replaces the first.
Every collection whose order means something is therefore an array of objects, each with a
`name` or `key`. These collections are holes, runs, steps, actions, faults, scenarios,
hypotheses and state. Objects appear only as records, where order does not matter.

**Notes.** Any object may carry a `note` field, which the interpreter ignores. JSON has no
comments.

| Field | Content |
|---|---|
| `format` | `1` |
| `sketch` | the sketch's name. It is the `sketch` field of the export, and the name predictions refer to |
| `params` | `{name, min, max, default}`. A size given on the command line must fall between `min` and `max` |
| `max_states` | the default state budget, required. The command line can override it |
| `index` | the sets of indices: `{name, size, symmetric, show}`. `size` names a parameter. `show` is the display name, with `{n}` counting from 1 (`c{n}` gives `c1`, `c2`) |
| `enums` | `{name, values, show?}`. The first value is the initial one. `show` maps a value to another display text (`absent` → `-`) |
| `phases` | per-index life cycles: `{name, over, values}`. This declares a variable `name: over -> phase`, whose initial value is the first value. A run can be bound to a phase (section 4) |
| `state` | the shared variables: `{name, type}`. Each starts at the initial value of its type |
| `holes` | the design's choices, in order: `{name, options, as_built, within?}` for a choice between options, `{name, flag: true}` for a flag that is off as built |
| `constraints` | expressions over the holes. A design is valid when every constraint holds |
| `actors` | who takes a step, as shown in traces and in the export: `{name, per?, title, optional?, flag?, phrase?}`. An optional actor acts only in the scenarios that list it, or when its `flag` is on the command line (`--manual`). `phrase` is the text the report adds when it is present (`, the user sets busy`), and `flag` is also its key in a check's JSON (`manual`) |
| `runs` | the programs, in order (section 4) |
| `actions` | the environment's moves, in order (section 5) |
| `faults` | faults with a budget, in order (section 5) |
| `hypotheses` | named restrictions on the interleaving (section 7) |
| `derived` | named values computed from the state: `{name, value}` |
| `properties` | `{name, always: P, needs?}` or `{name, converge: P, ends_by?}` (section 8). `needs` lists the optional actors without which the property is not checked |
| `scenarios` | the matrix's columns: `{name, property, faults, actors?}` |
| `describe` | the template that describes a state in traces |
| `report` | the texts of the reports that are specific to the case: `title` (`Presence sketch`), `size` (a template on the parameters), `columns` (what the columns check), `stays_wrong` (the end of a `converge` counterexample) |

## 2. Types and values

| Type | Values | Initial value | Display |
|---|---|---|---|
| `bool` | `true`, `false` | `false` | `true`, `false` |
| an enum `E` | its values | the first value | the value's name, or its `show` text |
| an index `I` | `1` to `size(I)` | (none: only bound variables have this type) | the index's `show` text |
| `set I` | sets of indices of `I` | `{}` | `{c1, c2}`, in index order |
| `ordinal` | ordered values that are only compared | all ordinals equal | none: displaying an ordinal is an error |
| `T?` (`ordinal?`, `E?`) | a value of `T`, or `none` | `none` | as `T`; displaying `none` is an error |
| `I -> T` | one `T` per index | the initial `T` everywhere | not displayed whole |

**Ordinals.** An ordinal is never displayed and never computed with. It is compared
(`==`, `!=`, `<`, `<=`, `>`, `>=`), copied (`ver = v`), or given a new value with `new`, which
is a value greater than every ordinal in the state. After each step, the interpreter
renumbers ordinals densely and keeps their order, as `renumbered` does. A `none` takes no
part in the renumbering. This keeps the state space finite.

**A `T?` where a `T` is expected.** Comparing it with `<`, `<=`, `>` or `>=`, or assigning it
to a `T` (`if v != none: ver = v`), takes its value. When it is `none`, the step stops with
an error that names the step: guard it, as the presence file does.

## 3. Expressions, statements and templates

### Expressions

```
expr     := cond
cond     := implies ( '?' expr ':' expr )?
implies  := or ( '=>' implies )?
or       := and ( '||' and )*
and      := not ( '&&' not )*
not      := '!' not | cmp
cmp      := sum ( ( '==' | '!=' | '<' | '<=' | '>' | '>=' | 'in' ) sum )?
sum      := atom ( ( '+' | '-' ) atom )*            -- set union and difference only
atom     := 'true' | 'false' | 'none' | 'new' | 'self'
          | name | name '[' expr ']'
          | '(' expr ')'
          | '{' '}' | '{' expr ( ',' expr )* '}'     -- set literal
          | '{' var 'in' INDEX '|' expr '}'          -- set comprehension
          | ( 'exists' | 'forall' ) var 'in' INDEX ':' expr
          | 'running' '(' run ')' | 'at_first' '(' run ')' | 'at' '(' run ',' KEY ')'
          | STRING                                   -- only inside templates
run      := RUN | RUN '(' expr ')'
```

- `&&`, `||`, `=>` and `? :` evaluate only what they need.
- There is no arithmetic and no order on indices: a guard that names "the previous index"
  would break the symmetry. Opening in order is the `lowest` option of an action
  (section 5).
- A quantifier's body runs as far right as it can, so put it in parentheses inside a larger
  expression.
- A quantifier or a comprehension ranges over an index set only, never over the state.
- **Names.** A name resolves, in this order, to:
  - a variable bound by `for`, `exists`, `forall` or a comprehension;
  - `let`;
  - a local of the run;
  - a derived value;
  - a state variable or a phase;
  - a hole.

  An enum value (`fresh`, `busy`, `close`) is read according to the type the expression
  expects. A variable and an enum value with the same name is an error. Run names have
  their own namespace: they appear only in `running`, `at_first`, `at`, `start`, `stop`,
  `spawn`, `blocks` and `actor`.
- **Run predicates.**
  - `running(r)`: the run is in progress.
  - `at_first(r)`: it is in progress and has not taken a step yet.
  - `at(r, key)`: it is in progress and its next step is `key`.

### Statements

Statements are the strings of a `do`, applied in order. Each one sees the state left by the
one before.

```
stmt := 'let' name '=' expr                  -- a value for the rest of the step and its label
      | name '=' expr                        -- a variable or a local
      | name '[' expr ']' '=' expr           -- one element; with a set index, every element of the set
      | 'if' expr ':' stmt
      | 'start' run | 'stop' run
```

- Assigning a phase starts or stops the run bound to it (section 4).
- `start` and `stop` act only on runs that are not bound to a phase.
- `stop` ends a run without its `end`, and resets its locals.

### Templates

Labels, run and actor titles, and `describe` are templates. A template is text with holes:

- `{expr}` displays a value (section 2).
- `{for v in I [if P]: 'item' sep 'text' [else 'text']}` displays `item` for each index that
  satisfies `P`, separated by `sep`. If no index satisfies `P`, it displays the `else` text.
- In a template, `{` always opens a hole. A hole ends at its matching `}`, so `{{self}}` is
  the hole of the set literal `{self}` and displays `{c1}`.
- A string in single quotes inside a hole is itself a template.
- `{run}` is the title of the current run, and `{self}` the index it serves.

**A label also identifies its transition.** The explorer interns labels by their text, and
a label that is under strong fairness in one step and not in another trips a `debug_assert`
(`explore.rs`). Two steps whose labels can render the same text must therefore have the
same `steady` value.

- **Effect on verdicts.** For `converge`, `bottom_components` and `fair_cycle_in` use only
  the `steady` flag (`g.fair`), not the fairness class. The wording of labels does not
  change presence verdicts.
- **Labels in this file.** The presence file still copies the native labels word for word,
  so that traces read the same and the step keys of a trace can be compared directly.

## 4. Runs, steps and the flow of control

**A run** is a program with a position and locals: `{name, per?, phase?, title, steady,
locals, steps, end?}`.

- With `per`, there is at most one run of that kind per index, and `self` is that index.
  Without `per`, the run is unique.
- **Locals.** The locals start at their initial values and are reset when the run ends.
- **`end`.** Statements applied in the same transition, once the last step is done. When
  `end` leaves the run's phase, the run stops but keeps its locals until its `end` is done:
  the statements after the phase change still read them.
- **Steadiness.** Every step of a run is steady when the run's `steady` is true.

**A step** is `{key, text, if?, do?, label}`, or `{key, text, if?, do?, cases}`. A `cases`
entry is `{when?, do?, label}`.

- The step applies its `do`.
- It then takes the first case whose `when` holds, evaluated on the state the `do` left. A
  case without `when` comes last.
- It applies that case's `do`.
- The label is rendered right after the chosen case's `do`, with every `let` visible. That
  is before the next step is chosen, so before an `end_if`, the run's `end` and the reset of
  its locals: when `close.read` ends the run, its label still shows the set it read, as the
  native label does.
- One step is one transition: one real wait, or one atomic operation of the store
  (fidelity rules 1 and 2).

**`if` skips a step; it never makes the run wait.** The next step is chosen as soon as the
previous step ends, in the same transition, on the state that step left. It is the first
following step whose `if` holds.

- **End marker.** An `{end_if: P}` element ends the run there when `P` holds.
- **Last step.** When no step is left, the run ends.
- **First step.** A run always has one on its initial locals, in every design. When a design
  does without the run, the guard that starts it says so. Otherwise its `end` would apply in
  the middle of the statement that starts it; with `p[{set}] = v`, one index would act before
  the other, and the positions of a symmetric index would not be interchangeable.
- **Scope of `if` and `end_if`.** Both read only holes, locals and `self`. A condition on
  shared state would be a hidden restriction on the order (section 6 of the spec).
  `keel sketch check` rejects it. The only ways to make a run wait are hypotheses
  (section 7).

**A run starts in one of three ways:**

1. **Bound to a phase** (`"phase": "close"`). The run is in progress exactly while its index
   is in that phase. Every index starts in its phase's first value, so a run bound to that
   value is in progress in the initial state, at its first step.
   - Setting the phase starts the run at its first step. Setting it to the same value does
     nothing.
   - Leaving the phase stops the run, as a crash does.
   - Its `end` must leave the phase. The open handler's `end` sets `idle`, or `close` when
     the client has gone, which starts the close handler in the same transition (`finish`).
2. **By `start r(i)`** in an action. The run is placed at its first step. `client.heartbeat`
   does this and takes no step itself.
   - Starting a run in progress restarts it. A step that restarts its own run, by `start` or
     by its phase, leaves it at its first step.
3. **By `spawn`** in the action list: `{spawn: r, guard}`. When `r` is not running and the
   guard holds, the run starts and takes its first step in the same transition. That
   transition has the key, label, actor and steadiness of that first step. The reconciler
   starts this way. `spawn` has no key of its own, and applies only to a run without `per`.

## 5. Actions, faults and actors

**An action** is the environment's move: `{key, text, for?, actor, steady, guard, do,
label}`, or the same with `cases`.

- `for: "c in conn"` produces one action per index.
- A group `{for, actions: [...]}` takes the indices in the outer loop and the actions in
  the inner one. Clients use it: for each index, open, then close.
- `lowest: true`: among the indices whose guard holds, only the lowest takes the action.
  This is how connections open in order. On a symmetric set, the interpreter checks at each
  use that every index whose guard holds is interchangeable with the lowest: the same values
  in every array, the same membership in every stored set, the same run state. If one is
  not, the exploration stops with an error. The reduction then stays exact: choosing the
  lowest or another of them leads to the same class of states.

**A fault** is `{name, key, text, budget, actions}`.

- Its actions take the action form, without `steady`: a fault is never steady.
- They share the fault's key and its budget, which the interpreter counts in the state.
- A fault acts only in the scenarios that list it.
- A program never contains a fault (section 6 of the spec).

**Actors.** `actor` names a declared actor (`client(c)`, `cache`), or a run (`reconciler`,
`write(w)`), whose title is then used. A run's steps have the run as their actor.

## 6. The order of successors

The successors of a state come in this order:

1. **The steps of runs in progress.**
   - For each index set, in declaration order, and for each index: the runs of that set,
     in declaration order.
   - Then the unique runs, in declaration order.
   - A run blocked by an assumed hypothesis takes no step.
2. **The actions,** in declaration order. An action with `for` goes through the indices; a
   group interleaves its actions per index.
3. **The faults,** in declaration order, while their budget lasts.

For presence, this order gives the order of `successors`:

1. for each connection, its handler (open or close, only one can run at a time, since they
   are bound to phases), then its heartbeat;
2. the reconciler in progress;
3. heartbeat sends;
4. the reconciler starting;
5. expiries;
6. the user's save;
7. for each connection, open, then close;
8. the user's load;
9. lapse, then crash (per connection, then the reconciler).

## 7. Holes, designs and hypotheses

**Designs.**

- **Order.** Designs are the product of the holes in declaration order: the first hole is
  the outer loop, and options and flags follow their declared order. Designs that break a
  constraint are dropped, and a stable sort by the number of changes puts the design as
  built first. Hence the order of `cache, write, hb, rec, tomb, excl`: it gives the native
  matrix's row order and design codes.
- **The code.** The values of the choice holes joined with `+`, then `+name` for each flag
  that is on (`separate+guarded+rec`). The native code writes `atomic+versioned` even for
  `separate+versioned`, but that design breaks the constraint, so the two never differ.
- **Changes.** The number of holes whose value differs from the design as built.
- **`within`.** Option `a` is within option `b` when `a` is the value as built, when `a == b`,
  or when the pair `(a, b)` is in the transitive closure of the hole's `within` pairs. A flag
  that is off is within everything. One design is within another when this holds hole by
  hole.
  - `keel sketch check` rejects a cycle among the pairs.
  - It computes the closure.

**A hypothesis** is `{key, statement, blocks, steps?, while, implies?}`.

- **Meaning when assumed.** The run named in `blocks` takes no step while `while` holds. With
  `steps`, only those steps are blocked. `self` is the index of the blocked run.
- **Withdrawn.** The restriction is lifted.
- **`implies`.** `implies` lists the hypotheses this one makes true.
  - The values explored, the deduplication, the weakest-first order and the error on a
    contradictory combination follow `Values::effective` and `runs`.
  - The error message: "A is assumed but B withdrawn: the first implies the second".
- **Without a source.** A hypothesis with no source is explored both ways. A verdict that
  depends on it is CONDITIONAL.
  - `--assume` and `--withdraw` choose, over the sources.
  - A hypothesis that an assumed one implies, or that implies a withdrawn one, has one value
    even without a source. Its line says why: `a: assumed (b implies it)`.
  - At most 6 hypotheses are explored both ways: each one can double the ways to run. With
    more, the run is refused until some are settled.
  - `keel sketch replay` does not explore: a hypothesis not assumed is withdrawn. It asks
    whether the sketch allows what was observed, and lifting a restriction allows the most.

## 8. Properties and scenarios

- **`always: P`** is an invariant, as `manual` is. A counterexample stops at the first state
  that breaks it.
- **`converge: P`.** Every state of every bottom component of the graph of steady steps
  satisfies `P`. This is the rule of `check` for `Prop::Converge`.
  - `ends_by` names the values that sort wrong ends into kinds, for `--every-end`.
  - For presence, these are `row` and `expected`: the same JSON keys as `WrongEnd`.
- **A scenario** is a column of the matrix. It names the faults allowed, the optional actors
  present, and the property checked.
- **A command without `--design`** runs the matrix: every design against every scenario,
  with the parameters, hypotheses and budget of the command line. `--faults` and the optional
  actors' flags are refused, since the scenarios give them.
- **The minimal designs** are computed for each `converge` scenario, as `matrix` does for
  each fault set. In the JSON, `minimal` has one entry per `converge` scenario, in file
  order. The text names an entry by its faults, and adds the scenario's name when two
  entries have the same ones.
- **A command with `--design`** builds its own scenario: the faults of `--faults`, the
  optional actors whose `flag` is given (`--manual`), the parameters given (`--connections`).
  Every property is checked whose `needs` are present, as the native command checks
  `converge`, and `manual` with `--manual`. `--assume`, `--withdraw` and `--sources` work as
  today; `--heartbeat-before-close` is the native shorthand of
  `--assume heartbeat_before_close`, and the file version does not keep it.
- **Wrong ends** (`--every-end`) are named from `ends_by`: `wrong end: row online, expected
  offline`, as today.
- **Reports and JSON.** The headers and the counterexample text take the case's words from
  `report` and from the optional actors' `phrase`. A check's JSON has the same keys as the
  native `Check`: `design`, `prop` (the property's name), `faults`, one key per optional
  actor's `flag` (`manual`), one key per hypothesis (`heartbeat_before_close`,
  `heartbeat_write_before_close`), one key per parameter (`connections`), `verdict`,
  `states`, `counterexample`. With a hypothesis explored both ways, the JSON is
  `{unsettled, verdicts, checks}` with `--design` and `{unsettled, verdicts, runs}` for the
  matrix, as native: `verdicts` gives each verdict over every way, with the verdict of each.

## 9. What `keel sketch check` rejects

Each error gives the path of the field (`runs[1].steps[3].do[2]`). For an expression, it
also gives the column within the string.

The errors listed in section 4 of the spec:

- an unknown variable, type, index, hole, option, hypothesis, run, step key, fault, actor or
  scenario;
- a step or an action without a key, or a key used twice (a key belongs to one step, one
  action or one fault);
- a constraint no design satisfies;
- a step whose `if` no valid design satisfies, a static check that needs no exploration;
- a hypothesis that names a run or a step that does not exist;
- a property or a derived value that does not evaluate on the state (types, names).

Added by writing the two files:

- an `if` or an `end_if` that reads shared state;
- a run whose program is empty in some valid design;
- a phase-bound run whose `end` does not leave the phase;
- the design as built breaking a constraint;
- a cycle among `within` pairs, or among `implies`;
- a variable and an enum value with the same name;
- displaying an ordinal or a `none`;
- `spawn` on a run that has `per`;
- `lowest` on an action without `for`;
- `start` or `stop` on a phase-bound run;
- a template with an unbalanced hole.

Added by the interpreter (M1):

- a hypothesis key equal to another name of the file;
- a variable named like a hole;
- an index whose parameter can exceed 8 (a set of indices is kept in one byte), an enum or a
  phase with more than 255 values, more than 200 ordinals;
- an action with no `key` (a fault's actions take the fault's key), a run with no `steady`,
  a `spawn` with no `guard`;
- a `spawn` among a fault's actions: a fault's action takes one step, counted in its budget.

Added with the matrix (M2):

- a file without `max_states`, or with 0;
- a run that ends as it starts in some valid design, by an `end_if` or by conditions its
  initial locals do not meet. The check looks at the default parameters; at other sizes, the
  run stops with the same error when it happens;
- a scenario whose property `needs` an optional actor the scenario does not list: the
  property could hold for want of anything to check.

Added with the sources and the predictions (M4):

- a parameter or an actor's `flag` named like an option of `keel sketch` (`design`, `faults`,
  `assume`, `withdraw`, `json`, `sources`, `export`, `predictions`): the option would hide it.

At run time, the interpreter also stops with an error when two steps whose labels render
the same text have different `steady` values, and when a `none` is read where a value is
needed. The message names the step, action, hypothesis or property, and the field path with
its column (`step r.set: runs[0].steps[0].do[0]: column 4: …`).

A run is refused, as an input error, when its symmetric indices have more than 40,320
permutations together at the sizes given: each state is compared with all of them.

## 10. Where the file differs from the native sketch on purpose

- **The order of keys.** A key's `text` is written on its step. The order of kinds (used for
  "Kinds of step with no source") is the order of the file: the runs, then the actions,
  then the faults. In `STEPS`, the client and user kinds come in another order
  (`client.open` before `client.heartbeat`). The differential test compares these lists as
  sets.
- **A run's locals.** The open and close handlers have their own locals, where the native
  sketch shares `Conn::run`. A run that is not in progress always has its initial values,
  so the number of states is the same.
- **`v: ordinal?`** replaces the pair `(v, versioned)`, and `UserStep` replaces
  `manual: u8`. Both are bijections, so the counts are the same.
- **Symmetry.** The representative of a class may differ from the native one, but the number
  of states may not (section 4 of the spec).
- **Opening in order.** The native guard lets connection `i` open once `i − 1` has opened.
  The file says `lowest: true` on `phase[c] == unopened`.
  - **On concrete states,** opened connections always form a prefix, so the two choose the
    same connection, and replayed traces have the same steps.
  - **On a representative,** the unopened connections need not form a suffix. The native
    guard may then let two of them open, where `lowest` lets one. Every unopened connection
    has the same state (no entry, no bit in any set), so both lead to the same class: the
    states are the same, and only the number of transitions can differ. The interpreter
    checks that sameness at each use (section 5).

## 11. What cache-aside added to the language

Cache-aside was written after presence, against the grammar above. It needed:

- two symmetric index sets (readers, writers). The symmetry becomes the product of the
  permutations of each set: new semantics for the interpreter;
- a run as the actor of a fault (`write(w)`): new, but only a name in traces;
- an optional ordinal in the shared state (`cache: ordinal?`, an entry that is absent): the
  type already existed for presence's locals;
- `in`, and `+` with a singleton (`leases + {self}`): set operations, as for presence;
- `at(run, key)`, and a hypothesis limited to some `steps` of the blocked run. These serve
  only the hypothesis `fills_before_invalidation`, which A3 does not ask for. It writes down
  the usual argument for the race being rare ("the read-to-fill window is short") so that
  Keel can explore it both ways. It is up to the maintainer to keep it or not: without it,
  `at`, `steps` and that hypothesis leave the file and the grammar.

**Writing time.** The time spent writing this draft was not recorded. A3's measurement at M5
started from this draft, and says so.

**Not modelled, as the file's `note` says:**

- time, so there is no TTL, no lease expiry, and no delay between the two deletes of
  `double`;
- eviction, and a delete that fails (only a crash between two steps).

**The verdicts** are in [`validation/sketch/cache-aside/`](../validation/sketch/cache-aside/RESULTS.md),
with the predictions frozen before the first run. The file itself states none.

## 12. Mapping: `advance` and `successors` → the presence file

The left column cites `src/sketch_presence.rs` at `5778f39`. The right column gives lines of
`sketches/presence.sketch.json`.

### `advance` (lines 882-1012) and the functions it calls

| Native construct | Lines | File lines | How |
|---|---|---|---|
| `t = s.clone()`, `r = run_of(s, w)`, `who = w.name()` | 883-885, 520-527, 736-742 | 50, 89, 138, 188 (`title`); `{run}` in every label | a run's title is a template on `self` |
| `OWN`: the change `w.own()` makes to its entry | 887-889, 530-536 | 57-60, 97-100, 146-151 | one `*.entry` step per run that has one; the reconciler has none |
| `own_change`, close: remove the entry, and with `tomb` mark the connection, two labels | 841-849 | 99-100 | `if tomb: closed[self] = true`, and a conditional label |
| `own_change`, heartbeat with `tomb` and a marked connection: leave it | 850-852 | 149 | a case of `heartbeat.entry` |
| `own_change`, otherwise write `fresh` | 853-856 | 59, 150 | |
| The step after `OWN`: open with `guarded` → `WRITE`; open → `LOAD`; heartbeat without `hb` → end; otherwise `READ` | 890-895 | 66, 70, 78 (open); 152 (`end_if: !hb`); 102, 154 | the `if` of each following step; an `end_if` |
| `READ`: `read()`, fresh and expired as sets | 899, 808-818 | 103, 155, 198 | comprehensions `{c in conn \| …}` |
| `READ`: `left_out` (`excl`, the close handler's own entry) | 900-901, 775-780 | 103 | `fresh_seen = all - (excl ? {self} : {})` |
| `READ`: the locals `fresh`, `expired` | 902-904 | 103, 155, 198 | assignments to `fresh_seen`, `expired_seen` |
| `READ` → `PURGE` if something expired, else `after_read` | 905-909 | 106, 158, 201 | the `if` of `*.purge` |
| `READ` label, with `left_out_name` | 910-917, 783-789 | 104, 156, 199 | `{excl && self in all ? ' (its own {{self}} left out)' : ''}` |
| `PURGE`: `purge(r.expired)`, whatever the entries hold now | 921, 821-827 | 107, 159, 202 | `entries[gone] = absent`, where `gone` is the set read |
| `PURGE`: `expired = 0` | 922 | 107, 159, 202 | `expired_seen = {}` |
| `PURGE` label, and the step after it (`after_read`) | 923-929 | 108, 160, 203 | `let gone`; the `if` of the following steps |
| `SCRIPT`: the run's own change first | 932-935 | 63, 111, 163 | the first statements of `do` |
| `SCRIPT`: read after the change, `left_out`, purge | 936-938 | 63, 111, 163, 206 | comprehensions, then `entries[gone] = absent` |
| `SCRIPT`: `counter += 1` with `versioned` | 939-943 | 63, 111, 163, 206 | `counter = new` (counter is always the largest ordinal) |
| `SCRIPT`: `m.fresh`, `m.v`, `m.versioned` | 944-949 | 63, 111, 163, 206 | `fresh_seen = …`, `v = counter` |
| `SCRIPT` label, with ", takes a new version" | 950-967 | 64, 112, 164, 207 | conditional fragments |
| `SCRIPT` → `WRITE` with `versioned`, else `after_read` | 955-959 | 113 (`write != versioned`); 78, 127, 178, 221 | `end_if` and `if` |
| `LOAD` | 969-973 | 65-68, 114-117, 165-168, 208-211 | `loaded_status = status` |
| `SAVE`: `target(w, fresh)`, `recomputed` | 975, 791-806 | 71, 120, 171, 214 | `let want = online`, or `fresh_seen != {} ? online : offline` |
| `SAVE`: three branches (busy loaded; unchanged; saves) | 976-984 | 73-75, 122-124, 173-175, 216-218 | `cases` |
| `WRITE`: three branches (version not older; busy; applied, `ver = v`) | 986-1002 | 81-83, 130-132, 181-183, 224-226 | `cases`; `if v != none: ver = v` |
| `next == 0` → `finish`, else `pc = next` | 1006-1010 | 113, 152 (`end_if`); 86, 135 (`end`); the `if` of each step | the next step is the first whose `if` holds; an `end_if` or the end of the list ends the run |
| `finish`, open: `Idle` if the client is connected, else `Close` and its first step | 862-871 | 86 | `end: phase[self] = live[self] ? idle : close` |
| `finish`, close: `Done` | 872-875 | 135 | `end: phase[self] = done` |
| `finish`, heartbeat and reconciler: reset the run | 876-877 | 138, 188 | end of program: locals reset |
| `first_pc`: open with `versioned` → `SCRIPT`, else `OWN` | 754-755 | 58, 62 | the `if` of the first steps |
| `first_pc`: heartbeat without `hb` → `OWN`; `atomic` → `SCRIPT`; reconciler → `READ`; otherwise `OWN` | 756-759 | 147, 162; 110, 205; 197; 98 | likewise |
| `after_read`: `versioned` → `WRITE`; close that saw a fresh entry → end; `guarded` → `WRITE`; `loaded` → `LOAD` | 765-772 | 113; 114, 118, 126 (and likewise for each run) | `end_if`, then the `if` of `load`, `save`, `write` |
| `set(mask)`, the display of a set | 829-835 | 64, 104, 108, 112 (labels that show a set) | a `set conn` displays as `{c1, c2}` |

### `successors` (lines 1094-1290) and `Presence::successors`

| Native construct | Lines | File lines | How |
|---|---|---|---|
| `push`: `renumbered(next)` on every successor | 1100, 1015-1039 | 25-26, and the `v` locals (54, 94, 143, 193) | the `ordinal` type; renumbering by the interpreter |
| `push`: `steady`, `kind`, `actor` | 1096-1105 | the `steady`, `key` and `actor` fields | |
| `run(w, at)`: the step's kind and actor `Run(w)` | 1106, 686-734 | the `key` of each step | the actor of a run step is the run |
| `let n = cfg.connections`, `for i in 0..n` | 1107, 1109, 1136, 1156, 1181, 1227, 1248 | 6, 10 | the size of `conn` is the parameter `connections` |
| Runs in progress, for each connection: the handler, then the heartbeat | 1109-1129 | 49-187 (order of `runs`) | section 6, point 1 |
| `waits`: the hypotheses that hold back the close handler | 1111-1116 | 297-303 | `blocks: close`, `while: at_first(heartbeat(self))` or `running(heartbeat(self))` |
| `match c.handler`: `Open` → open, `Close` → close | 1117-1121 | 50, 89 (`phase`) | runs bound to phases |
| Heartbeat in progress | 1125-1128 | 138 | |
| Reconciler in progress | 1130-1133 | 188 | a unique run, after the runs per index |
| A connected client sends a heartbeat | 1136-1148 | 232-236 | `start heartbeat(c)`, steady |
| The reconciler starts and takes its first step in the same transition | 1149-1154 | 237 | `spawn`, `guard: rec` |
| The entry of a disconnected client expires | 1156-1167 | 238-242 | |
| `if cfg.manual`: the user acts only when asked | 1168, 1211 | 45, 318 | the optional actor `user`, enabled by the scenario or by `--manual` |
| The user's save: nothing if busy was loaded; `manual_loaded` reset | 1168-1179 | 243-250 | `let had`, `user_loaded = offline`, `cases` |
| Open, in order (connection `i` after `i − 1`) | 1183-1195 | 251-256 | `lowest: true`; section 10 for symmetry |
| Close: `live = false`; from `Idle`, starts the close handler | 1196-1209 | 257-261 | `if phase[c] == idle: phase[c] = close` |
| The user's load | 1211-1224 | 263-267 | not steady |
| `lapse` fault, budget `lapses` | 1226-1246 | 270-277 | |
| `crash` fault per connection: four labels by phase, `live = false`, both runs stopped, `Dead` unless `Done` | 1247-1276 | 278-289 | `let was`, `stop heartbeat(c)`, a phase change that stops the handler, `cases` |
| `crash` fault on the reconciler, same budget | 1277-1287 | 290-293 | the fault's second action |
| `Presence::successors`: `symmetric` | 1354-1364, 1042-1084 | 10 (`symmetric: true`) | exact symmetry reduction by the interpreter |
| `Presence::successors`: `fair: x.steady` | 1359-1360 | the `steady` fields | |

### The rest, for completeness

| Native construct | Lines | File lines |
|---|---|---|
| `State`, `Conn`, `Run`, `Handler`, `Entry`, `Status` | 415-496 | 12-29, 51-55, 90-95, 139-144, 189-194 |
| `lapses`, `crashes` | 494-495 | 271, 279 (`budget`) |
| `Design::all`, `changes`, `within`, `code`, `parse` | 113-221 | 30-41, section 7 |
| `fault_sets`, `matrix` | 252-259, 1683-1735 | 313-319 |
| `STEPS` (33 kinds) | 563-666 | the `text` of each step, action and fault |
| `HYPOTHESES`, `Values::effective`, `runs` | 327-412, 674-683 | 296-304 |
| `expected` | 1292-1300 | 306 |
| `describe` | 1302-1336 | 320 |
| `check`, `Prop::Manual`, `Prop::Converge` | 1575-1621 | 309-311 |
| `wrong_ends` (`row`, `expected`) | 1635-1668 | 310 (`ends_by`) |
| `Check`, `Matrix` (their JSON keys) | 1520-1533, 1670-1681 | 6, 45, 297, 300, 309, 311 |
| `render_check` (", the user sets busy", "the row stays wrong") | 1753-1792 | 45 (`phrase`), 325 (`stays_wrong`) |
| `render_matrix`, `render_overall_matrix` ("Presence sketch, … connections", the columns) | 1878-1906, 1960-2005 | 322-324 (`title`, `size`, `columns`) |

Every construct of `advance` and `successors` has a line in the file.

- **The one native line with no counterpart:** `unreachable!` (line 1004). A program is a
  list, so no step number can be unknown.
- **The 33 keys of `STEPS`.** Each appears exactly once in the file.

## 13. Open points for M1

- **Equivalence.** The differential test compares verdicts, state counts and counterexample
  lengths. It also compares the sequence of step keys in each trace, and the sets of
  kinds without a source.
- **Labels and fairness.** Presence copies the native labels. Another sketch could have two
  labels with the same text but different steadiness, which `check` cannot see statically.
  The interpreter will report it as an error, not as a `debug_assert`.
- **The compact state.** In place since M1; M3 measured it and changed nothing (section 14). A
  state is one row of bytes, whose layout is computed from the declarations:
  - one byte per enum value, phase or bool;
  - a bitmask per `set I`;
  - a rank per ordinal;
  - per run: a position and its locals.

## 14. What a file costs against the native sketch

The limits set for M3, at 3 connections: at most three times the time of the native sketch,
at most twice its memory, and every check of these two designs within 15 million states.
Measured on 23/12/2026 for `converge`, both hypotheses withdrawn. The file's own budget is 4
million states, so the largest checks need `--max-states`:

| Design | Faults | States | Native time | File time | Ratio | Memory, native and file |
|---|---|---|---|---|---|---|
| `separate+guarded+rec` | none | 1,583,689 | 33 s | 59 s | 1.8 | 416 and 568 MB |
| | lapse | 3,827,391 | 64 s | 93 s | 1.5 | 1,403 and 1,309 MB |
| | crash | 3,563,894 | 39 s | 58 s | 1.5 | 894 and 1,281 MB |
| | both | 8,550,968 | 211 s | 385 s | 1.8 | 3,399 and 3,381 MB |
| | none, the user sets busy (both properties) | 5,578,443 | 98 s | 160 s | 1.6 | 1,682 and 2,135 MB |
| `separate+loaded` | none | 58,028 | 0.3 s | 0.5 s | 1.5 | 26 and 25 MB |
| | lapse | 137,357 | 0.7 s | 1.1 s | 1.6 | 52 and 58 MB |
| | crash | 74,781 | 0.6 s | 0.9 s | 1.3 | 28 and 32 MB |
| | both | 175,422 | 1.1 s | 1.8 s | 1.6 | 54 and 69 MB |

- **The limits hold with the state of M1**, so M3 adds no code to the interpreter.
- Time is processor time, memory the peak of the process. Both programs ran at the same
  moment, once per check, on a Windows machine that was doing other work: trust the
  ratios more than the seconds. The `crash` row of `separate+guarded+rec` was measured again
  alone: while a build ran, its ratio was 2.1.
- Nothing says that another sketch costs the same. This compares one case with one native
  sketch, which was not written for speed.

## 15. Sources, export and predictions

The outputs are those of the native presence sketch
([presence-sketch.md](presence-sketch.md)). `tests/sketch_ways.rs` runs both commands and
compares them.

**Sources** (`--sources <file>`). The format is the native one: `step.<key>` cites the code of
a kind of step, `assumes.<key>` what supports a hypothesis, `contradicted_by.<key>` what
contradicts it. A key the sketch does not have is an input error. `keel sources check` reads
the cited code again; it needs no sketch.

A sketch file describes a case in general terms, and can be public. The sources file cites one
code base: keep it with that code base.

**Export** (`--export`, with `--design`). Each counterexample as JSON, step by step, with the
code each step models. One difference with native: a step has no `fields`, because `describe`
gives a state as one text, not part by part.

**Predictions** (`--predictions <file>`), frozen before any calculation:

```json
{ "sketch": "presence",
  "params": { "connections": 2 },
  "hypotheses": { "heartbeat_before_close": false },
  "predictions": [
    { "design": "separate+loaded", "faults": "lapse+crash", "property": "converge",
      "verdict": "fails", "confidence": 90, "why": "nothing recomputes the row" } ] }
```

```
keel predictions freeze p.json --sketch presence.sketch.json
keel sketch presence.sketch.json --predictions p.json
```

- **What a prediction runs with.** The faults it names, and the optional actors its property
  `needs`. `params` gives the sizes; one not given takes its value from the command line, or
  its default. `connections` at the top level is the size of that name, as in native
  predictions. A hypothesis not listed follows the command line, then the sources, and is
  otherwise explored both ways: `conditional` is a verdict one can predict.
- **`--sketch` when freezing** checks every name and size against the sketch, since frozen
  predictions cannot be corrected, and records the SHA-256 of the sketch file. It is
  required, except for `presence`, which is also a native sketch.
- **A sketch file changed since** is refused: the predictions were made on another model. The
  SHA-256 is that of the bytes, so a change of line endings counts. `.gitattributes` keeps
  those of `docs/sketches/`.
- **Predictions frozen without a sketch file**, as those made before M4, are still compared.
  The output says that nothing shows whether the file changed.
- **The command line may not contradict the predictions**, neither on a size nor on a
  hypothesis.

Not available on a file: the run report (`--report`) and `--every-value`.

## 16. Libraries: `format: 2`

A sketch has fixed programs, with holes. A library declares **parts**: the steps of a request, the
workers, the consumer. A design is a list of references to them, with their parameters, and the
engine deduces what can fail. [`library/keel.json`](../library/keel.json) holds the first ones: the
transactional outbox (slice 1), the log, the change history and the journal (slice 2). Only tests read a library today
([design](superpowers/specs/2026-12-23-declarative-primitives-design.md)). A `format: 1` file has none of
this, and reads as before.

### The file

| Field | Content |
|---|---|
| `library`, `note` | its name; `note` is free text, allowed on every object |
| `index` | the operations: `[{ "name": "op", "show": "op{n}" }]`. `show` also gives the prefix of every label |
| `enums`, `derived` | as in a sketch. A derived value may have an index, `"for": "e in op"`, and is read `earlier[e]` |
| `constants` | the problem's: `number`, `op -> number` or `op -> key`. Numbers are added and compared, never stored; a key is only compared, with `==` |
| `settings`, `hypotheses` | names of booleans the problem gives |
| `stores` | `{ name, refuses, outcome_known }`. `refuses` is when a call can be refused, never by default. `outcome_known` is when the program is sure to learn that a call succeeded, never by default |
| `state` | `{ name, type, in }`: `in` is a store, `authority` (any operation may write it), or `facts` (kept for the properties: no guard may read it). An ordinal takes `per`, a key constant: it is numbered within the operations of one key |
| `defs` | named statements: `{ "def": "publish(e in op)", "do": [...] }`, called by `publish(self)` |
| `primitives`, `workers` | lists of elements |
| `consumer` | an element, or a list of them: a design names one |
| `client` | what restarts a request |
| `environment` | elements always there, such as a record that expires |

### An element

`name`; `params`, booleans, false when the design does not give them; `let`, values read before the
step; `guard`, which may use them; then one outcome, or `outcomes` (every one that holds is offered),
or `cases` (the first that holds, each with one outcome or `outcomes`). Its operation is `self`.

| Field of an outcome | Meaning |
|---|---|
| `when` | when it holds |
| `for` | `f in op`: once for each operation |
| `operations` | what it does, in order, each on one store |
| `asks` | the store that a step which writes nothing calls. Required when it reads one. `authority` names the store of the design's authority |
| `do` | sets the request: `request[self] = rejected` ends the program |
| `label`, `fair` | as in a sketch; a step is fair unless told otherwise |
| `loses` | the documented loss it is: the outcome disappears when the problem leaves that loss out |
| `text` | the words of its failures: `refused`, `unknown`, `cut: { lost_ack, crash }`. Without them the engine writes a plain sentence. They may be on the element instead |

| Field of an operation | Meaning |
|---|---|
| `in`, `do` | its store, and what it writes there. `in: authority` is the store of the design's authority; it may write only variables kept in `authority` or in `facts` |
| `writes` | parts that can fail alone: `{ if, name, do, always }`. `if` reads parameters and settings only; one that is `always` never fails alone. A `let` of one is not read by the next |
| `refuses`, `outcome_known` | in place of the store's: `refuses` on the first operation, `outcome_known` on the last one of a step of the request |
| `on_error` | what the program does when the operation is refused, or stops there. Only the first operation's is read |
| `on_write_error` | the same, for one of its `writes` |

A reaction is `{ when, do, then, loses, text, unknown }`. `then` is `stop` (by default), `leave` (go on
with the next step) or `ignore` (go on inside the step). Every reaction that holds is offered; `stop` is,
when none does. `unknown` is the text when the outcome is not known either.

`request`, and its values `running`, `completed`, `rejected`, `failed` and `crashed`, belong to the
engine.

### What the language gains

- `count`: `zero`, `one`, `many`, with an order; `more(x)` is one more, and `many` stays `many`.
- `sum f in op if P: n`, a number; `n < m` and the others.
- `rank[e] = new`: after every ordinal of its key.
- In a label, `{done}` lists the names of the writes that are made, and `nothing_done` says there is
  none. In a failure's text, `{label}` is the label of the outcome; for `on_write_error`, `{lost}` lists
  the writes that failed.
- `\{` and `\}` are braces as text (one backslash, doubled in JSON).

### What the engine deduces

F1 to F5 are explained in the design, section 3. The order of the steps out of a state:

1. for each operation, the step of its request, or its client;
2. the crash: inside a step, for each request (F5), then the crash of the process (F4);
3. each worker, for each operation;
4. for each operation, the consumer, then the environment.

And for an element, for each outcome that holds: the outcome; the same with its outcome unknown (F3);
each set of its `writes` that is not whole, smallest first in binary order, each with its own F3; its
refusal (F1), once per reaction, in the order of the file; its cut (F2). Two steps of one element with
the same label and the same next state are one.

### What reading a library rejects

Besides what [section 9](#9-what-keel-sketch-check-rejects) says of names and types: a guard, a `when` or
a `let` of an element that reads a fact, and a write that a fact decides, unless it writes a fact; an
operation that writes a variable of another store (`facts` and `authority` excepted); a store whose
`refuses` or `outcome_known` reads the state; a step of the request that reads a store (in its `let`, its
`guard`, or the `when` of a case up to its own) and has neither an operation nor `asks`; a name declared
twice, or one the engine keeps. Linking a design refuses an element or a parameter that the library does
not have, and a setting, a hypothesis or a constant that is missing.

**The store of the authority.** `AUTHORIZE` reads the database, the broker or the journal, by the
design's authority, and is refused by that store's failure. A step that `asks: authority`, and an
operation `in: authority`, take the store the design names when it is linked: its `refuses` and its
`outcome_known`. A design that names no authority links only if nothing of it that can act uses it: no step, worker
or consumer of its own, and no element of the environment whose guard can hold (the append window
waits for an entry that no step of an outbox writes). One that names
a store the library does not have is refused, with the stores it has.
