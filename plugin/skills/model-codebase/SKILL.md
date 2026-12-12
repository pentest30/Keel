---
name: model-codebase
description: Models how a codebase commits a business decision and makes it visible to others (transactions, outbox tables, relays, broker publishes, change data capture, consumers, deduplication, retries) as a Keel problem and design in which every fact cites the file and lines that show it, verifies the model with Keel, and reports the verdict, the evidence and the questions that decide it. Use when asked whether a service can lose, duplicate or reorder events, to audit an outbox, relay, CDC or dual-write implementation, or to check a codebase with Keel.
---

# Model a codebase for Keel

Keel checks a design against crashes, lost acknowledgements, client retries and
rollbacks by exploring every interleaving of a small model. It knows only what the model
says. This skill builds the model from the code, one fact at a time, and keeps each fact
linked to the lines that show it, so a reviewer can check the model instead of trusting
it.

Tools: Keel's MCP tools (`keel_schema`, `keel_verify`, `keel_unknowns`, `keel_repair`,
`keel_migrate`), served by `keel mcp`. Without them, use the CLI (last section).

## Output

- `<flow>.problem.json`: where the decision may be committed, the capabilities, the
  requirements, the failures, and the evidence for the problem's facts.
- `<flow>.design.json`: the current design (authority, steps, workers, deduplication) and
  the evidence for each of its facts.
- A report shaped like [references/report-template.md](references/report-template.md).

Save the files where the user says; by default in a `keel/` folder at the root of the
repository being modeled. Do not commit them unless asked.

## Rules

1. Model what the code does, not what it should do or what its comments say. Never add a
   worker, a flag or deduplication to improve the verdict.
2. Every fact of the design cites evidence you read yourself: `source` (a path from the
   repository root), `line` and `end_line`, a short `quote` copied exactly, and a `note`
   saying why it supports the fact. Never cite a file you did not open; never guess a
   line number.
