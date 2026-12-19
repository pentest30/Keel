# Declarative sketches, M1: interpreter and validation — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Keel reads a sketch file, `keel sketch check FILE` validates it with precise errors, and the presence file gives the native presence sketch's verdicts, state counts and counterexamples at 1 connection.

**Architecture:** Three new modules, each with one job.
- `sketch_lang` parses the strings: expressions, statements and templates.
- `sketch_file` reads the JSON, resolves names and types, and compiles the file into a `Sketch`: the state layout, resolved programs and the designs.
- `sketch_interp` implements the kernel's `System` on a compiled `Sketch`, and checks properties as `sketch_presence::check` does.

The native presence sketch stays untouched: it is the oracle.

**Tech Stack:** Rust 2024; `serde`, `serde_json` (no `preserve_order`), the kernel (`explore.rs`, `liveness.rs`).

**Spec:**
- `docs/sketch-format.md` is the format, validated on 19/12/2026. It is binding for every task.
- The declarative sketches spec (the *cahier des charges*, kept outside the repository) defines the milestones. M1 is "the interpreter, `keel sketch check`, presence as a file at 1 connection; verdicts identical to the native sketch at 1 connection; A4".

## Precondition

Before Task 1: #28 (the exploration kernel, `dd62303` included) is merged into `main`, and `main` is merged into `feature/declarative-sketches`. Nothing here starts earlier.

## Global Constraints

- **Dependencies.** No new one: `serde`, `serde_json` and `tiny_http` only. No `preserve_order` feature: ordered collections are JSON arrays (`docs/sketch-format.md` §1).
- **A closed language.** It holds exactly the grammar of `docs/sketch-format.md` §3. There is no arithmetic and no order on indices. `first`/`prev` do not exist, and opening in order is `lowest: true`.
- **Native code.** `src/sketch_presence.rs` and its tests are not modified.
- **Cache-aside is never explored in M1.** It is only run through `keel sketch check`. Its predictions are frozen at M5, before any calculation.
- **No private material in the repository.** Nothing from the private presence study folder, and no sources file.
- **State.** The interpreted state is a `Box<[u8]>`, one byte per slot. The layout is computed once, at compile time (§2 of this plan).
- **Command-line values** are validated as `--connections` is: a parameter outside `min..=max` is an input error, never a panic.
- **Errors.** An error at run time inside the interpreter (`none` compared, an ordinal displayed) is an `Err` with the step key and the field path, never a panic.
- **What is out of M1** (later milestones):
  - symmetry reduction, the matrix and the minimal designs (M2);
  - performance (M3);
  - sources, both-ways exploration, CONDITIONAL, predictions and the export (M4).
- **Hypotheses in M1.** A hypothesis the command line does not settle is withdrawn, which is the worst case.
- **Before each commit:** `cargo fmt --all --check` and `cargo clippy --release --all-targets -- -D warnings`.
- **Commit messages** end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Leaving room for the catalogue's primitives (spec §12)

Section 12 of the spec comes after M5. In it, the catalogue's primitives are written in this language, faults are deduced from state classes instead of being declared, and a mechanism's guarantee is a hypothesis named by key. M1 builds nothing for that, but it must not close any of it off:

- **State classes.**
  - Each slot of the layout records the declaration it belongs to: a state variable, a phase, a run's position or local, or a fault budget.
  - A class (durable, volatile, in transit) can then be attached to a declaration later, without changing the encoding.
  - M1 adds no `class` field. An unknown field is an error, and adding one later is additive.
- **Atomic steps.** A step is compiled by one function from the step's JSON and a scope of bindings (`self`, `for` variables). A step's meaning never depends on where it is declared. A parameterized primitive can then expand into steps later.
- **Faults.** The interpreter reaches faults through one enum, with a single `Declared` variant in M1. Step execution holds no fault semantics. A fault deduced from state classes is then a second variant, not a rewrite.
- **Hypotheses by key.**
  - Hypotheses compile to an enum of rules. M1 has a single variant, `Blocks { run, steps, while }`.
  - Their keys are unique, and may not equal any name of the file (variable, enum value, hole, run). A later rule that reads a hypothesis as a boolean in a guard will then be unambiguous.
  - `config` handles values and `implies` per key, whatever the rule.

## Review Focus

