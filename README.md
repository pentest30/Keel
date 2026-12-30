# Keel — Architecture Synthesis & Trade-off Engine (M1–M5)

A Rust implementation of milestones **M1** to **M5** from `MVP_REQUIREMENTS.md`:

- **M1:** state and transition types, the primitive library, an explicit-state checker
  for safety and fairness-aware liveness, the reference catalog and the verification
  acceptance scenarios.
- **M2:** bounded synthesis from the primitives, pruning rules that each give a
  reason, merging of behaviourally identical candidates, minimal admissible designs,
  structural pattern recognition, and a conflict analysis when no valid solution exists.

- **M3:** extended ordering and authority models. An independent durable journal is a
  third authority, from which both the database effect and the visible event are
  derived. Per-aggregate publication order is a new requirement (INV-09), and aggregate
  keys make each aggregate its own concurrency scope.

- **M4:** a seeded discrete-event simulator, independent of the checker, that runs each
  admissible design's own protocol stages under a common workload. It provides the
  analytical outage benchmark, Pareto comparison that handles noise and missing data, a
  disclosed weighted ranking, priority and workload sensitivity, and a JSON export that
  re-runs identically.

- **M5:** a local web UI and HTTP API. Runs execute on a bounded background executor
  and can be cancelled, keeping partial results. Run inputs and results are persisted
  and immutable, while decisions are appended. Exports are a Markdown ADR and a JSON
  bundle; re-importing the bundle into the same engine reproduces the run exactly. The
  whole decision workflow runs locally, with no AI service.

