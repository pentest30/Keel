# Declarative sketches, M2: equivalence at 2 connections — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** At 2 connections the presence file gives the native presence sketch's 240 verdicts, its minimal designs per fault set, its state counts and counterexamples of the same length, through an exact symmetry reduction and a matrix for sketch files.

**Architecture:**
- The compiler records, for each index, which slots belong to which position.
- The interpreter replaces every state by the least of its permutations: every permutation of every symmetric index set, sets of indices included. It replays counterexamples on concrete states, as native `replay` does.
- A matrix runs every design against every scenario of the file, computes the minimal designs per `converge` scenario, and renders the native matrix's text and JSON.
- `keel sketch <file>` without `--design` prints that matrix.

**Tech Stack:** Rust 2024; `serde`, `serde_json`; the kernel (`explore.rs`, `liveness.rs`); the M1 modules `sketch_lang`, `sketch_file`, `sketch_interp`.

**Spec:**
- `docs/sketch-format.md`, validated on 19/12/2026, and its M1 additions. Binding for every task.
- The declarative sketches spec (the *cahier des charges*, kept outside the repository).
  - §4 "Symétrie": each state is replaced by the least of its permutations, all of them tried, including in the sets of indices stored in variables. The reduction is exact: the number of states does not depend on the encoding, only the representative does. Counterexamples are replayed on concrete states.
  - §4 "Budget d'états": a cut exploration with no counterexample gives INCONCLUSIVE, never "holds".
  - §8 A1, the 2-connection part: the same 240 verdicts (48 designs × 5 columns) and the same minimal designs per fault set; the same number of states for each check; for each failure, a counterexample of the same length, with the same sequence of step keys or the gap explained by the order of successors.
  - §9 M2: "Symétrie, renumérotation, équité, budget — A1 à 2 connexions".
- The rest of A1 waits: 3 connections (M3), CONDITIONAL and the frozen predictions (M4).
- Renumbering and fairness, also in the M2 row, were built in M1 (`Ev::renumber`, `steady` → `Step::fair`). Equal state counts and cycles present on the same side at 2 connections are what verify them here.

## Precondition

Work on `feature/declarative-sketches-m2`, cut from `feature/declarative-sketches` (PR #30). Once #30 is merged, merge `main` into this branch before the final review.

## Global Constraints

- **Dependencies.** None added: `serde`, `serde_json` and `tiny_http` only.
- **Native code.** `src/sketch_presence.rs` and its tests are not modified. It is the oracle.
- **The format.** Unchanged, except one rejection added in Task 2: a file without `max_states`. It goes into §9 of `docs/sketch-format.md` with the M1 additions.
- **Exactness.** The state count of every check equals the native one. A gap is a defect, never something to explain away.
- **Counterexamples.** Their prefix length equals the native one. A different sequence of step keys, or a cycle of another length, is allowed only if it is in the test's fixed list of allowed differences, and the commit message explains it. The likely cause is the representative: the least state in byte order is not the native representative, the least in the order of native's `State` struct, so breadth-first order can reach another state of the same depth first.
- **Cache-aside is never explored in M2.** Its predictions are frozen at M5, before any calculation.
- **No private material in the repository.** Nothing from the private presence study folder: no file, no verdict table, no state count taken from it. The local comparison of Task 4 is reported in chat only.
- **CI time.** The CI's test job has a 30-minute timeout. Its last green run on #30 took 10 minutes, compilation included, on a runner with 4 cores. The 2-connection tests that run in CI take at most 10 minutes of CPU time on the development machine, measured with `--test-threads 1`, which keeps the job under about 20 minutes. A wall time measured on the 12 cores of the development machine says nothing about the runner. Anything over that budget is `#[ignore]`, run locally before the commit, and named in the commit message.
- **Errors.** Command-line values are validated as in M1: an input error, never a panic.
- **Before each commit:** `cargo fmt --all --check` and `cargo clippy --release --all-targets -- -D warnings`.
- **Commit messages** end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Leaving room for the catalogue's primitives (spec §12)

M2 adds symmetry and the matrix. Neither may close off §12:

- **The rows are built from the layout.** They come from `index_of` and the slot order, so a state class attached to a declaration later does not change them.
- **The matrix reads scenarios only.** It runs what the file's `scenarios` declare. A fault deduced from state classes later is one more fault a scenario can name.

## Review Focus

1. **A symmetric index whose parameter is below its maximum** (`n = 2`, `max: 3`). Expected: the slots of position 2 are never moved, and the state count equals the count of distinct representatives. Test in Task 1.
2. **Two symmetric index sets** (the cache-aside shape: readers and writers). Expected: the representative is the least state over the product of both sets' permutations, and each set is permuted only within itself. Test in Task 1.
3. **A set of indices stored in a run's local, in a run that serves an index** (presence's `fresh_seen`). Expected: the slot moves with its run and its bits are renamed. Test in Task 1.
4. **A matrix cut by the budget.** Expected: an inconclusive cell is not counted as holding, so it never makes another design non-minimal. The minimal designs are the native ones under the same budget. Test in Task 2.
5. **Options that only apply to one design, given to the matrix** (`--faults`, `--manual`). Expected: an input error that says the scenarios decide, as native says of `--every-end` without `--design`. Test in Task 3.