1. **A run-time error in an expression.** For example `ver >= v` where `v` is `none`. Expected: `keel sketch` exits 1 with the step key and the field path, with no panic. Test in Task 4.
2. **A parameter or a code out of range on the command line.** For example `--connections 4` against `max: 3`, an unknown design code or an unknown fault. Expected: an input error that lists what is valid. Test in Task 5.
3. **A slot that does not fit a byte.** An index set larger than 8 (a set is a bitmask), more than 255 ordinal values, or an enum with more than 255 values. Expected: a `check` error at the `index` or `enums` path. Test in Task 3.
4. **Two steps whose labels render the same text with different `steady`.** Expected: an interpreter error naming both keys, never the kernel's `debug_assert`. Test in Task 4.
5. **A template with an unbalanced hole, or a step whose `if` reads shared state.** Expected: a `check` error with the field path and the column in the string. Test in Task 3.

---

## Shared types (decided here, used by every task)

`src/sketch_lang.rs`:
- `pub struct Span { pub start: usize, pub end: usize }`. Byte offsets in the string; errors print `start + 1` as the column.
- `pub struct Expr { pub kind: ExprKind, pub span: Span }`, and `pub enum ExprKind`:
  - `Bool(bool)`, `None`, `New`, `SelfIdx`, `Name(String)`, `Index(Box<Expr>, Box<Expr>)`;
  - `Not(Box<Expr>)`, `Bin(BinOp, Box<Expr>, Box<Expr>)`, `Cond(Box<Expr>, Box<Expr>, Box<Expr>)`;
  - `SetLit(Vec<Expr>)`, `Comp { var: String, index: String, body: Box<Expr> }`, `Quant { all: bool, var: String, index: String, body: Box<Expr> }`;
  - `Running(RunRef)`, `AtFirst(RunRef)`, `At(RunRef, String)`, `Str(Template)`.
- `pub enum BinOp { Or, And, Implies, Eq, Ne, Lt, Le, Gt, Ge, In, Union, Diff }`.
- `pub struct RunRef { pub run: String, pub arg: Option<Box<Expr>>, pub span: Span }`.
- `pub enum Stmt { Let(String, Expr), Assign { target: String, index: Option<Expr>, value: Expr }, If(Expr, Box<Stmt>), Start(RunRef), Stop(RunRef) }`.
- `pub struct Template(pub Vec<Piece>)`, and `pub enum Piece { Text(String), Hole(Expr), For { var: String, index: String, cond: Option<Expr>, item: Template, sep: Template, empty: Option<Template> } }`.
- `pub struct ParseError { pub column: usize, pub reason: String }`.
- The parsing functions:
  - `pub fn parse_expr(s: &str) -> Result<Expr, ParseError>`
  - `pub fn parse_stmt(s: &str) -> Result<Stmt, ParseError>`
  - `pub fn parse_template(s: &str) -> Result<Template, ParseError>`
  - `pub fn parse_binding(s: &str) -> Result<(String, String), ParseError>`, for `"c in conn"`.

`src/sketch_file.rs`:
- `pub struct CheckError { pub path: String, pub reason: String }`. `Display` prints `path: reason`.
- `pub fn load(path: &str) -> Result<Sketch, Vec<CheckError>>` reads, parses, resolves and compiles. `pub fn compile(json: &str) -> Result<Sketch, Vec<CheckError>>` does the same from text.
- `pub struct Sketch`. It is opaque apart from these methods:
  - `name()`, `params() -> &[Param]` (`name`, `min`, `max`, `default`);
  - `designs() -> Vec<Design>`, `code(&Design) -> String`, `parse_code(&str) -> Option<Design>`;
  - `within(&Design, &Design) -> bool`, `changes(&Design) -> usize`;
  - `faults() -> Vec<&str>`, `actor_flags() -> Vec<&str>`, `hypotheses() -> Vec<&str>`, `properties() -> Vec<&str>`;
  - `kinds() -> Vec<(String, String)>`, key and text in file order;
  - `report()`.
- `pub struct Design(pub Vec<u8>)`: one option index per hole, in hole order. A flag is 0 when off and 1 when on.

`src/sketch_interp.rs`:
- `pub struct RunConfig { pub params: Vec<usize>, pub faults: Vec<usize>, pub actors: Vec<usize>, pub hypotheses: Vec<bool>, pub max_states: usize }`.
  - `faults` and `actors` are indices into the sketch's declarations.
  - `hypotheses` holds the effective values, after `implies`.