An MCP server (`keel mcp`) lets an assistant such as Claude call verification,
synthesis, repair, migration ordering, the unknowns analysis, the catalog and comparison
directly; see [Use Keel from an assistant](#use-keel-from-an-assistant-mcp).

## The decision workflow (M5)

```bash
npm --prefix web ci                     # once, with Node 20.19 or later
npm --prefix web run build              # the interface, which cargo embeds in the binary
cargo run --release -- serve            # http://127.0.0.1:8080, runs stored in ./keel-data
```

Without the two `npm` commands, the binary has no interface: it serves the API, and a page that
says how to build it. The rest of Keel never needs Node.

Options: `--addr host:port`, `--data <dir>`, and `--jobs <n>` for concurrent runs (each
run already uses every core while verifying).

Open that URL: the first screen lists the runs, and the dossiers when Keel serves some (the run
reports of the sketches: see [docs/web-interface.md](docs/web-interface.md)). A run opens on its
candidates. *New run* and *Import bundle* are on the first screen and in the sidebar's switcher.
The four views follow FR-08:

1. **Problem.** A structured form covers authorities, requirements, capabilities
   (yes/no/unknown), the finite domain, the failure model and search limits. Below it
   are the workload (a preset, quick fields, or the full JSON) and the objectives with
   optional weights. The form also shows what has no field of its own, first of all the
   hypotheses the problem asserts, and the full problem as JSON, which can be edited.
   *Validate* lists the properties that will be checked. *Start* queues the job. When you
   open a past run, the form shows its inputs; running again creates a new run and keeps
   the old one.
2. **Candidates.** This view shows the outcome and search statistics, and a card per
   minimal verified design with its request-path diagram and workers. Rejections are
   grouped by violated property, each with its shortest counterexample trace. It also
   shows the pruning rules applied, minimal relaxations when no design is valid, and a
   filterable table of every candidate. Opening a candidate verifies it fully (not the
   early-stopped screening) and shows every property's verdict and counterexample.
3. **Simulation.** A metrics table gives mean ± standard deviation over repetitions,
   with the best value per objective in bold. Two time-series charts follow, with
   outage windows, a crosshair moved by the pointer or the arrow keys, legend toggles,
   and the values as a table. The view ends with the
   analytical check, the Pareto frontier with dominated designs still inspectable, the
   disclosed weighted ranking, and priority and workload sensitivity.
4. **Decision.** Choose a verified design. Frontier designs are trade-offs; choosing a
   dominated one requires a reason. Add a rationale, a reason for each rejected option,
   unresolved items and who decided. Decisions are appended, never overwritten. Download
   the ADR or the bundle here, and preview the ADR.

A bar on every view shows the run id, status and progress, a *Cancel* button, the input
hash (FNV-1a of the canonical request and the engine version), the engine version and
whether the run reproduces an imported bundle. *Import bundle* re-runs a bundle and reports
`identical` or `differs`.

### HTTP API (spec §6)

| Method & path | Purpose |
|---|---|
| `POST /problems` | Validate and store a problem; returns its id and the properties to check |
| `GET /problems/{id}` | A stored problem |
| `POST /runs` | Queue a run: `{problem, workload?, objectives?, weights?, workload_sensitivity?, include?}` → 202 |
| `GET /runs` | Run summaries (status, progress, outcome, decision, reproduction) |
| `GET /runs/{id}` | Inputs, status, progress and results (the candidate list is served separately) |
| `GET /runs/{id}/candidates?verdict=&q=&offset=&limit=` | Filtered, paged candidate summaries |
| `GET /runs/{id}/candidates/{candidateId}` | Full verification evidence for one candidate (URL-encode the id) |
| `POST /runs/{id}/cancel` | Cancel a queued or running job; partial results are kept and marked |
| `POST /runs/{id}/decisions` | Append a decision `{chosen, rationale, rejected?, unresolved?, decided_by?}` |
| `GET /runs/{id}/export?format=md\|json` | ADR (Markdown) or bundle (JSON) |
| `POST /runs/import` | Re-run a bundle and compare its results |
| `GET /meta` | Engine version, scenario and workload templates, metrics, catalog |

Errors come back as `{"errors": [...]}` with status 400, 403, 404, 409, 415 or 422, and 429
when the queue is full. The server binds to 127.0.0.1 by default. It answers only
requests whose `Host` is its own address, which guards against DNS rebinding. It refuses
(403) a POST whose `Origin` is another site's, and accepts only `application/json` POST
bodies; a script sends no `Origin` and is not affected. The UI is served with a strict
Content-Security-Policy. There is no authentication: this is a
local, single-user tool.

**Persistence.** Each run is stored in `<data>/runs/<id>.json`, written atomically
through a temporary file and a rename. A run that was in progress when the server
stopped is loaded back as `interrupted`.

**The bundle** (`keel.bundle/0.1`) contains:

- the request: problem, failure model, limits, workload with seed, objectives, weights
- the checked properties with their formulas
- the synthesis report: candidate definitions, verdict per property, exploration
  bounds, counterexamples, assumptions, pruning, conflicts
- the comparison: per-repetition metrics, summaries, Pareto result, ranking,
  sensitivity
- the decision history, including rejected options with rationale and unresolved items
- limitations, the engine version and the input hash

Wall-clock timings are kept out of the results, so a re-run compares byte for byte.

From the command line:

```bash
cargo run --release -- bundle --scenario event-first --workload order-confirmation > bundle.json
```

```bash
cargo run --release -- reproduce bundle.json       # "Reproduced: the re-run is identical ..."
```

```bash
cargo run --release -- adr bundle.json > ADR.md    # the same ADR as the UI export
```

`bundle --no-workload` stops after verification. `reproduce` refuses a bundle made by
another engine version, and reports a bundle whose request no longer matches its input
hash.

## Use Keel from an assistant (MCP)

`keel mcp` serves the [Model Context Protocol](https://modelcontextprotocol.io) on stdin
and stdout. A Claude session, or any other MCP client, can then verify a design, run a
synthesis, repair a running design, order its migration, find which unknown facts decide
its verdict or read the catalog itself, instead of going through the CLI.

Build the binary, then register it with Claude Code (this writes Claude Code's own
configuration):

```bash
cargo build --release
claude mcp add keel -- /path/to/Keel/target/release/keel mcp
```

On Windows:

```powershell
claude mcp add keel -- E:\Keel\target\release\keel.exe mcp
```

Other clients take the same command and argument, for example:

```json
{ "mcpServers": { "keel": { "command": "/path/to/keel", "args": ["mcp"] } } }
```

| Tool | Arguments | Result |
|---|---|---|
| `keel_verify` | a problem (`problem` inline, `problem_file` or `scenario`); a design (`protocol` inline, `protocol_file`, or `protocol_id`: a catalog id or a synthesized id such as `db:C.ceo\|orelay\|dedup`); `traces` (default true) | The verdict (VERIFIED, CONDITIONAL, REJECTED, UNKNOWN, INCONCLUSIVE), the violated properties with their counterexample traces, the unknown and unavailable capabilities, every property's verdict, the exploration statistics, the assumptions and, when the inputs cite evidence, the facts it supports and the claims without evidence |
| `keel_synthesize` | a problem; `max_steps`; `verbose`; `traces` | The outcome, the minimal verified designs, the minimal conditional designs with their conditions, the minimal relaxations when nothing is valid, and the rejections grouped by property. The pruning rules are included only with `verbose: true` |
| `keel_repair` | a problem; the current design (`protocol`, `protocol_file` or `protocol_id`); `max_steps`; `slack` (default 0) | The current verdict with its short reasons, the closest verified repairs and, unless the design is already conditional, the closest conditional ones, each with its changes in plain words, recognized pattern and protocol JSON, and the search statistics |
| `keel_migrate` | a problem; the current design; the target (`target` inline, `target_file` or `target_id`; default: the closest repair); `order` (a plan to check); `max_steps` | The numbered changes, the order found or the plan checked, with each step's verdict, what it fixes and breaks and the verifier's evidence, the changes that cannot go first, a safe order when the plan regresses, and the scope of the check |
| `keel_unknowns` | a problem; a design; `unknowns` (facts such as `design.dedup`, `failures.lost_acks`, `capability.atomic_deduplication`); `combinations` (default false) | The shortest tree of questions that settles the verdict, each leaf with its verdict and reasons, the decisive facts and those not worth asking, the count per verdict and, on request, every combination |
| `keel_catalog` | `id` (optional) | The reference protocols with their structure, recognized pattern, tactics and required capabilities, and the scenarios |
| `keel_compare` | a problem; `max_steps`; `workload` (a preset or an inline object) or `workload_file`; `objectives`; `weights`; `workload_sensitivity`; `include` | Simulated metrics for each verified design, the Pareto frontier, the ranking and the sensitivity analyses (the per-repetition time series stay in `keel simulate --json`) |
| `keel_schema` | `part` (optional) | The problem and protocol JSON: primitives, workers, dedup, capabilities, the evidence of each fact, the INV and LIV properties with what enables each, the verdicts, the candidate id codes, the workload and the metrics |

Each result is JSON (`structuredContent`, repeated as text with the summary first). The
examples, scenarios and catalog protocols are also exposed as resources:
`keel://examples/db-first.json`, `keel://scenarios/<name>` and `keel://catalog/<id>`.

- **Model errors are tool errors, not crashes.** Invalid JSON, an unknown primitive or
  an invalid problem returns `isError: true` with a message that names the faulty element
  (for example `steps[1]: unknown variant ...`), so the assistant can correct its model.
  Unknown arguments are refused too, so a misspelt option is not silently ignored.
- **Lighter inputs.** Over MCP, a problem may omit `schema` and `name`, and a protocol
  may omit `id`, `name` and `description`. Relative paths resolve against the server's
  working directory, so absolute paths are safer.
- **One call at a time.** Tool calls run one after another, since each verification
  already uses every core. `ping` and `notifications/cancelled` are still handled during
  a call. A cancelled synthesis or repair stops at the next candidate and sends no result.
- **Timing.** A full synthesis at the default depth takes seconds to minutes: about
  8 s for `db-first` and `event-first` on a 12-thread laptop, and about 90 s for `journal`.
  `max_steps` 1 answers in about 0.1 s, and `max_steps` 2 in about a second. Verifying
  one design takes milliseconds. A repair runs the same enumeration as a synthesis: about
  6 s for `outbox-unsafe-cleanup` on `db-first`, and so does `keel_migrate` without a
  target. With a target, `keel_migrate` and `keel_unknowns` answer in tens of
  milliseconds on the scenarios.
- **Protocol.** The server speaks JSON-RPC 2.0, one message per line. Only protocol
  messages go to stdout; logs go to stderr. It supports both eras of the protocol. Older
  clients use the `initialize` handshake (2025-11-25, 2025-06-18, 2025-03-26 and
  2024-11-05). Current clients send the version in each request's `_meta` and can call
  `server/discover` (2026-07-28). An unsupported version gets the list of supported ones.

### Model a codebase (Claude Code plugin)

The [plugin](plugin/README.md) starts `keel mcp` and adds the `model-codebase` skill: the
assistant explores a repository, models how one flow commits a decision and publishes
it, cites the file and lines behind each fact ([Evidence](#evidence-prototype)), verifies
the model and reports the verdict, the claims without evidence and the questions that
decide it. With `keel` on the `PATH`:

```
/plugin marketplace add pentest30/Keel
/plugin install keel@keel
```

The skill is a plain Agent Skill, so other assistants can load it too.

## Run it

You need Rust 1.85 or later (edition 2024). There are no external services.

```bash
cargo test --release
```

CI (`.github/workflows/ci.yml`) runs `cargo fmt --check`, `cargo clippy -D warnings` and
`cargo test --release` on every push to `main` and on pull requests.

```bash
cargo run --release -- verify                         # db-first scenario, every catalog protocol, with traces
```

```bash
cargo run --release -- verify --scenario event-first --no-traces
```

```bash
cargo run --release -- verify --protocol commit-gated-timeout-discard --assumptions
```

```bash
cargo run --release -- verify --problem examples/db-first.json --json
```

A design that is not in the catalog can be checked from a protocol JSON file, in the
format `keel_schema` part `protocol` describes. `keel verify` runs the hypothesis
ablation for each design (about thirty verifications each), so checking the whole
catalog takes about half a minute:

```bash
cargo run --release -- verify --scenario db-first --protocol-file my-design.json
```

```bash
cargo run --release -- catalog
```

```bash
cargo run --release -- synthesize --scenario db-first            # derive designs from the problem alone
```

```bash
cargo run --release -- synthesize --scenario event-first --traces --assumptions
```

```bash
cargo run --release -- synthesize --scenario broker-only-db-first   # contradictory: no valid solution
```

```bash
cargo run --release -- synthesize --scenario db-first --max-steps 4 --all --json
```

```bash
cargo run --release -- synthesize --scenario journal              # M3: event sourcing on a journal
```

```bash
cargo run --release -- synthesize --scenario ordered-db-first     # M3: INV-09 per-aggregate order
```

```bash
cargo run --release -- synthesize --scenario two-aggregates       # M3: keys as concurrency scope
```

```bash
cargo run --release -- show 'db:S>C.ce>L|-|dedup'                   # full evidence for one candidate
```

```bash
cargo run --release -- simulate --scenario event-first                 # AC-10 outage benchmark (default workload)
```

```bash
cargo run --release -- simulate --scenario event-first --workload order-confirmation --weights acceptance_rate=3,convergence_latency_p99=1,cost=1 --sensitivity
```

```bash
cargo run --release -- simulate --scenario event-first --workload saturated   # AC-11: non-draining backlog
```

```bash
cargo run --release -- simulate --scenario db-first --workload examples/order-confirmation.workload.json --json > report.json
```

```bash
cargo run --release -- reproduce report.json                           # AC-14: identical re-run
```

```bash
cargo run --release -- mcp                                             # MCP server on stdin/stdout (see above)
```

Exit codes: `0` means at least one candidate was verified, `2` means no valid solution,
and `1` means invalid input.

## Validation against real implementations

`validation/` checks Keel's verdicts against behaviour documented by NServiceBus,
Spring for Apache Kafka, Debezium and KurrentDB. Each case carries a verbatim quote from
the vendor's documentation or source code, a Keel encoding of the steps it describes,
and both verdicts.

- Seven of twelve cases agree as Keel stood.
- Four agree after model extensions made for them:
  - consumer dedup records that expire (`failures.dedup_expiry`)
  - relays that replay from a recorded position, with convergence as LIV-04
  - append deduplication only within a window (`failures.append_dedup_window`), with
    INV-11 and INV-12
- One differs: Debezium's claim about the end result, against INV-10's ordering at every
  moment. Keel confirms the former as LIV-04.

See `validation/README.md`, re-checked by `tests/validation.rs`.

That validation is partly circular, because the catalog was written with those failures
in mind. `validation/blind/` holds predictions for designs that were not in the catalog:
Dapr's transactional outbox (two modes), Wolverine's durable outbox and DotNetCore.CAP's
RabbitMQ transport. Each was encoded from the vendor's mechanism documentation and source
only. The predictions were committed before any search for evidence, and are scored
afterwards. Of six failure predictions, three are confirmed by independent reports, three
have no evidence either way, and none is refuted:
- [dapr/dapr#11267](https://github.com/dapr/dapr/issues/11267): intents of failed
  transactions are redelivered indefinitely;
- [dotnetcore/CAP#1822](https://github.com/dotnetcore/CAP/issues/1822): CAP marks a message
  sent without waiting for the broker, even with `PublishConfirms` on. A reproduction
  shows that this is a regression since v8.3.3, so a message the broker rejects is lost
  while CAP records it as sent.

## Results on the reference scenarios

| Candidate | db-first | event-first | Why it fails |
|---|---|---|---|
| dual-write-db-first | REJECTED | REJECTED | INV-03: lost event (commit, then crash before publish) |
| dual-write-publish-first | REJECTED | REJECTED | INV-01: ghost event (publish, then rollback) |
| outbox | **VERIFIED** | **VERIFIED** | |
| outbox-no-dedup | REJECTED | REJECTED | INV-04: a lost ACK leads to a second business effect |
| outbox-unsafe-cleanup | REJECTED | REJECTED | INV-03: row deleted before a confirmed send |
| outbox-unchecked | REJECTED | REJECTED | INV-08: 60 + 60 units authorized against a stock of 100 |
| listen-to-yourself | REJECTED | **VERIFIED** | INV-05: the event is visible before the DB effect |
| listen-to-yourself-unchecked | REJECTED | REJECTED | INV-08 (and INV-05 under db-first) |
| commit-gated | **VERIFIED** | **VERIFIED** | |
| commit-gated-timeout-discard | REJECTED | REJECTED | INV-03: resolver discards, then a late commit |
| cdc-reconstruction | **VERIFIED** | **VERIFIED** | |
| cdc-unsafe-retention | REJECTED | REJECTED | INV-03: history expires before publication |

Each reference case has 139 to 5,286 reachable states. All 12 candidates on one scenario
(about 14,500 states in total) take roughly 35 ms on a 4-vCPU Xeon @ 2.3 GHz.
NFR-03 targets 10,000 states within 5 s per case.

## Synthesis (M2)

**Search.** For each allowed authority, the engine considers:

- every request-path sequence of up to `limits.max_steps` steps (default 3) drawn from
  24 step variants
- crossed with every combination of background workers, at most one variant per kind
- crossed with both consumer dedup tactics

`src/synthesis.rs` knows no pattern names. A test checks that its source contains none
of the catalog's pattern labels and never calls the recognizer.

**Pruning, with reasons.** Two groups of rules remove impossible, dead or redundant
structures:

- request-path rules S01–S11, such as a repeated primitive, no commit point, an empty
  transaction, RELEASE without STAGE, or a redundant pre-check
- data-flow rules W1–W6, such as a worker with no input, a durable record nothing reads,
  or a staged event that is never released

Unsafe designs are *not* pruned. They go to the verifier, so their counterexamples stay
inspectable. Then admission rules C1 and C2 drop candidates whose authority is not
allowed or that need a capability declared `no`. Every rule reports its count and an
example candidate.

**Verification.** Candidates are screened in parallel. The order of results is fixed, so
runs are deterministic. A candidate's exploration stops at its first mandatory safety
violation: it is rejected either way, and its other properties are reported as "not
evaluated". `keel show <id>` gives the full evidence. Candidates explored to completion
are fingerprinted (FNV over the labelled transition system), and identical models are
merged as behavioural duplicates.

**Minimal designs.** A verified design is *minimal* when no other verified design is a
strict sub-structure of it. A sub-structure has the same authority, a subsequence of
steps using fewer flags, a subset of workers, and dedup no stronger. Minimal designs are
then labelled by structural signature (`src/recognize.rs`). The labels never affect
admissibility, and a design that matches no signature is reported as an "unclassified
composition".

| Scenario | Candidates | Time | Minimal verified designs found |
|---|---|---|---|
| db-first, ≤3 steps | 3,636 (180 verified) | ~2.2 s | Transactional Outbox, CDC + reconstruction, Commit-Gated Messaging |
| event-first, ≤3 steps | 3,636 (184 verified) | ~2.2 s | the three above + Listen to Yourself |
| event-first, ≤4 steps | 7,728 (336 verified) | ~4.3 s | same four families |
| broker-only + db-first (contradictory) | 102 (0 verified) | ~2.1 s | none; relax: allow DB authority, or drop INV-05, or drop INV-02 |

Times are wall clock on 4 vCPUs (Xeon @ 2.3 GHz).

Results worth noting:

- The minimal commit-gated design is `STAGE -> DB_COMMIT` with a fenced resolver and
  *no* RELEASE in the request path: the resolver is enough. Without the resolver,
  `STAGE -> DB_COMMIT -> RELEASE` fails LIV-01 (crash before release).
- The minimal outbox keeps its rows forever. Cleanup is a retention and storage
  trade-off for the simulation (M4), not a correctness requirement.
- Outbox and CDC have isomorphic models (223 states each). They are deliberately not
  merged: their labels differ and so will their operational costs.

**No valid solution (AC-12).** The search is repeated without the authority and
capability declarations, and the engine reports the minimal sets of constraints whose
relaxation would admit a design. Screening gives exact blocking sets for fully explored
candidates and lower bounds for those stopped early. A candidate whose lower bound
already contains a known exact set is skipped; this is sound, since it can never give a
smaller relaxation. The rest are fully verified within a budget. Each relaxation is
exact for its cited example, and the report says when the budget cut the analysis short.

## Repair (prototype)

Synthesis gives the smallest designs that satisfy a problem. A team with running code
asks something else: what is the smallest change to *its* design that does? `keel repair`
verifies the current design, enumerates the synthesis space (same pruning, same capability
admission), verifies every candidate and ranks the admissible ones by edit distance from
the current design. Distance only orders the results; every verdict comes from the
verifier, and the closest repairs are re-verified with the full check.

```bash
cargo run --release -- repair --protocol outbox-unsafe-cleanup          # db-first scenario
cargo run --release -- repair --problem p.json --protocol-file current.json --slack 1 --json
```

One change is counted per inserted, removed or replaced request-path step (aligned), per
added, removed or changed background worker (matched by kind), and for a change of
deduplication or authority. Verified and conditional repairs are listed separately, each
from its smallest distance (plus `--slack`). Exit code: 0 if the design is verified or a
verified repair exists, 2 otherwise.

The two answers differ in practice. For scheduled jobs whose worker runs an external
program and then marks the job done (a crash in between runs it again), the current design
is `DB_COMMIT[check+effect+outbox] | RELAY(outbox) | dedup=None`, rejected on INV-04.
Synthesis proposes `DB_COMMIT[effect+outbox]` with atomic deduplication: two changes, one
of which removes a harmless in-transaction check. Repair proposes one change: record the
operation id with its effect, atomically (conditional on that capability). For a direct
dual write, the closest repairs keep the direct publish and add a recovery path (outbox and
relay, CDC, or staging) rather than removing it: the migration path teams actually take.

A current design's `dispatch` step and its relay's `skips_aged` flag, which synthesis never
proposes, are carried over: each candidate with an outbox commit is also checked with the
dispatch right after that commit, and each with an outbox relay with the flag, beside the
candidate without them. Keeping them costs nothing, so a repair whose defect lies elsewhere
leaves them alone, and removing either is one scored change.

Limits: the search is the synthesis space (request paths of up to `max_steps`, extended to
the current design's length up to 4 steps); all changes weigh the same, so a change of
authority counts as much as a flag; costs come from `keel simulate`, not from repair.

## Migration (prototype)

A migration is deployed one change at a time, and every intermediate design runs for a
while: checking only the target is not enough. `keel migrate` takes the changes between
the current design and a target (by default the closest repair), verifies the design for
every combination of them (2^n designs for n changes, at most 10) and searches the orders
of the changes for one in which no step breaks a property that held before it. A property
holds when it is VERIFIED or CONDITIONAL; a capability declared unavailable, or an authority
the problem does not allow, counts as broken.

```bash
cargo run --release -- migrate --protocol outbox --to cdc-reconstruction
cargo run --release -- migrate --protocol outbox --to cdc-reconstruction --order 2,4,1,3,5
cargo run --release -- migrate --problem p.json --protocol-file current.json   # target: closest repair
```

Ties between safe orders go to the one that fixes earliest, then to the one that adds
before it replaces and replaces before it removes (expand, switch, contract), then to the
lowest change numbers. `--order` checks a given plan instead and rejects it at its first
regressing step, with the property it breaks, the verifier's reason and a safe order when
one exists. Exit code: 0 for a safe order (found or given), 2 when every order, or the
given one, breaks something, 1 on input errors.

From an outbox to CDC (five changes, 32 designs), Keel finds the order teams use by
experience: add the history relay and expiry, switch the commit from outbox to history,
then remove the outbox relay and cleanup. Switching the commit first, or removing the
outbox relay first, leaves events unpublished (LIV-01, LIV-03): a plan that starts by
removing the relay is rejected at step 1. From a direct dual write to an outbox, the
direct publish is removed last, once the relay runs.

Limits:
- Every intermediate design is verified on its own, as if deployed on an empty system.
  The switch itself is not modeled: records written by one design and still pending when
  the next takes over (outbox rows when their relay is removed) must be drained, and the
  expand-switch-contract preference keeps old mechanisms in place as long as possible.
- Properties are true or false: from a design that already loses events on a crash, a
  step that loses every event is not a regression. `keel simulate` measures how much.
- A change of a request-path step is one change: switching a commit from outbox to
  history cannot pass through a commit that writes both.

## Unknowns (prototype)

A model of a running system mixes facts that were checked with facts nobody knows yet:
does the consumer deduplicate, can an acknowledgement be lost, is a capability available.
Keel never invents an answer, and CONDITIONAL alone does not say which answers matter.
`keel unknowns` verifies the design under every combination of answers and prints the
shortest tree of questions that settles the verdict, plus the questions that never change
it, so nobody needs to ask them.

```bash
cargo run --release -- unknowns --problem p.json --protocol-file current.json \
    --unknown design.dedup --unknown failures.lost_acks --unknown failures.max_crashes
```

Facts are named as in the JSON: `design.dedup`, `design.acks_failures` (does the consumer
acknowledge a delivery whose handler failed), `failures.<name>` (every failure flag and
`failures.max_crashes`, whose "yes" is the declared bound) and `capability.<name>`.
Capabilities the problem declares unknown are asked automatically when the design needs
them under some answer. Every combination is verified (at most 256); the tree has the
fewest leaves, then the least depth, and splits on verdicts, each leaf listing its
reasons. Exit code: 0 if the design is verified whatever the answers, 2 otherwise.

For scheduled jobs whose worker runs an external program and then marks the job done,
six unknowns give 64 combinations. Two questions decide: does the program record the job
id with its effect (if not, the verdict hinges on whether an acknowledgement can be lost:
at-most-once fails, INV-04), and is atomic deduplication available. Client retries,
rollbacks and crashes of the request path never change the verdict. The same four failure
flags leave a transactional outbox with atomic dedup verified in all 16 combinations.

Limits: answers are independent yes/no values; facts that constrain each other are not
expressed. Only the consumer's deduplication is a design fact for now; other elements
(a worker, a step flag) are not yet questions.

## Evidence (prototype)

A model of a running system is only as good as the facts it rests on. A problem and a
design can say, fact by fact, what supports them: a file and its lines, a document, a
person who confirmed it. Evidence never changes a verdict. The report lists the facts that
cite evidence and the claims about the system that none supports, so a reviewer knows what
to check first.

```json
"evidence": {
  "design.steps[0]": [{
    "source": "src/orders/place_order.rs", "line": 42, "end_line": 57,
    "quote": "insert_order(&tx, &order)?; insert_outbox(&tx, &event)?; tx.commit()?;",
    "note": "the order and its outbox row commit in one transaction"
  }],
  "design.workers[0]": [{ "source": "src/outbox/relay.rs", "line": 18 }]
}
```

Facts are named as in `keel unknowns`: `design.authority`, `design.steps[i]`,
`design.workers[i]` (`design.workers` for a design without workers), `design.dedup` and
`design.acks_failures` in a design (indexes from 0); `allowed_authorities`,
`capability.<name>`, `requirements.<name>` and `failures.<name>` in a problem. Each item
needs a `source`; `line`, `end_line`, `quote` and `note` are optional. A key that names no
fact of its document is an input error, with a hint when the fact belongs to the other one.

A design that cites evidence describes a running system, so each of its facts that cites
none is reported as a claim without evidence. In a problem that cites evidence, the claims
are the capabilities declared yes or no and the failures declared less likely than Keel's
defaults (a fault turned off, fewer crashes). An unknown capability claims nothing, and
requirements are the question, not claims. `keel verify` prints both lists after the
properties; `keel_verify` returns them under `evidence` (shape: `keel_schema part=evidence`).

Limits: Keel does not open the sources, so a quote that no longer matches its lines goes
unnoticed. A step's flags share the step's evidence.

## Trace replay (prototype)

`keel sketch replay` asks whether a sketch file can explain what a real program was observed to do:

```bash
keel sketch replay docs/sketches/account.sketch.json docs/sketches/account.map.json \
  tests/fixtures/replay/mutations.trace.json
```

The trace holds the program's own events, with their values. The map says which event each step of
the sketch looks like, and which steps nobody observes. For each trace, the replay keeps every state
of the model compatible with the events so far, and answers:

- **compatible**: complete when an end was observed, otherwise only a prefix;
- **incompatible**: the longest explained prefix, the compatible states just before, the events
  expected and the one observed;
- **inconclusive**: the state budget ran out, or the recording lacks something.

Values count, not only the names of the steps: an identifier saved that is not the one received is
rejected. Exit code: 0 if every trace is compatible, 2 otherwise. Accepted traces do not prove that
the model covers the program.

The example replays two small teaching programs, one in C# and one in Java, that create an account
at a remote service: their 28 recorded traces, and six traces written by hand from known mutations.
The formats and the calculation are in [docs/trace-format.md](docs/trace-format.md).

## Inventory of effects (prototype)

`keel sketch effects` asks the opposite of a citation: what does the code do outside that the sketch
does not say?

```bash
dotnet run --project tools/csharp-effects -- src/App/App.csproj \
  --entry Shop.OrderHandler.PlaceAsync --out order.effects.json
keel sketch effects order.sketch.json order.links.json order.effects.json .
```

The first command reads the C# with the compiler and lists every call that leaves the code from the
entry methods of a flow, with its file, line, quote and the path that leads to it. The second says
what each call does (HTTP, database, message, cache, file, timer...), and ties it to steps of the
sketch through a links file. An effect that is neither linked nor set aside with a reason is
**undecided**, and shows. So does a call that Keel does not know.

When the running program chooses what a call leads to (reflection, `dynamic`, a dispatcher of your
own), `--declared <file>` says it. What is found this way is marked as a claim, and the call stays
listed.

Exit code: 0 if every effect is decided, 2 otherwise. Nothing undecided does not prove that the model
is complete: what a stored procedure or a library does inside is not seen. No verdict changes.

With `--map`, each effect also names the events to record there for a trace replay. The formats, the
kinds and the blind spots are in [docs/effects-format.md](docs/effects-format.md). The reader needs
the .NET 10 SDK; Keel does not.

`keel sketch order order.effects.json` needs no sketch: among the writes that stay when the program
stops, it tells what runs before what, on which conditions, and what can stop the program between two
of them. It reads the ways through the code, not a run: a window it shows is not a defect. The method of
the entry is told in full, the others take one line each: `--method <name>` tells one, `--all` everything.
Calls that Keel does not know may write too: when an entry reaches some, the report starts by saying that
it cannot conclude, how many they are, and which matter most.

## Simulation and comparison (M4)

**What is simulated.** The simulator runs each *minimal verified* design from synthesis,
plus its verified bounded-retention variant (the same design with safe expiry of outbox
rows, history or log entries). Catalog protocols can be added with `--include`, but
only if they verify. Conditional and rejected designs are listed and never ranked.

**Engine (`src/sim/`).** The engine is a discrete-event simulator:

- Time is integer microseconds. Events at the same time run in insertion order.
- Randomness comes from SplitMix64 streams, separate for arrivals, service times and
  ACK losses. Every design therefore sees the same arrivals for a given seed (common
  random numbers).
- Each request-path step runs on the database or broker station, a FIFO single server
  plus a fixed latency. Then the design's own workers run: relay, CDC reader,
  projector, resolver scan and consumer.

The model covers:

- **Outages:** queued request-path work fails fast; worker queues pause.
- **Timeouts.**
- **Finite durable storage:** requests are refused when it is full (backpressure).
- **Lost ACKs:** retries with backoff and a cap, so duplicates occur; atomic dedup
  suppresses duplicate effects.
- **Warmup and drain.**

A request counts as accepted only when its authoritative decision is durable. Rejections
(unavailable, timeout, storage), unfinished work, and logical operations versus physical
deliveries are counted separately.

**Metrics.** Each run reports:

- acceptance rate and throughput
- acceptance and end-to-end convergence latency (p50, p95, p99, each with its sample size)
- publication and materialization lag
- consistency-gap duration
- publication and materialization backlog, with a time series
- peak and average durable storage
- retries, duplicate deliveries and duplicate effects
- recovery time per outage: recovered, *non-draining under continuing arrivals*, or not
  recovered
- unfinished operations
- cost in user-defined units

With repetitions, each metric is reported as mean ± standard deviation over n runs.

**Analytical check.** With constant arrivals and a single outage, every design that
keeps accepting during the outage is compared against λ·d and λ·d/(μ−λ). On the AC-10
benchmark the outbox accepts exactly 30,000 events during the outage. Its peak backlog
is 30,001, including one event already in flight, and it drains in 99.9975 s (100 s
expected). Broker-first designs accept nothing during the outage. 150,000 requests
simulate in about 50 ms.

**Pareto and ranking (`src/pareto.rs`).** Ranking follows these rules:

- **Dominance:** a design dominates another if it is no worse on every selected
  objective and strictly better on at least one.
- **Noise:** with repetitions, a difference counts only beyond twice the combined
  standard error.
- **Infinite values:** a backlog that never drains is worse than any finite value.
- **Missing metrics:** a metric missing for one design makes that pair incomparable and
  is never filled in. A metric missing for *every* design (for example recovery time
  when there is no outage) is reported as not applicable and left out.
- **Weighted ranking (optional):** applies to the frontier only. Normalization is
  min-max per objective and is disclosed in the report. A design with a missing weighted
  metric is not scored.
- **Ties:** reported as ties, never broken arbitrarily.
- **Sensitivity:** reports the winner under equal weights and with 50% of the weight
  on each objective in turn. `--sensitivity` also re-runs with arrival rate ×0.5 and
  ×1.5, outage durations ×0.5 and ×2, and with no outages, and shows how the frontier
  changes.

**Reproducibility (AC-14).** The JSON report contains the full request (problem,
workload, seed, objectives, weights) and the engine version. `keel reproduce` re-runs it
and checks that the result is identical. This needs serde_json's `float_roundtrip`;
without it the re-imported inputs could drift by one ULP.

On the stochastic order-confirmation workload (event-first problem), the frontier is
**outbox with bounded retention** against **Listen to Yourself with bounded retention**:

| Design | Acceptance during a 15 s broker outage | p99 convergence |
|---|---|---|
| Outbox + bounded retention | 100% | ~14 s (outage backlog) |
| Listen to Yourself + bounded retention | 86% | ~14 ms |

Other results on this workload:

- CDC is dominated by the outbox because its log-tailing lag is longer.
- Commit-gated messaging is dominated: it refuses requests during broker outages and pays
  for the resolver scan interval.
- Designs that retain durable records forever are dominated on storage.

## Ordering and authority extensions (M3)

**Independent journal authority.** `allowed_authorities` may now include `journal`
(capability `durable_journal`). The request-path step `JOURNAL[expected-version |
unguarded]` records the decision in a durable journal that consumers cannot see. Three
workers derive everything else from it:

- `PROJECT(journal -> db)` writes the database effect D.
- `RELAY(journal)` publishes P and records a checkpoint once the broker acknowledges.
  `RELAY(journal, after projection)` publishes only entries whose effect is already in
  the database, which is how a journal meets database-first visibility.
- `EXPIRE(journal)` deletes an entry, either only after projection and the publication
  checkpoint (safe) or at any time (unsafe).

The journal can be unavailable on the request path (`failures.journal_unavailable`).
Because the journal is independent of both stores, the gap between D and P can open in
either direction, and both INV-03 and INV-06 count the journal entry as the record that
makes the gap recoverable.

**Per-aggregate ordering (INV-09).** With `requirements.per_key_order`, the checker adds
`G((key(e) = key(f) ∧ A(e) before A(f) ∧ P(f)) → P(e))`: an event is never visible while
an earlier-authorized event of the same aggregate is not. The model records the order of
authorization only when this requirement is set, so other problems keep their state
spaces. Relays, CDC relays, journal relays and resolvers gain an `ordered` variant with
head-of-line semantics: a worker waits while an earlier operation on the same key is
unpublished. The consumer is assumed to process one aggregate's events in FIFO order,
and the report lists this assumption.

**Delivery order of every copy (INV-10).** INV-09 looks only at the first visible copy.
A relay that loses an ACK sends the same event again, and that copy can land behind a
later event of the same aggregate. INV-10 checks every physical copy: a copy of `e`
published after a later-authorized `f` is visible must be discarded by consumer dedup.
The model tags each publication and marks such a copy as stale. Like INV-09, it is
checked only when `per_key_order` is set.

The `ordered-idempotent` scenario drops the at-most-once requirement. It models a
consumer whose effect is idempotent but order-sensitive, such as "set the stock level to
x", where a duplicate is harmless and a stale copy is not. The catalog entry
`outbox-ordered-no-dedup` keeps first publications in order (INV-09 holds) and is
rejected by INV-10. Its counterexample is a lost ACK, the next event going out, then the
re-sent copy. Synthesis finds three minimal designs:

- ordered outbox with atomic dedup
- ordered CDC with atomic dedup
- `STAGE -> DB_COMMIT` with an ordered fenced resolver, *without* dedup

The last design keeps delivery order without dedup because a staged event becomes
visible exactly once. This rests on RELEASE consuming the staged record atomically, so
that a retried release is a no-op. Reports for designs with STAGE now state this
assumption.

**Replay from a recorded position and convergence (LIV-04).** Log-tailing connectors
such as CDC keep one recorded position. After a crash or lost ACK, they re-send
everything after it, so a newer event follows the stale copy again. Outbox and history
relays have a `positional` variant (`orelay@`, `hrelay@`; implies `ordered`), where a
record is confirmed only once every earlier record of its aggregate is.
`requirements.per_key_convergence` adds LIV-04, `G(newest_k(e) → F last_applied_k = e)`:
the newest event of each aggregate is eventually the last one applied. Under the per-key
FIFO assumption, the event applied last is the one with the last applicable copy in the
log: any copy without dedup, only the first copy with atomic dedup.

In the `converging-idempotent` scenario (LIV-04 without INV-09 and INV-10):

- The positional relay without dedup converges.
- An ordered relay that re-sends a single record does not: the stale copy is applied
  last.
- Unordered relays do not converge, with or without dedup.

The positional relay is still rejected by INV-10, since the regression is real while it
lasts. The scenario is limited to one request-path step: a design without dedup fails
only LIV-04, so its whole graph is explored, and two steps take over ten minutes. W7
keeps positional relays out of searches that do not ask for convergence. Under order
alone, a positional relay behaves like the ordered one with dedup and fails INV-10
without it.

**Append deduplication window (INV-11, INV-12).** `failures.append_dedup_window` lets a
broker or journal append lose its response, so the client retries with the same id
after the store's deduplication window has passed.

- A guarded append names its stream position, so the store recognizes the event there
  and the retry is idempotent. This is KurrentDB's "strong idempotency".
- An unguarded append is written again, giving a second record of the same decision.

INV-11 asks for at most one authoritative record per decision. INV-12 asks that no
client is told "rejected" for a recorded decision. A read-then-check retry sees its own
earlier reservation and is told exactly that. Both properties are checked only when the
failure is enabled.

**Aggregate keys.** `domain.keys` assigns each operation an aggregate (0–2, one key per
quantity; empty means one shared aggregate). Capacity (INV-08) is checked per key, and
guards and checks apply only within a key. Operations on different aggregates never
contend, so an unguarded append is safe there, while it is rejected on one aggregate.

**Synthesis.** The vocabulary grows to 24 step variants (`J`, `Jg`). Worker sets are now
generated per request-path sequence, only from worker kinds whose input the sequence
writes. Sets containing a worker without input are counted, not built, under W1. New and
extended rules:

| Rule | Prunes |
|---|---|
| S03 | APPEND under journal authority (the journal relay already publishes) |
| S05 | a database check outside the database authority, now including the journal |
| S11 | JOURNAL under database or broker authority (a second, competing record) |
| W2 | journal entries that no projector or relay reads |
| W3 | journal expiry that waits for a projection or checkpoint nothing records |
| W5 | an ordered worker when per-aggregate order is not required |
| W6 | a relay after projection when nothing writes the database effect |
| W7 | a relay that replays from a recorded position when per-aggregate convergence is not required |

**Results.**

| Scenario | Candidates | Time | Minimal verified designs |
|---|---|---|---|
| journal | 32,556 (788 verified) | ~16 s | `JOURNAL[guard]` + projector + relay (before or after projection) |
| journal-db-first | 32,556 (98 verified) | ~3 s | `JOURNAL[guard]` + projector + relay after projection |
| ordered-db-first | 19,696 (104 verified) | ~33 s | ordered outbox, ordered CDC, `STAGE -> DB_COMMIT` + ordered fenced resolver |
| ordered-idempotent | 19,696 (106 verified) | ~31 s | ordered outbox + dedup, ordered CDC + dedup, `STAGE -> DB_COMMIT` + ordered fenced resolver without dedup |
| converging-idempotent, 1 step | 816 (48 verified) | ~11 s | ordered outbox + dedup, ordered CDC + dedup, positional outbox or CDC relay without dedup |
| two-aggregates | 3,636 (252 verified) | ~0.5 s | outbox, CDC, commit-gated, and an *unguarded* `APPEND` + projector |

Times are wall clock on 4 vCPUs. Notes:

- Under `ordered-db-first`, the plain outbox, CDC and commit-gated designs are rejected
  by INV-09: an unordered relay or resolver may pick a later operation first, and a
  request-path RELEASE publishes in handler order rather than authorization order.
  A dual write is rejected by INV-09 as well as INV-03.
- The times were measured with the former budget of 500,000 states, which left 8 candidates
  inconclusive under each ordered scenario: redundant three-publisher designs. The default
  of 1,200,000 states decides them, and the minimal designs are the same. It costs time:
  `ordered-db-first` went from 51 s to 84 s on another PC.
- Two operations on separate aggregates are both authorized in every run. Explored
  together, their models are the product of two one-operation models, and two
  request-path steps took about 14 s. Each aggregate is now explored on its own (see
  *Independent aggregates* below), so three steps take half a second.
- The journal scenarios raise `limits.max_candidates` to 50,000, so their search is
  complete rather than truncated.

**Simulation.** A `journal` station (`workload.journal`, cost `per_journal_op`) serves
JOURNAL steps, and `failures.journal_outages` refuses requests while it is down. The
journal projector shares the projector station and the journal relay shares the relay
station. The analytical outage benchmark also applies to the journal relay.

**Ordering delay per aggregate.** `workload.aggregates` spreads operations uniformly
over that many aggregates, drawn from their own random stream so every design sees the
same arrivals. After a lost ACK, an ordered relay retries after the backoff and holds
back later operations *on the same aggregate* until the retry is confirmed. Operations
on other aggregates pass. An ordered resolver likewise releases nothing past an
undecided operation on the same aggregate. One aggregate, the default, holds back
everything and gives the most conservative delay. The `order-confirmation` preset uses
1,000.

Without the broker outage, `order-confirmation` gives these p99 publication lags (ms):

| Aggregates | Ordered outbox | Ordered CDC | Ordered commit-gated |
|---|---|---|---|
| 1 | 410 | 751 | 498 |
| 10 | 257 | 560 | 498 |
| 1,000 | 56 | 206 | 498 |

With one aggregate, every lost ACK stalls the relay for the 200 ms backoff. With 1,000
aggregates, a stall delays only its own aggregate, and the ordered outbox's lag
approaches its 50 ms polling lag. The commit-gated design releases on the request path,
so its lag is set by the resolver period, not by the aggregate count. An unordered
relay's results do not depend on the aggregate count.

## How the model works

**Protocol = data.** A protocol is built from the following parts. `src/model.rs` gives the semantics of each primitive.

- **Authority:** where the decision is committed: the database, the broker, or an
  independent journal (M3).
- **Request-path steps:** each step is one atomic boundary:
  - `AUTHORIZE` (an unlocked read)
  - `DB_COMMIT[check|effect|outbox|history]`
  - `APPEND[guarded]`
  - `JOURNAL[guarded]`
  - `PUBLISH`
  - `STAGE`
  - `RELEASE`
  - `DISPATCH`: the handler sends its own outbox row right after the commit, outside any
    batch, and marks it sent on ACK (CAP's immediate publish, Brighter's `ClearOutbox`).
    It needs an earlier `DB_COMMIT` with `outbox`. A failed dispatch leaves the row
    pending for the relay and the handler still answers success; a crash during it leaves
    the client without an answer, so a retry replays the commit; a stopped batch of the
    relay does not stop it; the relay may send the row the dispatch is sending, and the
    message goes out twice. Verified but never synthesized: it trades latency, it fixes
    nothing. Repair keeps the current design's dispatch in its candidates (right after their
    outbox commit) and may remove it as one change; it never adds one to a design without it.
- **Background workers:**
  - `RELAY`
  - `PROJECT`
  - `RECONSTRUCT+RELAY`
  - `RESOLVE`
  - journal `PROJECT` and `RELAY`
  - `EXPIRE` of outbox rows, log entries, change history and journal entries, each in a
    safe or unsafe form
  - relays and resolvers in an unordered or ordered (head-of-line) form
  - resolvers that, with no commit evidence yet, fence, discard, or wait for
    redelivery (`wait`), optionally deleting a commit marker after publishing
    (`cleanup`). The last two are verified but not synthesized.
- **Consumer deduplication tactic:** none or atomic.
- **Weaker variants**, verified but never synthesized. They describe code that does less
  than the primitive it imitates, so that a model of that code gets a verdict instead
  of a footnote:
  - a `DB_COMMIT` that swallows errors (`swallows_errors`): the handler catches a failure
    inside the transaction and goes on, so the writes made before it commit;
  - a `RELAY` that does not wait for the broker's confirmation (`unconfirmed`), or that
    gives up on a row after failed retries and marks it failed (`gives_up`);
  - a consumer that acknowledges a delivery even when its handler fails
    (`acks_failures`). When nobody knows what a consumer does, `keel unknowns` asks it as
    `design.acks_failures`.

  Each loses work only through a failure the model already has: a rollback for the
  commit and the consumer, a broker outage for the relays. With that failure turned off,
  it behaves like the primitive it weakens, and the report says so.
- **A relay that skips aged rows** (`skips_aged`), also never synthesized: its read leaves
  out rows older than an age (a `MaxAge`). Aging needs no failure: time is not modeled, so
  a pending row may age out at any moment, and eventually does if it stays pending. The
  aged row stays in the outbox (INV-03 holds) and the relay never sends it (LIV-01 fails;
  a `dispatch` of the operation's own row reads it by id and still sends it); an
  archiver that deletes it is `outbox_cleanup` with `require_sent: false`. A record that
  stops or stalls the relay's batch ages out too, which ends the stop (once per run). The
  loss is the documented behavior `relay_skips_aged`: excepted on a property, Keel checks
  it without aging, and a stopped batch's counterexample names the age-out in `until`.

Catalog entries carry a pattern name only as a label; the verifier never reads it.

**State.** Each operation has two parts:

- **Durable facts:** A, D and P as historical facts, plus the outbox row, staged
  message, log entry, change history, consumed copies, N(e) and the dedup record.
- **Volatile handler state:** the program counter, the handler status and the verdict of
  an unlocked read. `CRASH` erases only this part.

Concurrent operations share one aggregate unless `domain.keys` separates them, and
each has a stable operation ID.

**Independent aggregates.** Operations on different aggregates share only the crash
budget. Every transition of an operation reads and writes that operation's state and
the state of operations on the same aggregate, and every property is stated per
operation or per aggregate. Authorization order (`seq`) is counted per aggregate for
the same reason. The checker therefore explores each aggregate group on its own, with
the other operations idle, and combines the results. A property is violated when it
is violated in some group, and the first such group's counterexample is reported.

- **Why splitting is exact.** A run of the whole model projects onto a run of each
  group: a crash that hits no running handler of the group is dropped, which only
  leaves budget unused. The projection of a fair run is fair, because fairness is per
  transition and every fair transition belongs to one operation. Conversely, a run of
  one group with the others idle is a run of the whole model.
- **Effect.** The state count is the sum over groups instead of their product.
  `two-aggregates` is now searched at three request-path steps in half a second, where
  two steps took 14 s.
- **Budget and the cross-check.** `limits.max_states` applies to each group.
  `limits.explore_product` turns splitting off. `tests/aggregates.rs` compares both
  ways on every catalog protocol, on two aggregates and on a contended pair plus an
  independent operation. The verdicts agree on every property where exploring the
  whole model reaches a definite verdict. Exploring the whole model ran out of budget
  on 169 property verdicts that the split runs settle.

This is stronger than a generic partial-order reduction, because no interleaving of
independent groups is explored at all. It applies only to independent aggregate
groups: operations on the same aggregate are still interleaved in full.

**Failure model.** The checker covers these failures:

- crashes, up to a configured bound: of the application, which loses its handlers'
  volatile state, or of a relay or consumer between a send and its record, which then
  makes the send again
- database rollback, of the request's commit or of a consumer's effect
- broker unavailable: a send on the request path fails, and the weaker relays lose rows
- lost relay and consumer ACKs, or failed writes of the record, which cause duplicate
  physical publications and redelivery without any crash
- optionally, appends deduplicated only within a window, with lost responses and late
  client retries (`failures.append_dedup_window`, off by default)
- optionally, consumer dedup records that expire while redeliveries are possible
  (`failures.dedup_expiry`, off by default)
- client retries that reuse the same operation ID

**Safety.** The explorer runs a breadth-first search with canonical state hashing and a
predecessor link for every state. States are stored in the order they are discovered,
so the first violation found always has a shortest trace (FR-05).

**Liveness.** Each property has the form `G(A → F Q)`. The checker uses the following rules:

- A run may stutter, so if a run can stop with an obligation still pending, that counts as a violation.
- Progress steps are under *strong fairness*. These are the handler steps, relay,
  projector, resolver, expiry and consumer.
- Crashes, retries, rollbacks, outages and lost ACKs are *unfair*. They can happen, but
  the model never relies on them to make progress.

The search splits the pending states into strongly connected components (Tarjan), then
refines them in the Emerson–Lei style. The counterexample is a prefix followed by a
repeating cycle (a lasso), or a "stops here" marker.

**Verdicts.**

- `REJECTED`: a counterexample exists, an authority is not allowed, or a required
  capability is declared `no`.
- `CONDITIONAL`: a required capability is `unknown`. Unknown capabilities are never
  assumed to be available.
- `UNKNOWN`: the model finds no violation, but it leaves out traces the system may take
  and that Keel cannot represent. Either a hypothesis that Keel does not model is not
  asserted, or the design declares a mechanism outside the vocabulary (`outside_model`).
- `INCONCLUSIVE`: the state budget was reached. In that case liveness is never reported
  as passed.

Every `VERIFIED` property lists what it depends on (`depends_on`): the hypotheses
asserted that can affect it, the capabilities the design needs, the failures turned off,
and the model's bounds.

## Hypotheses: the worst case by default

For safety, the model must hold at least every trace the real system can take. Each
primitive excludes some traces: a replayed commit does nothing, a relay marks only the
rows it sent, one consumer handles one copy at a time, and so on. Each exclusion is a
named hypothesis that the problem asserts in `assumes`. Without the hypothesis, Keel
takes the worst case, in one of two ways:

- **Modeled hypotheses** add the traces they excluded, so a design that needs them is
  `REJECTED` with a counterexample.
- **Unmodeled hypotheses** have no worst-case semantics in Keel. The properties they
  affect are `UNKNOWN` wherever the model finds no violation.

| Hypothesis | Modeled | Without it |
|---|---|---|
| `commit_replay_is_noop` | yes | a replayed commit commits again (INV-13, double effect) |
| `commit_outcome_known` | yes | a commit can succeed while the handler sees a failure |
| `commit_errors_propagate` | yes | a write can fail while the commit, and the handler, go on without it (when rollbacks are possible) |
| `send_outcome_known` | yes | an accepted send (publish, append, stage, release) can be reported as failed |
| `append_dedup_unbounded` | yes | a late retry is appended again (as `failures.append_dedup_window`) |
| `relay_marks_only_sent_rows` | yes | marking a row sent can mark another pending row, never sent |
| `relay_loses_only_in_outage` | yes | a relay that gives up or skips confirmation loses rows without an outage |
| `message_ids_unique` | yes | with two operations or more, an outbox row may get the id of another operation's row still in the outbox: the commit keeps its decision and effect and writes no row, so its event is never published (INV-03, LIV-01) while the other operation's is (LIV-04), and a `dispatch` that reads its row by id gets the other operation's row and sends its message, again if it was sent (INV-04); a copy may get the id of another operation's dedup record: it is acknowledged as a duplicate without its effect (LIV-03) |
| `consumer_dedup_kept` | yes | dedup records can expire (as `failures.dedup_expiry`) |
| `consumer_redelivers_failures` | yes | a consumer can acknowledge a failed delivery (as `acks_failures`) |
| `batch_read_isolated` | yes | in a component the design declares `batched`, one record that cannot be read, at every pass, stops the pass: no record of the batch advances |
| `batch_process_isolated` | yes | in a component the design declares `batched`, one record whose processing (its send, its apply) fails every time holds the records the pass reaches after it; the read order is not modeled, so any pending record, or one committed later, may sort after it; those before it still advance |
| `serializable_check`, `stable_operation_ids`, `broker_keeps_accepted`, `release_exactly_once`, `workers_keep_no_volatile_state`, `projector_checkpoint_atomic`, `resolver_reads_consistently`, `expiry_reads_current_state`, `fifo_per_key_consumer`, `fair_progress`, `single_instance(<component>)` | no | the properties each affects are UNKNOWN |

`single_instance(<component>)` is one hypothesis per component: `handler` (a retry
never runs alongside the first attempt), `outbox_relay`, `outbox_cleanup`, `projector`,
`log_expiry`, `history_relay`, `history_expiry`, `resolver`, `journal_projector`,
`journal_relay`, `journal_expiry` and `consumer`. Keel runs each component as one
instance, so several instances are the default: what they could break is UNKNOWN until
the hypothesis is established. Components are named by kind: a design has one of each.

`batched` lists the components whose pass reads a batch of records and processes it in
one go (a retry job that fetches its waiting rows, a consumer that takes a batch of
messages). `batch_read_isolated` and `batch_process_isolated` apply only to them: the
first says the read of the batch survives a record it cannot read, the second that one
item whose processing fails does not stop the items after it. They replace
`batch_items_isolated`, which named the whole pass; a problem that still uses that name
is refused with a message naming the two.

`message_ids_unique` is new too. An existing problem file that lists `assumes` explicitly
does not name it, so it now gets the collision traces and loses the per-aggregate grouping
of the exploration unless it adds the hypothesis: a VERIFIED model with two operations or
more and an outbox commit can become CONDITIONAL on it, which is the correct reading until
a source says how ids are kept distinct.

`keel_schema` part `problem` gives each hypothesis's statement and the properties it
affects. The reference scenarios assert every hypothesis, which keeps their verdicts;
a model of a running system starts with none and asserts each one only with evidence
(`assumes.<name>`). `keel unknowns` can ask whether a hypothesis holds.

`depends_on` lists every asserted hypothesis that *can* affect a property. To know which
ones it actually needs, `keel ablate` (MCP `keel_ablate`) verifies the design with every
hypothesis asserted, then with each one withdrawn alone, the others still asserted, and by
default with each pair of modeled hypotheses withdrawn. It prints a table property ×
hypothesis: `needed` (REJECTED without it, with the trace it excluded), `-` (still
VERIFIED), `INCONCLUSIVE` (budget reached), `unmodeled` (UNKNOWN: Keel does not model the
hypothesis and cannot tell) or `n/a` (fails even with every hypothesis). Some flaws need
two exclusions lifted together: the replayed debit of benchmark 2 case 4.3 needs both a
lost commit response (`commit_outcome_known`) and a replay that commits again
(`commit_replay_is_noop`), and withdrawing either alone shows nothing. Triples are not
tried.

```bash
cargo run --release -- ablate --problem p.json --protocol-file design.json
```

A verdict can also hinge on the domain's constants. A replayed debit fails the balance
check when the balance is below twice the amount, so the client is told "refused" for a
recorded debit (INV-12), and passes it above, so the account is debited twice (INV-13).
`domain.stock_max` makes the initial stock any value from `stock` to `stock_max` (at most
32 values), each explored, so one model covers every regime; a counterexample names the
stock it starts from.

### The main verdict rests on the ablation

`keel verify` (MCP `keel_verify`) decides its verdict from the ablation, not from the
problem's `assumes`. With every hypothesis asserted, a property that fails is REJECTED.
Otherwise each hypothesis it may need is a *premise*: one whose withdrawal rejects it
(`needed`), leaves it inconclusive, or makes it UNKNOWN (`unmodeled`), and each pair of
modeled hypotheses withdrawn together that rejects it (either one excludes the trace).
The problem says what supports each premise:

- a **source**: `evidence["assumes.<name>"]`, a case sentence, a `file:line`, a
  documentation URL;
- a **contradiction**: `contradicted_by: {"<name>": [evidence items]}`, what shows the
  hypothesis false;
- or nothing.

| Premises of a property that holds with every hypothesis | Verdict |
|---|---|
| each has a source | `VERIFIED`, `depends_on` lists them |
| one has none | `CONDITIONAL`, listing those without a source |
| a needed one is contradicted | `REJECTED`, with the trace it excluded |
| an unmodeled one is contradicted | `UNKNOWN`, with cause `contradicted_premise` and the citation, apart from an ordinary UNKNOWN |

For a pair needed together (either one excludes the trace), a contradicted hypothesis no
longer counts: the premise is the one left, alone.

### Documented exceptions

A library often breaks a property on purpose, and documents it: it gives up on a message
after N retries, deletes failed records after a delay, sends without the broker's
confirmation by default. Such a known cause rejects the property with every hypothesis
asserted, and its counterexample hides every other cause: a new defect on the same
property stays invisible.

The problem's `exceptions` declare those accepted traces, per property, with their
sources: `{"property": "LIV-01", "behavior": "relay_gives_up", "description": ...,
"sources": [evidence items]}`. Keel checks that property on the system without the
behavior, as if the code did not have it; the behavior stays for every other property.

| Behavior | What it sets aside |
|---|---|
| `relay_gives_up` | an outbox relay with `gives_up` stops retrying a row |
| `relay_unconfirmed` | an outbox relay with `unconfirmed` counts a dropped message as sent |
| `expiry_before_done` | an expiry worker without its condition deletes a record not yet sent, projected or published |
| `consumer_acks_failures` | the consumer acknowledges a delivery whose handler failed |
| `relay_skips_aged` | an outbox relay with `skips_aged` leaves a row older than an age out of its read, and never sends it |

The verdict lists the exceptions applied to each property (`exceptions`, and
`exception.<behavior>` in `depends_on`); one without a source is a premise without a
source, so the property is at best `CONDITIONAL`. An exception for a behavior the design
does not have is not applied.

Only a behavior that loses work can be excepted: the five above. Validation refuses any
other name, a hypothesis, a component, a retry or a redelivery: setting aside a recovery
mechanism would hide the traces it leaves undone, which is changing the system, not
accepting a documented loss.

A liveness counterexample found with exceptions applied says which excepted behaviors stay
possible along its cycle (`until`): in the real system the situation lasts only until one
of them happens. On CAP, the stopped batch shows "only until an excepted behavior ends it:
expiry_before_done: the collector deletes a Failed row FailedMessageExpiredAfter seconds
(15 days by default)…". A safety violation needs no such note: the states of the model
without a behavior are states of the real one.

This is not the same as ignoring the runs that take the behavior. Under fairness, a run
that waits forever while an expiry stays possible is unfair in the real system, since the
expiry eventually happens; without the expiry, it is fair. That is the point: records
stuck until they expire are a cause of their own, which the expiry would hide.

The worst case, every hypothesis withdrawn, is reported beside it as information
(`worst_case`). `keel synthesize`, `keel repair`, `keel ablate`'s columns and the library's
`verify` keep verifying under the hypotheses the problem asserts.

The reference scenarios assert every hypothesis without citing a source: their designs
are CONDITIONAL in `keel verify`, never VERIFIED, until a source is cited. Benchmark 2's
case 3.1 as encoded is CONDITIONAL, with `relay_marks_only_sent_rows` among the premises
of INV-03 without a source; citing the case's range `UPDATE` in `contradicted_by` makes it
REJECTED with the row the update marks sent without sending it. Case 4.3 is CONDITIONAL
on the replay pair; citing the series' fault list (clients retry with the same operation
id after a lost response, `series-4.md:11-12`) and step 1, which records no unique id
(`series-4.md:61`), makes it REJECTED on INV-12, and on INV-13 (the double debit) once the
balance covers twice the amount: the corrected ground truth's R4.

INV-13, `G(db_applied(e) ≤ 1)`, is checked for every design: the database transaction
of a decision, or its projection, is applied at most once.

## Additions to spec v0.1 (proposed for v0.2)

| ID | Property | Why |
|---|---|---|
| INV-06 | `G((A ∧ ¬D) → R_D)` | Event-first designs need the log entry kept until it is projected. |
| INV-07 | `G(¬(A ∧ Abort))` | Decisions must be irrevocable. This is what makes the commit-gated fence safe. |
| INV-08 | `G(Σ authorized qty ≤ stock)` | Gives AC-07 a concrete domain invariant to check. |
| LIV-03 | `G(A → F N ≥ 1)` | The consumer side of "effectively once" (AC-06). |
| INV-09 | `G((key(e) = key(f) ∧ A(e) before A(f) ∧ P(f)) → P(e))` | Per-aggregate order (FR-01), checked only when `per_key_order` is set. |
| INV-10 | `G((key(e) = key(f) ∧ A(e) before A(f) ∧ copy(e) published after P(f)) → copy discarded)` | INV-09 for every physical copy, including copies re-sent after a lost ACK. |
| INV-11 | `G(records(e) ≤ 1)` | At most one authoritative record per decision when appends are deduplicated only within a window. |
| INV-12 | `G(Rejected(e) → ¬A(e))` | No client is told "rejected" for a decision that is recorded. |
| LIV-04 | `G(newest_k(e) → F last_applied_k = e)` | Per-aggregate convergence for an order-sensitive consumer (`per_key_convergence`). |
| LIV-05 | `G(staged(e) → F ¬staged(e))` | Every staged event is eventually released or discarded, so no intent is redelivered or retained forever. |
| INV-13 | `G(db_applied(e) ≤ 1)` | A replayed commit or projection must not apply a decision twice (a double debit). |
| INV-14 | `G(P(e) → held(e) W consumed(e))` | A message the broker confirmed stays held until a consumer takes it (`broker_holds_confirmed`). Added after Brighter, whose RabbitMQ messages are transient by default: a broker restart drops what the outbox already marked dispatched. Keel has no trace of a broker losing a confirmed message, so INV-14 is decided by `broker_keeps_accepted` alone: VERIFIED with a source, CONDITIONAL without one, UNKNOWN when the hypothesis is not asserted or is contradicted. |

**INV-03 is strict:** R(e) must be *durable* at every instant. A dual write is therefore
rejected right after its commit, before any crash happens. The liveness lasso shows the
crash that turns this gap into a lost event.

## Limits of this model (also listed in every report)

- The model is finite: 1 to 3 operations, at most 3 crashes, and counters that saturate
  at 2. Results are not a proof about an unbounded system or about deployed code.
- Fairness is an assumption about the deployment: recovery is eventual, retries are
  fair, and no poison message blocks a worker forever.
- Ordering is checked per aggregate under a FIFO consumer that redelivers an
  unacknowledged copy before the next one, with at most 3 aggregates.
  Cross-aggregate ordering is not modeled.
- The partial-state CDC reconstruction check is not modeled. The reconstruction
  ambiguity check (§4.4, AC-08) runs on a separately declared finite domain
  (`src/reconstruction.rs`).
- Liveness is only checked when exploration is complete.

## Layout

```
build.rs               Records the commit Keel is built from (shown with a predictions comparison)
src/spec.rs            Problem Q: requirements, capabilities (yes/no/unknown), domain, failures, limits
src/protocol.rs        Primitive vocabulary, protocol composition, capability requirements
src/model.rs           Durable/volatile state and transition semantics
src/explore.rs         BFS explorer over any transition system (`System`: the catalogue, each sketch),
                       canonical hashing, state budget, shortest traces
src/liveness.rs        Fair-SCC liveness (fairness classes) and where runs end (bottom components),
                       for any system (+ unit tests on hand-built graphs)
src/verify.rs          Properties, verdicts, admissibility, assumptions
src/catalog.rs         Reference protocols, negative controls, scenarios
src/reconstruction.rs  Reconstruction ambiguity check
src/synthesis.rs       Name-free enumeration, pruning rules, structural reduction order
src/engine.rs          Synthesis run: parallel screening, duplicates, minimal designs, conflicts
src/recognize.rs       Structural pattern signatures (labels only, applied after verification)
src/repair.rs          Smallest changes from a current design to an admissible one (edit distance)
src/migrate.rs         Orders of those changes in which no intermediate design regresses
src/unknowns.rs        Which unknown facts decide the verdict (shortest decision tree)
src/evidence.rs        What supports each fact of a model; claims without evidence
tests/acceptance.rs    M1 exit, AC-01..09, AC-12, AC-13, AC-16, determinism, input validation
tests/synthesis.rs     M2 exit (AC-01/AC-02 by synthesis), no-name rule, AC-12, minimality, determinism
tests/repair.rs        Edit scripts, closest verified/conditional repairs, repair vs minimal synthesis
tests/migrate.rs       Safe orders (outbox to CDC, dual write to outbox), rejected plans, regressions
tests/unknowns.rs      Decisive and idle unknowns, automatic capability questions, limits
tests/evidence.rs      Evidence keys and items, supported facts and claims, verdicts unchanged
tests/m3.rs            M3: journal authority, INV-09/INV-10 ordering, aggregate keys, journal simulation
tests/aggregates.rs    Aggregate groups explored separately agree with the whole model
validation/            Cases checked against vendor documentation (cases.json, README.md)
tests/validation.rs    Re-verifies every validation case
plugin/                Claude Code plugin: `keel mcp` and the model-codebase skill
.claude-plugin/        Marketplace entry for the plugin
.github/workflows/     CI: rustfmt, clippy (warnings are errors) and the full test suite
src/sim/config.rs      Workload inputs (units in names), validation, presets
src/sim/engine.rs      Discrete-event simulator interpreting each design's stages
src/sim/stats.rs       Metrics, percentiles, missing/infinite observations, repetition stats
src/sim/mod.rs         Repetitions with common random numbers, analytical check
src/pareto.rs          Dominance, frontier, weighted ranking, priority sensitivity
src/compare.rs         Decision comparison: designs to simulate, workload sensitivity, request
tests/simulation.rs    AC-06 (quantitative), AC-10, AC-11, AC-14, AC-15, NFR-04, Pareto rules
src/control.rs         Cooperative cancellation and progress (NFR-02)
src/bundle.rs          Run request and input hash, execution, decisions, bundle, ADR renderer
src/server.rs          HTTP API, job executor, file persistence (tiny_http)
tests/server.rs        M5: API workflow, persistence, cancellation, decisions, exports, re-import
tests/run_fixtures.rs  The API's answers for nine runs, recorded for the web interface's tests
src/dossier.rs         Dossiers of `keel serve --dossiers`: reports, and code excerpts by citation id
web/                   The web interface: dossiers and runs (docs/web-interface.md)
build.rs               Embeds web/dist (npm run build) in the binary; without it, a page says how to build it
src/web.rs             The embedded interface's files, and each page's CSP nonce
web/e2e/               Playwright against the real binary: keyboard journey, axe-core, CSP, network
tests/dossier_api.rs   The dossiers API: reports as written, excerpts at their revision, refusals
src/mcp/mod.rs         MCP server on stdio: JSON-RPC framing, version negotiation, cancellation, resources
src/mcp/tools.rs       MCP tools: definitions, argument checks, structured results
src/mcp/schema.rs      keel_schema: problem and protocol shapes, derived from the types where possible
tests/mcp.rs           `keel mcp` end to end: handshake, tools, agreement with the CLI, errors, cancellation
src/sketch_presence.rs `keel sketch --presence`: a decision that reads a cache and writes a database
src/sourcing.rs        Sketch steps and hypotheses cited from a sources file; structured counterexample export
src/predictions.rs     Predictions frozen by SHA-256 before a calculation, and their comparison
src/sketch_report/     The run report (schema 1), the same for every sketch; presence.rs builds the presence's
schema/                report.schema.json, the run report's JSON schema (`keel schema report`)
tests/sketch_presence.rs  The presence sketch's findings, one test each
src/sketch_lang.rs     Sketch files: the expression, statement and template language (docs/sketch-format.md)
src/sketch_file.rs     Sketch files: reading, typing and checking; `keel sketch check <file>` lists every error with its field path
src/sketch_interp.rs   Sketch files: the interpreter; `keel sketch <file>` runs every design against the file's scenarios, `--design <code>` one design
library/keel.json      Primitives of the catalogue as declarations: the outbox, its relay and the consumer. Read by tests only for now
src/library.rs         Links a design to a library, and deduces what can fail (docs/sketch-format.md, section 16)
tests/primitives.rs    The library against src/model.rs: the same steps out of every state
tests/library_engine.rs  The engine of the libraries, on a made-up one
src/sketch_ways.rs     Sketch files: the hypotheses no source settles, explored both ways (CONDITIONAL); sources and export
src/sketch_predictions.rs  Sketch files: frozen predictions, read against the sketch and compared with its verdicts
tests/sketch_ways.rs   Sketch files: both ways, sources, export, wrong ends and predictions, against the native command
src/sketch_replay.rs   Trace replay: `keel sketch replay` explains a program's traces with a sketch file (docs/trace-format.md)
tests/sketch_replay.rs Trace replay: the known answers, frozen by SHA-256 in tests/fixtures/replay/, and the sets of states
src/effects.rs         Inventory of effects: `keel sketch effects` ties what a code base does outside to a sketch (docs/effects-format.md)
src/effects/catalogue.json  What each known .NET method does outside
src/effect_order.rs    Order of the effects: `keel sketch order` tells what runs before what among the lasting writes, and what can stop in between
tests/effect_order.rs  Order of the effects: the known answers, frozen by SHA-256, and five changes that must change them
tools/csharp-effects/  The reader of C#, a .NET tool that cargo does not build; check.sh runs it on the test programs
tests/effects.rs       Inventory of effects: the known answers, frozen by SHA-256 in tests/fixtures/effects/, and four programs with what a reader can miss
tests/sketch_differential.rs  The presence file equals the native sketch at 1 and 2 connections (720 checks each; at 2, the CI runs 240),
                       and at 3 for two designs (12 checks in the CI, 12 larger ones with --ignored)
tests/sketch_report.rs The run report: fixtures, schema, the same verdicts and counterexamples as the CLI,
                       text outputs unchanged
tests/fixtures/report/ Run reports of the presence sketch, the CLI's tables for them, and the demo code
                       bases their citations point to
tests/cache_aside.rs   Cache-aside, written only as a file: the predictions frozen before its first run
                       (validation/sketch/cache-aside/), and the guide that quotes it
docs/                  Field reports, the backlog they raise, experiments (presence-sketch.md), and how to
                       write a sketch file (writing-a-sketch.md)
```

## Known limits of the synthesis

- Designs are rediscovered *relative to this primitive vocabulary*. Primitives such as
  RELAY and RESOLVE are recovery mechanisms (FR-02), not patterns, but the vocabulary
  still shapes what can be found.
- Two request-path rules exclude compositions that are legitimate but redundant here:
  - S03: APPEND under database authority, since PUBLISH covers it.
  - S06: republishing after an authoritative APPEND.
- Merging covers identical explored models only. Candidates stopped at a safety
  violation are never merged, because equal prefixes prove nothing.
- The default depth is 3 steps. At depth 4 the minimal designs are unchanged, which is
  evidence, not proof, that depth 3 suffices for this problem class.

## Known limits of the simulation

- **Aggregates are drawn uniformly.** There are no hot keys, so the per-aggregate
  ordering delay is optimistic for skewed workloads.
- **Stations are single FIFO servers with fixed latency.** The relay, CDC reader,
  projector and consumer do not contend for database or broker capacity. Batching and
  worker counts are expressed only through `capacity_per_s`.
- **Cost reflects only what the user enters.** It is ops × unit cost + GB-hours ×
  storage cost, in the user's own units, and is not calibrated.
- **Unsafe variants are not simulated.** They fail verification and are never ranked.
- **Storage is never reclaimed by time-based retention.** CDC history and broker logs
  without an expiry worker grow without bound, which is what the bounded-retention
  variants make visible.

## Known limits of the UI and service

- **Local and single-user.** There are no accounts and no authentication. Binding to a
  non-loopback address exposes the API to that network.
- **One worker by default.** `--jobs` adds concurrent runs, but each run already uses
  every core while verifying, so extra workers mostly help when simulations dominate.
- **Runs are kept, not garbage-collected.** Delete files in `<data>/runs` to remove a
  run. A bundle of the full scenario is about 3 MB, mostly the summary of every
  candidate.
- **Cancellation is cooperative.** It takes effect between candidates and between
  designs, so a single large exploration finishes before the job stops.

## Next

- Validation against systems Keel's catalog was not written around (for example Marten
  or Axon), to test whether Keel finds failures no one wrote down.
- Calibrating the simulator's stations and costs against measurements.
- The backlog from a field case (a file drop over SFTP with scheduled pickup) in
  [docs/field-report-sftp.md](docs/field-report-sftp.md): relays that re-emit under a new
  identity, more consumer dedup modes, and the inbox as the next family.
- The backlog from a second field case (telecom provisioning: a creation that calls
  several partners, and a product sync by diff) in
  [docs/field-report-provisioning.md](docs/field-report-provisioning.md): updates made of
  a removal and a new post, messages in several parts, diffs computed at request time,
  the saga sketch under the named hypotheses, and a rerun of both flows with the ablation.
- Structured counterexample traces (who acts, on whom, which steps are faults) and
  Mermaid diagrams in `keel adr`: counterexamples as sequences, migration plans as steps
  with their verdicts, the unknowns tree.
- Checking evidence against a repository: each quote still at its lines, so a model that
  drifts from its code shows it.
- Separate acknowledgement failures for relays and consumers: `failures.lost_acks`
  covers both today.
- `keel_migrate`: name the capabilities a CONDITIONAL step waits on.
- `keel_repair`: bound the search to the current design's length by default, or warn
  about its cost.
- Decisions across two stores, from the presence sketch
  ([docs/presence-sketch.md](docs/presence-sketch.md)): a decision read in one store and
  written in another, entries that expire, and calls that arrive late, after the close.
  The sketch checks one such case by hand.
- The weaker variants for the other senders: only the outbox relay can give up or skip
  the broker's confirmation today, not the history or journal relays, nor an append.

## License

Keel is licensed under either of

- the Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE)), or
- the MIT license ([LICENSE-MIT](LICENSE-MIT)),

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for
inclusion in Keel by you, as defined in the Apache-2.0 license, shall be dual licensed as
above, without any additional terms or conditions.