---

### Task 1: Exact symmetry reduction

**Files:**
- Modify: `src/sketch_file/ir.rs` (the rows), `src/sketch_file/compile.rs` (`layout` builds them), `src/sketch_file.rs` (drop the `dead_code` allow on `Index::symmetric`)
- Modify: `src/sketch_interp.rs` (the representative, `System`, `replay`, the concrete initial state)
- Test: `tests/sketch_interp.rs`

**Interfaces:**
- Produces:
  - `Program.rows: Vec<Vec<Vec<usize>>>`: `rows[index][row][position]` is a slot. A row is one element of a declaration across positions: a phase, an array, a run's position, one local of a run with `per`. It is built in `layout` from `index_of`, in slot order.
  - `Instance::canonical(&self, s: &[u8]) -> Box<[u8]>`: the least permutation of `s` in byte order. Every permutation of the first `n` positions of each symmetric index, with `n` the parameter's value in the run configuration. The product of the sets when there are several.
  - `Instance::concrete_initial(&self) -> R<Box<[u8]>>`: the initial state after renumbering, before the representative is taken.
- Consumes: M1's `Instance`, `Ev::initial`, `Ev::renumber`, `check`, `replay`.

A permutation `p` moves position `p[j]` to position `j`, as native `permuted` does:
- every row: `t[row[j]] = s[row[p[j]]]`;
- every slot whose `set_of` is that index, after the move: bit `j` of `t` is bit `p[j]` of `s`;
- no other slot changes. Slots at or past `n` keep their value.

Renumbering happens before the representative is taken, because a permutation does not change the set of ordinal values.

- [ ] **Step 1: Write the failing tests.** Each test explores the concrete graph itself: a breadth-first search over `Instance::successors` from `concrete_initial`, with no representative. It then compares that graph with `check`.
  - `symmetry_is_exact`: tiny at `n = 2`, design as built, scenario `all`. `check(...).states` equals the number of distinct `canonical(c)` over the concrete states `c`, and is smaller than the number of concrete states.
  - `canonical_is_the_least_permutation`: on every concrete state of tiny at `n = 2`, `canonical(c) <= c`, `canonical(canonical(c)) == canonical(c)`, and `canonical` of the state with positions 0 and 1 swapped equals `canonical(c)`.
  - `a_non_symmetric_index_is_not_reduced`: tiny with `"symmetric": false`. `check(...).states` equals the number of concrete states.
  - `positions_past_the_parameter_never_move`: tiny with `max: 3` and `n = 2`. For every concrete state, the slots of position 2 are equal in `c` and in `canonical(c)`.
  - `a_set_local_is_moved_and_renamed`: tiny whose run `r` gets a local `seen: set i`, set by its first step to `{c in i | p[c] == busy}`. A state where index 0's run holds `{x1}` and index 1's run holds `{}` has the same representative as the state with the two runs swapped and the bits renamed.
  - `two_symmetric_sets_are_permuted_each_in_itself`: tiny with a second symmetric index `k` over a second parameter `m` (`1..2`), a phase over `k`, and an action that moves it. At `n = m = 2`, `canonical` is the least of the 4 product permutations, and `symmetry_is_exact`'s comparison holds.
  - `presence_counts_states_as_native_at_two_connections`: `separate+loaded`, `separate+guarded+rec` and `atomic+versioned+hb`, faults `lapse` and `crash`, both hypotheses withdrawn. The file's state count equals `native::check`'s, and so does the verdict.