3. Start every capability at `unknown`. Declare `yes` or `no` only with evidence (code,
   configuration, the vendor's documentation for the version in use), and cite it. A
   framework's reputation is not evidence.
4. Keep Keel's default failures (every fault possible, one crash). Turn a fault off only
   with evidence that it cannot happen, and cite it.
5. Name facts as `keel_schema` part `evidence` lists them: `design.authority`,
   `design.steps[i]`, `design.workers[i]` and `design.dedup` (indexes from 0), then
   `capability.<name>`, `failures.<name>`, `requirements.<name>`, `allowed_authorities`.
6. When the code holds two paths for one flow (two publishers, an old relay beside a new
   one), model the one the user names, or ask; list the other in the report.
7. Keel's vocabulary is closed. When the code does something no step, worker or
   deduplication mode expresses, model the closest conservative choice and say so under
   "Outside the model" in the report. Never force a fit silently.
8. Never copy a secret, a credential or personal data into a quote: cite the lines and
   describe them in the note.

## Procedure

### 1. Learn the vocabulary

Call `keel_schema` once and read the parts `protocol` (steps, workers, deduplication and
what each needs), `problem` (capabilities, requirements, failures and their defaults) and
`evidence`. The tables below summarize them; the schema is authoritative.

### 2. Choose one flow

A flow is one business operation that commits a decision and makes it visible to another
party: an order confirmed and an event published, a job recorded and a file dropped for a
partner. If the user did not name one, list the candidates you find (entry point, what it
commits, what it publishes) and ask which to model. One design per flow.

### 3. Map the flow

Follow the operation from its entry point to the consumer's effect.
[references/code-signs.md](references/code-signs.md) lists what to search for in common
stacks. Write down the file and lines of each finding:

- **Commit point**: the transaction (or broker append, or journal append) that makes the
  decision authoritative; what it writes (the business effect, an outbox row, change
  history); whether the business rule is checked inside it or only read before it.
- **Request path**: every other step the handler runs, in order, and which ones reach a
  broker, a partner or a file share.
- **Recovery**: outbox tables and the jobs that read them; when a relay marks a row sent
  (after the send is acknowledged, or before); jobs that purge rows, and whether they
  purge sent rows only; change data capture.
- **Consumer**: how it applies the effect; how it recognizes a copy it already applied;
  whether that record and the effect commit together; whether every copy of an event
  carries the same identity.
- **Retries and order**: client retries with the same operation id; redelivery; whether
  one aggregate's events must be applied in order, and what keeps them in order.

Stop when every hop from the commit to the consumer's effect is accounted for. A hop you
could not find is a question, not an assumption.

### 4. Translate

Code to design (check the exact fields in `keel_schema`):

| In the code | In the design |
|---|---|
| The rule is read, then a separate transaction writes | `read_check`, then `db_commit` with `check: false` |
| One transaction checks the rule and writes the effect | `db_commit` with `check: true`, `effect: true` |
| ... and inserts an outbox row in the same transaction | ... and `outbox: true` |
| A connector reads the database's change log (CDC) | `history: true` and worker `history_relay` |
| The handler sends to a broker, a partner or a file share, with no durable record of the send | `publish` |
| A job sends unsent outbox rows and marks each sent once the send is acknowledged | worker `outbox_relay` (`ordered`, `positional` as the schema describes) |
| A job deletes outbox rows | worker `outbox_cleanup`, `require_sent: true` only if it deletes sent rows only |
| The consumer records the event's id and applies the effect in one transaction | `dedup: "atomic"` |
| Any other duplicate check, or none | `dedup: "none"` |

Cases the vocabulary does not express (rule 7):

- A relay that marks a row sent before the send is acknowledged: model `outbox_relay`
  and report that a crash between the mark and the send loses the event.
- A relay that gives each attempt a new identity (a new message id, a new file name):
  deduplication by id cannot recognize the copies, so model `dedup: "none"`.
- Deduplication that replaces by key or reads past a watermark: model `dedup: "none"`.
- A file written to a share and picked up on a schedule: the write is a publication, the
  pickup a consumer without acknowledgement.

The problem:

- `allowed_authorities`: the design's authority; add another only if the team would accept
  moving the commit point there (it widens what `keel_repair` may propose).
- `capabilities`: rule 3. `atomic_local_transaction` is shown by the transaction that
  wraps the commit step's writes; `atomic_deduplication` by the consumer's transaction.
- `requirements`: start from the five required ones (`db_first_visibility`,
  `at_most_once_effect`, `eventual_publication`, `eventual_materialization`,
  `eventual_consumer_effect`); add `per_key_order` when the consumer depends on the order
  of one aggregate's events. Say in the report which ones you chose and why: the choice
  belongs to the user.
- `domain`: two operations competing for one stock (`"stock": 100, "quantities": [60,
  60]`), the smallest workload that exercises the rule.
- `failures`: rule 4. `limits`: the defaults.

Each design fact gets an `evidence` entry, for example:

```json
"evidence": {
  "design.steps[0]": [{
    "source": "src/orders/place_order.rs", "line": 42, "end_line": 57,
    "quote": "insert_order(&tx, &order)?; insert_outbox(&tx, &event)?; tx.commit()?;",
    "note": "the order and its outbox row commit in one transaction"
  }]
}
```

### 5. Verify

Call `keel_verify` with the problem and the design (inline, or as files), traces on. Fix
input errors as the message says. Then read:

- `verdict`, and `violated`: each violated property with its counterexample.
- `unknown_capabilities`: what a CONDITIONAL verdict waits on.
- `evidence.unsupported`: the claims without evidence. For each, find evidence and cite
  it, or withdraw the claim (a capability back to `unknown`; a design element you cannot
  confirm becomes a question for step 6). Verify again after each change.

### 6. Find the decisive questions

Call `keel_unknowns` with the facts you could not settle: `design.dedup` when the
consumer's deduplication is unclear, `failures.<name>` for each fault you could neither
confirm nor rule out, `capability.<name>` for capabilities left unknown (Keel adds those
the design needs). Its `decision` tree orders the questions to ask, with the verdict each
answer leads to; `decisive` lists the facts that can change the verdict, and
`not_worth_asking` those that never do.

### 7. When the design is not verified

Optionally call `keel_repair` for the smallest changes that make the design admissible,
then `keel_migrate` for an order in which no step breaks what held before. Present them
as options; the decision belongs to the team.

### 8. Report

Fill [references/report-template.md](references/report-template.md). A VERIFIED verdict
holds for the model, and the model holds as far as its evidence: say both.

## Without the MCP tools

```bash
keel scenario db-first > keel/flow.problem.json   # a template: set every capability to unknown
keel verify --problem keel/flow.problem.json --protocol-file keel/flow.design.json
keel unknowns --problem keel/flow.problem.json --protocol-file keel/flow.design.json \
    --unknown design.dedup --unknown failures.lost_acks
keel repair --problem keel/flow.problem.json --protocol-file keel/flow.design.json
```

`keel verify` prints the evidence after the properties; add `--json` for the full result.
The protocol schema is the one `keel_schema` describes; `keel catalog` lists reference
designs.