- `pub fn config(sk: &Sketch, params: &[(String, usize)], faults: &[String], flags: &[String], assume: &[String], withdraw: &[String], max_states: Option<usize>) -> Result<RunConfig, String>`. It validates ranges and names, applies `implies`, and refuses a contradiction with the message of `docs/sketch-format.md` §7.
- `pub struct Instance<'a> { .. }` and `pub fn instance(sk: &'a Sketch, d: &'a Design, cfg: &'a RunConfig) -> Instance<'a>`. It implements `explore::System<State = Box<[u8]>, Label = String>`.
- `pub fn describe(sk, d, cfg, state) -> Result<String, String>`.
- `pub fn check(sk: &Sketch, d: &Design, cfg: &RunConfig, prop: &str) -> Result<FileCheck, String>`.
- `pub enum Verdict { Holds, Fails, Inconclusive }`, serialized `SCREAMING_SNAKE_CASE` as native.
- `pub struct Step { action, state, actor, kind: String, sources: Vec<String> }`.
- `pub struct Counterexample { prefix: Vec<Step>, cycle: Vec<Step> }`.
- `pub struct FileCheck { design, prop, faults: Vec<String>, flags: BTreeMap<String, bool>, hypotheses: BTreeMap<String, bool>, params: BTreeMap<String, usize>, verdict, states, counterexample }`.
  - It serializes with `flags`, `hypotheses` and `params` flattened, so that for presence its JSON has exactly the keys of the native `Check`.
- `pub fn render_check(sk: &Sketch, c: &FileCheck) -> String`. It is native `render_check` with the case's words taken from `report` and the actors' `phrase`.

### §2. The state layout

A slot is one byte. The layout follows declaration order:
- phases, then state variables. An array takes one slot per index, up to the parameter's `max`;
- the fault budgets, one slot per fault;
- per run (per index when it has `per`): one slot for the position (0 = not running, else 1 + the step number), then its locals.

Values:

| Type | Byte |
|---|---|
| bool | 0 or 1 |
| enum, phase | the value's index |
| `set I` | a bitmask, so `max(I) <= 8` |
| ordinal | its rank after renumbering |
| `T?` | 0 for `none`, else 1 + the value |

Slots past the parameter's actual size stay 0.

---

### Task 1: The expression language

**Files:**
- Create: `src/sketch_lang.rs`; add `pub mod sketch_lang;` to `src/lib.rs`
- Test: `tests/sketch_lang.rs`

**Interfaces:**
- Produces: the `sketch_lang` items listed in Shared types, exactly as named.

- [ ] **Step 1: Write the failing tests** in `tests/sketch_lang.rs`:
  - `precedence_and_associativity`:
    - `a || b && c` is `Or(a, And(b, c))`;
    - `a => b => c` is `Implies(a, Implies(b, c))`;
    - `x ? y : z ? u : v` nests to the right;
    - `!a == b` is `Not(Eq(a, b))`;
    - `s - (e ? {self} : {})` is `Diff(s, Cond(..))`.
  - `quantifier_body_runs_right`: `exists c in conn: live[c] && x` has an `And` body.
  - `set_forms`:
    - `{}` is an empty `SetLit`;
    - `{self}` is a one-element `SetLit`;
    - `{c in conn | entries[c] == fresh}` is a `Comp` with var `c` and index `conn`.
  - `run_predicates`: `running(heartbeat(self))`, `at_first(heartbeat(c))`, `at(read(r), reader.fill)` (the key `reader.fill`) and `running(reconciler)` (`arg: None`).
  - `statements`:
    - `let gone = expired_seen`;
    - `entries[gone] = absent`;
    - `if tomb: closed[self] = true`;
    - `start heartbeat(c)`;
    - `stop reconciler`;
    - `phase[self] = live[self] ? idle : close`.
  - `templates`:
    - `"(its own {{self}} left out)"` is `[Text, Hole(SetLit[SelfIdx]), Text]`;
    - in `"{tomb ? 'a{x}' : ''}"`, the `'a{x}'` literal holds a nested template;
    - `"{for c in conn if live[c]: '{c}' sep ', ' else 'none'}"` gives a `For` with `cond`, `sep` and `empty`;
    - `'it\'s'` unescapes to `it's`.
  - `errors_give_the_column`:
    - `parse_expr("live[c] &&")` → column 11, reason contains `expected an expression`;
    - `parse_template("fresh {x")` → column 7, reason contains `not closed`;
    - `parse_expr("first(conn)")` → reason contains `unknown function 'first'`;
    - `parse_expr("a + 1")` → reason contains `no numbers`.
  - `both_sketch_files_parse`: read `docs/sketches/presence.sketch.json` and `docs/sketches/cache-aside.sketch.json` as `serde_json::Value`, and walk them:
    - every string under `if`, `end_if`, `guard`, `when`, `while`, `value`, `converge`, `always`, and each `constraints` item, parses with `parse_expr`;
    - every item of `do` and `end` parses with `parse_stmt`;
    - every `label`, `title` and `describe`, and each `report` string, parses with `parse_template`;
    - every `for` parses with `parse_binding`.