- [ ] **Step 2: Run them to see them fail.**
  Run: `cargo test --release --test sketch_interp -- symmetr canonical positions_past a_set_local two_symmetric presence_counts`
  Expected: FAIL. `canonical` and `concrete_initial` do not exist yet. Once they compile, the state counts are about twice the expected ones.

- [ ] **Step 3: Build `Program.rows` in `layout`, and implement `canonical` and `concrete_initial`.**
  - `System::initial` returns `canonical(concrete_initial)`, and `System::successors` returns `canonical(next)`.
  - `replay` takes the first successor whose representative equals the next graph state.
  - `check` replays counterexamples from `concrete_initial`. A cycle replays from where the prefix ended, as native `counterexample` does.
  - Permutations are enumerated in a fixed order. Any order gives the same least state.

- [ ] **Step 4: Run the tests and the M1 tests.**
  Run: `cargo test --release --test sketch_interp --test sketch_differential --test sketch_file`
  Expected: PASS. The 1-connection differential is unchanged, since there is no permutation at `n = 1`.

- [ ] **Step 5: Commit.**
  ```bash
  git add src/sketch_file/ir.rs src/sketch_file/compile.rs src/sketch_file.rs src/sketch_interp.rs tests/sketch_interp.rs
  git commit -m "Sketch files: exact symmetry reduction"
  ```

### Task 2: The matrix, and a required budget

