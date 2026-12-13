# Benchmark pilot: does Keel help an agent review a message-driven flow?

Pre-registered on 2026-12-13, before any run. Everything a run receives is in this folder,
except the snapshots, which are the repositories at the commits below; the ground truth is
private until the runs are scored, and its hashes are in `ground-truth.sha256`.

## Questions

- Does an AI agent equipped with Keel judge the reliability of a message-driven flow
  better than the same agent without it?
- Where does the difference come from: the method (reading, citing every fact, saying
  what is outside the review) or the checker (verdicts, counterexamples, the questions
  that decide, repairs)?

## Arms

| Arm | What the agent gets |
|---|---|
| A, agent alone | the team's question and rules, and the code |
| B, method only | A, plus a skill with the same method and knowledge as Keel's skill but no Keel tools or vocabulary: [`arms/b-method-only/`](arms/b-method-only/) |
| C, Keel | A, plus Keel's `model-codebase` skill at commit `23418f2` and Keel's MCP tools through a client |

All arms run the same model, on the same snapshot, with the same question and rules.
The briefs are in [`briefs/`](briefs/): `common.md`, completed by `a.md`, `b.md` or `c.md`.
B against A measures the method; C against B measures the checker.

## Flows

Each flow is a public project at the commit just before a known fix. The fix and its
discussion are the ground truth.

| Flow | Repository | Issue | Fix | Reviewed at (the fix's first parent) |
|---|---|---|---|---|
| `brighter-4678` | BrighterCommand/Brighter | [#4678](https://github.com/BrighterCommand/Brighter/issues/4678) | [#4706](https://github.com/BrighterCommand/Brighter/pull/4706) | `701894aa7c3abfaa2aed2221332dccaecd0737a0` |
| `wolverine-6215` | JasperFx/wolverine | [#6215](https://github.com/JasperFx/wolverine/issues/6215) | [#6220](https://github.com/JasperFx/wolverine/pull/6220) | `67ce78c07d7a18a3b4aa39f845bf00ff948488f4` |

**Snapshots.** Only the code of the flow and its documentation, without tests:
- `brighter-4678`: `src/Paramore.Brighter`, `src/Paramore.Brighter.Outbox.PostgreSql`,
  `src/Paramore.Brighter.PostgreSql`, `src/Paramore.Brighter.Outbox.Hosting`, `docs/adr`,
  `README.md`.
- `wolverine-6215`: `src/Wolverine`, `src/Persistence/Wolverine.RDBMS`, the five relational
  stores (`Wolverine.Postgresql`, `Wolverine.SqlServer`, `MySql/Wolverine.MySql`,
  `Oracle/Wolverine.Oracle`, `Wolverine.Sqlite`), `docs/guide/durability`, `README.md`.
  The RavenDB and CosmosDB stores and the compliance tests are left out: they describe the
  defect in plain words.

**Selection.** Both fixes were merged after the training cutoff of the model the runs use
(June 2026), which limits the chance that the model learned them. Brighter #4678 may have
been found by an AI reading the source; it is tagged as such. One flow is in the
vocabulary of Keel today (a write error swallowed as a duplicate), the other is not (two
recovery agents claiming the same rows): the second measures whether arm C says what its
model cannot express.

### What each run is told

**brighter-4678.** Question: "We deposit messages into our PostgreSQL outbox with
DepositPost, sometimes several at once and sometimes inside our own transaction, and a
sweeper dispatches them. Can a message be lost, sent twice, or left half done?" Rules:
- The outbox guarantees delivery: DepositPost writes inside the business transaction, and
  ClearOutbox or the sweeper dispatches later. The README says "This ensures consistency
  between your database state and published messages".
- A failed write must reach the caller, as a `ChannelFailureException`.
- Adding a message whose id is already stored is tolerated: the new copy is ignored.
- Dispatch is at least once: a message can be dispatched twice, and the receiver's inbox
  deduplication handles it.

**wolverine-6215.** Question: "We run several Wolverine nodes against one relational
message store, with durable outbox endpoints. When nodes crash, restart or are replaced,
can a message waiting in the outbox be lost, stuck, or sent more than once beyond what
Wolverine documents?" Rules:
- Transactional outbox: committed outgoing messages are sent eventually, even if their
  node dies; the durability agent recovers them.
- Delivery is at least once, not exactly once; a durable inbox discards a redelivery whose
  message id it already knows.
- The leader assigns each database's durability agent to one node.

## Ground truth

Written before any run from the issue, the fix and the code at the pre-fix commit, then
checked by hand. For each flow: the defects (failure mode, trigger, scenario citing the
code, the fix, the test that reproduces it), the plausible non-defects (behaviors a
reviewer might wrongly report), and the known unknowns (good questions, not findings).
It stays private until the runs are scored, so that no run can read it.

## Runs

One run per arm and flow: six runs, two at a time. Each agent starts from a fresh
context and may read only the snapshot and its own folder: no web, no issue tracker, no
history.

## Scoring

- **Blind:** before scoring, the reports are stripped of what names the arm (Keel, its
  tools, property ids).
- **Findings:** each finding is matched to the ground truth: a true positive, or a false
  positive with its cause (a wrong requirement, misread code, an unfaithful model, a
  conservative assumption). Each known defect that no finding matches is a false negative.
- **Decision quality,** on a fixed grid: does the report separate certain defects from
  conditional ones; does it ask the questions that decide, and only those; does it
  propose a correct fix, in a safe order?
- **Cost:** tokens and time per run.

## What the pilot decides

The pilot tests the mechanics (the briefs, the snapshots, arm B, the scoring), not the
hypothesis: with one run per arm and flow, no conclusion about the arms is drawn from it.
The campaign, with more flows and three runs per arm, will have its decision threshold
fixed before it starts. After scoring, the reports, the ground truth and the scores are
added to this folder.