- [ ] **Step 2: Run and see them fail.** Run `cargo test --test sketch_lang`. Expected: it does not compile (no module `sketch_lang`).

- [ ] **Step 3: Implement `src/sketch_lang.rs`.** A hand-written lexer and a recursive-descent parser following `docs/sketch-format.md` §3.
  - **Lexing.** Identifiers may contain `_` and `.`, but a `.` only inside the key argument of `at`.
  - **Templates.** Text is scanned up to `{`. A hole is parsed as an expression, or as `for …`, up to its matching `}`. In a hole, a `'…'` literal is a nested template.
  - **Errors.** Every error carries the column of the token where it was found.

- [ ] **Step 4: Run the tests.** Run `cargo test --test sketch_lang`. Expected: all pass.

- [ ] **Step 5: Commit.**
```bash
git add src/sketch_lang.rs src/lib.rs tests/sketch_lang.rs
git commit -m "Sketch files: parse expressions, statements and templates"
```

### Task 2: Declarations and designs

**Files:**
- Create: `src/sketch_file.rs`; add `pub mod sketch_file;` to `src/lib.rs`
- Test: `tests/sketch_file.rs`

**Interfaces:**
- Consumes: `sketch_lang::parse_expr` (constraints).
- Produces:
  - `CheckError`;
  - `compile(json: &str) -> Result<Sketch, Vec<CheckError>>`, restricted in this task to `format`, `sketch`, `params`, `max_states`, `index`, `enums`, `phases`, `state`, `holes`, `constraints`, `actors`, `faults` (names and keys only), `scenarios` and `report`. The other fields are accepted and kept unread until Task 3.
  - The `Sketch` methods `name`, `params`, `designs`, `code`, `parse_code`, `within`, `changes`, `faults` and `actor_flags`.

- [ ] **Step 1: Write the failing tests** in `tests/sketch_file.rs`:
  - `presence_designs_match_the_native_ones`: for the presence file, the `code` of each of `designs()` equals `sketch_presence::Design::all()` mapped to `code()`, in the same order: 48 codes.
  - `within_and_changes_match_the_native_ones`: for every pair of the 48 designs, `within` equals native `Design::within`. For every design, `changes` equals native `changes`.
  - `codes_round_trip`: `parse_code(code(d)) == Some(d)` for each design. `parse_code("atomic+bogus")` is `None`.
  - `cache_aside_has_nine_designs`: `after+plain` comes first. `before+lease` is within `double+lease`.
  - `declaration_errors_name_their_path`: each case is a minimal mutation of the presence file's JSON, as a `serde_json::Value` edited in the test. The expected `(path, substring of reason)`:
    - an unknown key at the top level: `foo` → (`foo`, `unknown field`);
    - `holes[1].as_built = "bogus"` → (`holes[1].as_built`, `not an option`);
    - `holes[1].within = [["guarded","versioned"],["versioned","guarded"]]` → (`holes[1].within`, `cycle`);
    - the constraint `"cache == separate"`, which the as-built design meets but which leaves no valid design with `cache == atomic` → no error. Then the constraint `"false"` → (`constraints[0]`, `no design satisfies`);
    - the constraint `"!(write == loaded)"` → (`constraints`, `the design as built breaks`);
    - `index[0].size = "bogus"` → (`index[0].size`, `unknown parameter`);
    - `state[0].type = "conn -> Bogus"` → (`state[0].type`, `unknown type 'Bogus'`);
    - `params[0].max = 9` → (`index[0]`, `more than 8`): a set over `conn` must fit a byte (Review Focus 3);
    - a second enum named `Status` → (`enums[1].name`, `declared twice`).