**Files:**
- Modify: `src/sketch_interp.rs` (`matrix`, `FileMatrix`, `render_matrix`), `src/sketch_file.rs` (`max_states` required)
- Create: `tests/sketch-files/bad/no-max-states.json`
- Modify: `tests/sketch_file.rs` (its row in `each_bad_file_is_rejected_with_its_path`), `docs/sketch-format.md` (§1's `max_states` line, §9)
- Test: `tests/sketch_interp.rs`

**Interfaces:**
- Consumes: Task 1's reduced `check`; M1's `RunConfig`, `config`, `render_check`, `Sketch::designs`, `Sketch::within`, `Sketch::code`.
- Produces:
  - `pub fn matrix(sk: &Sketch, base: &RunConfig) -> R<FileMatrix>`: `base` gives the parameters, hypotheses and budget. Each scenario sets the faults and the optional actors.
  - Checks run in native order: for each scenario in file order, every design in `sk.designs()` order.
  - `minimal` has one entry per `converge` scenario, in order: the scenario's fault names, and the codes of the holding designs that no other holding design is `within`.
  - `pub struct FileMatrix { #[serde(flatten)] pub params: BTreeMap<String, usize>, #[serde(flatten)] pub hypotheses: BTreeMap<String, bool>, pub checks: Vec<FileCheck>, pub minimal: Vec<(Vec<String>, Vec<String>)> }`. Its JSON value equals the native `Matrix`'s for presence.
  - `pub fn render_matrix(sk: &Sketch, m: &FileMatrix) -> String`. It is native `render_matrix` with the file's words:
    - the header, `"{title}, {size}, {X assumed, Y withdrawn}. {columns}\n\n"`, with hypotheses in file order; the hypothesis part is left out when the file has none;
    - the table: `design` padded to 30, each scenario but the last padded to 18, the last one unpadded;
    - `Minimal designs that converge, per fault set:`, then `  {faults joined by '+', or 'none'}: {codes joined by ', ', or 'none'}`;
    - the counterexamples block, with each failing design and property at its first scenario, through `render_check`.
- `max_states` becomes required. A file without it is rejected with `max_states: missing field 'max_states'`. This replaces M1's silent 0.

- [ ] **Step 1: Write the failing tests.**
  - `matrix_text_is_native_at_one_connection`: for each of the three hypothesis values of `HYPS` (copy the constant from `tests/sketch_differential.rs`), `render_matrix(&sk, &matrix(&sk, &base)?)` equals `native::render_matrix(&native::matrix(1, values, 4_000_000))`, byte for byte.
  - `matrix_json_is_native_at_one_connection`: same runs, `serde_json::to_value` of both are equal.
  - `designs_are_within_as_native`: for every pair of designs, `sk.within(a, b)` equals `native::Design::within`. Together with equal verdicts, this makes the minimal designs equal at any size.
  - `a_budget_cut_matrix_counts_no_inconclusive_cell`: `max_states = 300` at 1 connection, both hypotheses withdrawn. The verdicts and `minimal` equal `native::matrix(1, values, 300)`'s, and at least one cell is `INCONCLUSIVE`.
  - In `tests/sketch_file.rs`: the row `("no-max-states.json", "max_states", "missing field 'max_states'")`.

- [ ] **Step 2: Run them to see them fail.**
  Run: `cargo test --release --test sketch_interp -- matrix designs_are_within && cargo test --release --test sketch_file each_bad_file`
  Expected: FAIL. `matrix` does not exist, and `no-max-states.json` is accepted.

- [ ] **Step 3: Implement `matrix`, `FileMatrix` and `render_matrix`, and make `max_states` required.** Update `docs/sketch-format.md`:
  - §1, the `max_states` line: "required";
  - §9, under "Added by the interpreter": the new rejection, as an M2 addition.

- [ ] **Step 4: Run the tests.**
  Run: `cargo test --release --test sketch_interp --test sketch_file`
  Expected: PASS.

- [ ] **Step 5: Commit.**
  ```bash
  git add src/sketch_interp.rs src/sketch_file.rs tests/sketch_interp.rs tests/sketch_file.rs tests/sketch-files/bad/no-max-states.json docs/sketch-format.md
  git commit -m "Sketch files: the matrix and its minimal designs; max_states is required"
  ```

### Task 3: `keel sketch <file>` without `--design`

**Files:**
- Modify: `src/main.rs` (`sketch_file_run`, `USAGE`)
- Test: `tests/sketch_interp.rs`

**Interfaces:**
- Consumes: Task 2's `matrix` and `render_matrix`.
- Produces: `keel sketch <file> [--<param> <n>]... [--assume <h>]... [--withdraw <h>]... [--max-states <n>] [--json]`. Without `--design` it prints:
  - the `Hypotheses:` lines, as with `--design`;
  - then `render_matrix`. With `--json`, it prints `[FileMatrix]` instead, an array of one, as native prints `ms` for one run.
- `--faults` or an optional actor's flag without `--design` exits 1 with `--faults runs one design: the matrix takes its faults from the file's scenarios`, and the same for `--<flag>`, followed by the usage.

- [ ] **Step 1: Write the failing tests.**
  - `cli_runs_the_matrix`: `keel sketch docs/sketches/presence.sketch.json --connections 1` exits 0. Its stdout without the `Hypotheses:` block equals `keel sketch --presence --connections 1 --withdraw heartbeat_write_before_close --withdraw heartbeat_before_close`'s without its own.
  - `cli_matrix_json`: the same with `--json` parses as an array of one matrix with 240 checks.
  - `cli_matrix_refuses_single_design_options`: `--faults lapse` without `--design`, and `--manual` without `--design`, exit 1 with the messages above.

- [ ] **Step 2: Run them to see them fail.**
  Run: `cargo test --release --test sketch_interp cli_`
  Expected: FAIL. Without `--design`, M1 exits 1 with "--design expects a code".

- [ ] **Step 3: Implement it in `sketch_file_run` and describe it in `USAGE`,** next to the `--design` form.

- [ ] **Step 4: Run the tests.**
  Run: `cargo test --release --test sketch_interp`
  Expected: PASS.

- [ ] **Step 5: Commit.**
  ```bash
  git add src/main.rs tests/sketch_interp.rs
  git commit -m "keel sketch FILE: the matrix when no design is given"
  ```

### Task 4: Equivalence at 2 connections

**Files:**
- Modify: `tests/sketch_differential.rs`
- Modify: `README.md` (the `tests/sketch_differential.rs` line), `docs/sketch-format.md` (status line)

**Interfaces:**
- Consumes: Tasks 1 to 3.

The test compares each check of the 48 designs × 5 columns with `native::check` under the same configuration:
- the verdict and the state count must be equal;
- the prefix length must be equal;
- a cycle must be present on both sides or on neither.

A different sequence of step keys, or a cycle of another length, must be in `ALLOWED_2`: a constant list of `"{code} {scenario} {hypothesis value}: keys"` or `"…: cycle length"` entries. The test fails on a difference that is not in the list, and on an entry of the list that no longer differs. The list is filled from the first run, after reading each difference. The commit message explains each kind.

- [ ] **Step 1: Write the tests.**
  - Factor M1's loop into `fn compare(connections: usize, hyps: &[(&str, bool, bool)], designs: impl Fn(usize) -> bool) -> (usize, Vec<String>, Vec<String>)`. It returns the checks run, the failures and the allowed differences. `presence_file_equals_native_at_one_connection` keeps its assertions through it, `checks == 720` included.
  - In CI, one hypothesis value: `heartbeat_write_before_close` assumed, `heartbeat_before_close` withdrawn. Four tests, `presence_file_equals_native_at_two_connections_part_{0,1,2,3}`, each running the designs whose position in `sk.designs()` is `≡ k (mod 4)`. Each asserts no failure and `checks == 60`.
  - `#[ignore]` `presence_file_equals_native_at_two_connections_other_values`: the two other values of `HYPS`, all designs, `checks == 480`.
  - `minimal_designs_equal_native_at_two_connections` is not needed: Task 2's `designs_are_within_as_native` plus the equal verdicts imply it. The test's doc comment says so.

- [ ] **Step 2: Run them.**
  Run: `cargo test --release --test sketch_differential -- --include-ignored --nocapture`
  Expected on the first run: no failure other than the differences not yet in `ALLOWED_2`, all printed. Read each one, fill `ALLOWED_2`, and run again. Expected then: PASS.
  If a state count differs, return to Task 1: exactness is not negotiable.
  Then measure the CI parts' CPU time: `cargo test --release --test sketch_differential -- part_ --test-threads 1`. Expected: at most 10 minutes. If it is over, mark parts `#[ignore]` until it fits, and record a ruling.

- [ ] **Step 3: Local check, outside the repository (report in chat only).**
  Run `keel sketch docs/sketches/presence.sketch.json --connections 2 --assume heartbeat_write_before_close` and compare with the reference matrix kept outside the repository, from its first table line to the end of its minimal designs block, and the counterexamples' prefix lengths. Expected: identical. Nothing from that file, and nothing from the comparison, is written into the repository.

- [ ] **Step 4: Update the docs.**
  - `README.md`: `tests/sketch_differential.rs  The presence file equals the native sketch at 1 and 2 connections`.
  - `docs/sketch-format.md` status: "M2 is done: the matrix, the exact symmetry reduction; equal to the native sketch at 2 connections (240 verdicts, state counts, prefix lengths)".

- [ ] **Step 5: Commit**, with each allowed difference explained in the message.
  ```bash
  git add tests/sketch_differential.rs README.md docs/sketch-format.md
  git commit -m "Sketch files: the presence file equals the native sketch at 2 connections"
  ```

## Closing checks

- `cargo fmt --all --check`, `cargo clippy --release --all-targets -- -D warnings`, `cargo test --release`. Expected: all pass, and the suite's wall time is within the CI constraint.
- `keel sketch check docs/sketches/presence.sketch.json` and `keel sketch check docs/sketches/cache-aside.sketch.json`. Expected: `ok`, the second never explored.