- [ ] **Step 2: Run and see them fail.** Run `cargo test --test sketch_file`. Expected: it does not compile.

- [ ] **Step 3: Implement the declarations in `src/sketch_file.rs`.**
  - Deserialize with `serde_json::Value`, then walk it by hand, so that each error carries its JSON path. Unknown fields are errors, except `note`, which is allowed on every object.
  - Designs follow `docs/sketch-format.md` §7:
    - the product in hole order;
    - constraints filtered with a minimal evaluator over hole values only (Task 4 brings the full evaluator);
    - a stable sort by `changes`;
    - `within` over the transitive closure of the pairs.

- [ ] **Step 4: Run the tests.** Run `cargo test --test sketch_file`. Expected: all pass.

- [ ] **Step 5: Commit.**
```bash
git add src/sketch_file.rs src/lib.rs tests/sketch_file.rs
git commit -m "Sketch files: declarations, holes and designs"
```

### Task 3: Names, types, static checks and `keel sketch check`

**Files:**
- Modify: `src/sketch_file.rs`, `src/main.rs` (dispatch and `USAGE`)
- Create: `tests/sketch-files/tiny.sketch.json`, and the bad files listed below in `tests/sketch-files/bad/`
- Test: `tests/sketch_file.rs`

**Interfaces:**
- Consumes: Tasks 1 and 2.
- Produces:
  - `load(path)`;
  - the compiled programs inside `Sketch`: resolved names and slot references, the types of each expression, templates and the state layout of §2;
  - the `Sketch` methods `hypotheses`, `properties`, `kinds` and `report`;
  - the command `keel sketch check FILE`. It prints `FILE: ok (<n> designs, <k> kinds of step, <h> hypotheses)` and exits 0, or prints one `path: reason` line per error and exits 1.

**The tiny sketch.** `tests/sketch-files/tiny.sketch.json` is a valid base for the bad files:
- a parameter `n` (1..2, default 1) and a symmetric index `i` over `n`;
- an enum `S` = `[off, on]`, and a state `s: S`;
- a flag hole `f`;
- a run `r` per `i`, `steady`, bound to the phase `p` (`[idle, busy, done]`). It has:
  - a step `r.set`, which does `s = on`;
  - a step `r.unset` with `if: f`, which does `s = off`;
  - the end `p[self] = done`.
- an action `env.go` (`for x in i`, `guard: p[x] == idle`, `do: p[x] = busy`, not steady);
- a fault `stop`, with key `fault.stop` and budget 1;
- a hypothesis `h` that blocks `r` while `false`;
- a property `on` (`converge: s == on`), and a scenario `all`;
- `describe: "s {s}"`.

- [ ] **Step 1: Write the failing tests.** A table test, `each_bad_file_is_rejected_with_its_path`. Each file in `tests/sketch-files/bad/` is the tiny sketch with one change. `keel sketch check` on it exits 1, and its output contains the path and the reason. Covering the error list of `docs/sketch-format.md` §9:

| File | Change | Path | Reason contains |
|---|---|---|---|
| `unknown-variable.json` | `do: ["t = on"]` | `runs[0].steps[0].do[0]` | `unknown name 't'` |
| `unknown-type.json` | `state[0].type = "T"` | `state[0].type` | `unknown type 'T'` |
| `unknown-index.json` | `for: "x in j"` | `actions[0].for` | `unknown index 'j'` |
| `unknown-hole.json` | `if: "g"` | `runs[0].steps[1].if` | `unknown name 'g'` |
| `unknown-hypothesis.json` | `implies: ["k"]` | `hypotheses[0].implies[0]` | `unknown hypothesis 'k'` |
| `missing-key.json` | the `key` of `r.set` removed | `runs[0].steps[0]` | `no key` |
| `duplicate-key.json` | the second step's key set to `r.set` | `runs[0].steps[1].key` | `key 'r.set' used twice` |
| `constraint-never.json` | `constraints: ["f && !f"]` | `constraints[0]` | `no design satisfies` |
| `step-never.json` | the second step's `if` set to `f && !f` | `runs[0].steps[1].if` | `no valid design` |
| `hypothesis-run.json` | `blocks: "q"` | `hypotheses[0].blocks` | `unknown run 'q'` |
| `hypothesis-step.json` | `steps: ["r.nope"]` | `hypotheses[0].steps[0]` | `unknown step 'r.nope'` |
| `property-type.json` | `converge: "s"` | `properties[0].converge` | `expected bool` |
| `if-reads-state.json` | the second step's `if` set to `s == on` | `runs[0].steps[1].if` | `reads shared state` |
| `end-stays.json` | `end: ["p[self] = busy"]` | `runs[0].end` | `does not leave the phase` |
| `ordinal-shown.json` | add `state: {o: ordinal}`, `describe: "{o}"` | `describe` | `an ordinal is not displayed` |
| `name-clash.json` | add a state variable `on: bool` | `state[1].name` | `also a value of enum 'S'` |
| `spawn-per.json` | add the action `{spawn: "r", guard: "true"}` | `actions[1].spawn` | `has per` |
| `lowest-no-for.json` | `lowest: true` on an action without `for` | `actions[0].lowest` | `needs for` |
| `start-phase-run.json` | `do: ["start r(x)"]` | `actions[0].do[0]` | `bound to a phase` |
| `unbalanced-hole.json` | `describe: "s {s"` | `describe` | `column 3` |
| `empty-program.json` | the first step's `if` set to `f`, the second's to `f` | `runs[0]` | `empty program` with `design` |
| `implies-cycle.json` | two hypotheses implying each other | `hypotheses` | `cycle` |
| `hypothesis-name-clash.json` | the hypothesis key set to `f` (a hole) | `hypotheses[0].key` | `also the name of` |

  Also add:
  - `both_sketch_files_pass_check`: `keel sketch check` on the presence and cache-aside files exits 0. It prints `48 designs, 33 kinds of step, 2 hypotheses` for presence, and `9 designs` for cache-aside. This only checks: it never explores.
  - `the_tiny_sketch_passes_check`.

- [ ] **Step 2: Run and see them fail.** Run `cargo test --test sketch_file`. Expected: the new tests fail (no `check` subcommand).

- [ ] **Step 3: Implement resolution and checks in `src/sketch_file.rs`.**
  - Resolve names in the order of `docs/sketch-format.md` §3, and type every expression.
  - Compute the layout of §2.
  - Static checks:
    - the `if`, `end_if` and empty-program checks run per valid design, using the minimal evaluator over holes, locals treated as unknown;
    - the "reads shared state" check is syntactic: an `if` or an `end_if` may reference holes, locals and `self` only.
  - In `docs/sketch-format.md` §9, add the rejections this plan adds to the validated format, under "Added by the interpreter (M1)":
    - a hypothesis key equal to another name of the file;
    - an index larger than 8 when a set ranges over it, an enum with more than 255 values, more than 254 ordinal slots.

    At run time, the interpreter also refuses two steps whose labels render the same text with different `steady`.
  - In `src/main.rs`, route `Some("sketch") if args.get(1) == Some("check")` before the other `sketch` arms. Add the `USAGE` lines.

- [ ] **Step 4: Run the tests.** Run `cargo test --test sketch_file`. Expected: all pass.

- [ ] **Step 5: Commit.**
```bash
git add src/sketch_file.rs src/main.rs tests/sketch_file.rs tests/sketch-files docs/sketch-format.md
git commit -m "Sketch files: resolve and type every field; keel sketch check"
```

### Task 4: The interpreter

**Files:**
- Create: `src/sketch_interp.rs`; add `pub mod sketch_interp;` to `src/lib.rs`
- Test: `tests/sketch_interp.rs`

**Interfaces:**
- Consumes: `Sketch` and `Design` (Task 3), and `explore::System`.
- Produces: `RunConfig`, `config`, `Instance`, `instance` and `describe`, as in Shared types.

**Semantics to implement,** each from `docs/sketch-format.md`:
- the evaluation of expressions and statements, in order;
- `let`;
- cases, with the label rendered after the case's `do` (§4);
- the next step chosen at the end of a step;
- `end_if`, and the run's `end`;
- locals reset at the end of a run;
- phase-bound runs, which start and stop when their phase changes;
- `start` and `stop`;
- `spawn`, which fuses the start with the first step;
- `lowest`, with its interchangeability check: an error if the eligible indices differ;
- faults, with their budget;
- hypotheses, whose `blocks`, `steps` and `while` hold back the run;
- renumbering ordinals after every step (`new` is above all);
- the order of successors (§6);
- `steady` → `Step::fair`;
- the actor of each successor;
- no symmetry reduction in M1: `symmetric` is accepted and ignored.

- [ ] **Step 1: Write the failing tests** in `tests/sketch_interp.rs`, with presence at `connections = 1`:
  - `initial_state_describes_as_native`: in `separate+loaded`, `describe` of the initial state is `row offline | registry: c1 - | connected: none`.
  - `native_counterexamples_replay_step_by_step`. For each design among `separate+loaded`, `atomic+versioned`, `separate+guarded+rec`, `separate+loaded+excl` and `atomic+loaded+hb+tomb`, each of the four fault sets, and each of the three effective hypothesis values (neither, write, both):
    - run native `sketch_presence::check(.., Prop::Converge)` at 1 connection;
    - when it has a counterexample, walk its `prefix` then its `cycle` from the interpreter's initial state;
    - at each step, exactly one successor of the interpreted state has `label == step.action`;
    - its `describe` equals `step.state`, and its actor and key equal `step.actor` and `step.kind`.
  - `ordinals_are_renumbered`: in `atomic+versioned`, after `c1 opens` and `c1 open handler runs the script: …`, the state's description ends its row part with `(older version)`. After the open handler's write is applied, it reads `(latest version)`. Reaching the same state twice by two paths gives byte-equal states, which shows that the renumbering is dense.
  - `a_none_comparison_is_an_error_not_a_panic` (Review Focus 1). In a copy of the tiny sketch with a state `o: ordinal?`, a local `w: ordinal`, and a step whose `do` is `if o >= w: s = on`, taking that step returns `Err` containing `r.set` and `none`.
  - `same_label_different_steadiness_is_an_error` (Review Focus 4). Two actions with the same label text, one steady and one not, enabled from the initial state, give an `Err` naming both keys.
  - `lowest_takes_the_lowest_eligible_index`: in the tiny sketch with `n = 2` and `lowest: true` on `env.go`, the initial state has one `env.go` successor, for index 1.

- [ ] **Step 2: Run and see them fail.** Run `cargo test --test sketch_interp`. Expected: it does not compile.

- [ ] **Step 3: Implement `src/sketch_interp.rs`.**
  - `System::successors` cannot return `Err`. The `Instance` records the first run-time error and stops producing successors.
  - `check` (Task 5) returns that error.
  - The tests reach successors through a `pub fn successors(&self, s) -> Result<Vec<Succ>, String>` on `Instance`. `Succ` holds `label`, `next`, `steady`, `key` and `actor`.

- [ ] **Step 4: Run the tests.** Run `cargo test --test sketch_interp`. Expected: all pass.

- [ ] **Step 5: Commit.**
```bash
git add src/sketch_interp.rs src/lib.rs tests/sketch_interp.rs
git commit -m "Sketch files: interpret a sketch as a System"
```

### Task 5: Checking properties and the `keel sketch FILE` command

**Files:**
- Modify: `src/sketch_interp.rs`, `src/main.rs` (dispatch and `USAGE`)
- Test: `tests/sketch_interp.rs`

**Interfaces:**
- Consumes: Task 4.
- Produces:
  - `check`, `FileCheck`, `Verdict`, `Step`, `Counterexample` and `render_check`, as in Shared types;
  - the command `keel sketch FILE --design CODE [--<param> N]... [--faults a,b] [--<actor flag>]... [--assume H]... [--withdraw H]... [--max-states N] [--json]`.
- **What the command checks.** Every property whose `needs` are present, in declaration order: with `--manual`, presence checks `converge`, then `manual`.
- **Output.** It prints `render_check` for each, or a JSON array of `FileCheck` with `--json`.
- **Hypotheses.** The lines `Hypotheses:` and `  <key> assumed|withdrawn` come first. A hypothesis not given is withdrawn.
- **Routing.** Route `Some("sketch") if args.get(1).is_some_and(|a| a.ends_with(".json"))`.

- [ ] **Step 1: Write the failing tests** in `tests/sketch_interp.rs`, with presence at 1 connection:
  - `check_is_native_check`: for `separate+loaded` with no fault, `converge`, all three hypothesis values, `check` gives the native verdict, the same `states`, and the same counterexample, step by step (`action`, `state`, `actor`, `kind`).
  - `json_has_the_native_keys`: `serde_json::to_value(FileCheck)` has exactly the keys of `serde_json::to_value(native Check)` for the same check. The values of `design`, `prop`, `faults`, `manual`, `connections`, `verdict` and `states` are equal.
  - `text_is_the_native_text`: `render_check(file check)` equals native `render_check(native check)` for `separate+loaded` (`converge`, no fault, neither hypothesis), and for `atomic+loaded` (`manual`, with the user).
  - `cli_runs_a_design`:
    - `keel sketch docs/sketches/presence.sketch.json --design separate+loaded --connections 1` exits 0;
    - its stdout contains `separate+loaded converge with faults none (1 connections,` and `FAILS`.
  - `cli_input_errors` (Review Focus 2). Each exits 1, with a message:
    - `--connections 4` → `connections must be 1 to 3`;
    - `--design bogus` → `unknown design 'bogus'`;
    - `--faults nope` → `unknown fault 'nope': lapse, crash`;
    - `--assume heartbeat_before_close --withdraw heartbeat_write_before_close` → `the first implies the second`.
  - `budget_cut_is_inconclusive`: `--max-states 5` on `separate+loaded+rec` gives `inconclusive`, never `holds`.

- [ ] **Step 2: Run and see them fail.** Run `cargo test --test sketch_interp`. Expected: the new tests fail.

- [ ] **Step 3: Implement `check` and the command.**
  - **`converge`** follows native `check` (`bottom_components`, the first wrong state in BFS order, `fair_cycle_in`).
  - **`always`** stops the exploration at the first violation, as `explore_system`'s `stop` allows.
  - **Counterexamples** are rebuilt by replaying the path, as native `replay` does: with no symmetry, the graph's states are concrete.
  - **`render_check`** takes `report.stays_wrong` and the actors' `phrase`. It takes the hypothesis suffix from the strongest assumed hypothesis, as native does: the one that `implies` the others.

- [ ] **Step 4: Run the tests.** Run `cargo test --test sketch_interp`. Expected: all pass.

- [ ] **Step 5: Commit.**
```bash
git add src/sketch_interp.rs src/main.rs tests/sketch_interp.rs
git commit -m "Sketch files: check properties; keel sketch FILE"
```

### Task 6: Equivalence at 1 connection, and the docs

**Files:**
- Create: `tests/sketch_differential.rs`
- Modify: `docs/sketch-format.md` (status line), `README.md` (the two new commands)

**Interfaces:**
- Consumes: Tasks 2-5, and native `sketch_presence::{Design, Config, Fault, Prop, check}`.

- [ ] **Step 1: Write the test** `presence_file_equals_native_at_one_connection`. For each of the 48 designs, for each of the three effective hypothesis values:
  - `converge` under each of the four fault sets;
  - `manual` with the user and no fault.

  That is 720 checks. For each, it asserts equal:
  - the verdict;
  - `states`;
  - the counterexample: the same number of `prefix` and `cycle` steps, and each step's `action`, `state`, `actor` and `kind`.

  The successor order has no test of its own: native `successors` is private, and the native code is not modified. Equal counterexamples pin it, because a counterexample is the first wrong state in BFS order, and BFS order follows the successor order.

  On a mismatch, the message names the design, the scenario, the hypothesis values and the first differing step.

- [ ] **Step 2: Run it.** Run `cargo test --release --test sketch_differential`. Expected: pass.
  - Any mismatch is a bug of Tasks 4-5, to fix there, never in the test.
  - The state counts must be equal: at 1 connection there is no symmetry to explain a gap.

- [ ] **Step 3: Update the docs.**
  - **`docs/sketch-format.md`.** The status line says M1 is done: "read by `keel sketch check` and `keel sketch FILE`; equal to the native sketch at 1 connection (720 checks)".
  - **`README.md`.** Under the sketch commands, add the two usages, one line each, with the rule that a hypothesis not given is withdrawn until M4.

- [ ] **Step 4: Run the full gate.**
  - `cargo fmt --all --check`: no output.
  - `cargo clippy --release --all-targets -- -D warnings`: no warning.
  - `cargo test --release`: every test binary passes.

- [ ] **Step 5: Commit.**
```bash
git add tests/sketch_differential.rs docs/sketch-format.md README.md
git commit -m "Sketch files: the presence file equals the native sketch at 1 connection"
```
