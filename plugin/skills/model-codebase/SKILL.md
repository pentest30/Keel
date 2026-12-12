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
   repository root), `line` and `end_line`, a short `quote` copied exactly (for a range,
   its key line), and a `note` in the user's language saying why it supports the fact.
   Never cite a file you did not open; never guess a line number. When a value is the
   conservative choice rather than something you observed (the consumer is outside the
   code, say), write "conservative choice, not observed" in the note.
3. Start every capability at `unknown`. Declare `yes` or `no` only with evidence (code,
   configuration, the vendor's documentation for the version in use), and cite it. A
   framework's reputation is not evidence. When you cannot open the documentation, cite
   the code that relies on the behavior and the version in use (from the project file),
   and say in the note that the documentation was not consulted.
4. Keep Keel's default failures (every fault possible, one crash). Turn a fault off only
   with evidence that it cannot happen, and cite it. Never turn `lost_acks` off because a
   transport has no acknowledgement: in Keel it also stands for a send that succeeds
   without its sender recording it (step 4, "Sends and their records").
5. Name facts as `keel_schema` part `evidence` lists them: `design.authority`,
   `design.steps[i]`, `design.workers[i]` and `design.dedup` (indexes from 0), then
   `capability.<name>`, `failures.<name>`, `requirements.<name>`, `allowed_authorities`.
   A design without workers has the fact `design.workers`: cite what shows that nothing
   else does the work, such as no job reading the outbox. `keel_repair` and
   `keel_migrate` number request-path steps from 1: their "step 2" is `design.steps[1]`.
6. When the code holds two paths for one flow (two publishers, an old relay beside a new
   one), model the one the user names, or ask. If you cannot ask, model the path that
   writes where the consumer reads; if configuration decides, the one the code presents
   as active. Say which and why, make its activation a question, and list the other path
   in the report.
7. Keel's vocabulary is closed. When the code does something no step, worker or
   deduplication mode expresses, model the closest conservative choice and say so under
   "Outside the model" in the report. Never force a fit silently.
8. Never copy a secret, a credential or personal data into a quote: cite the lines and
   describe them in the note. In tests and data folders, search for file names first and
   open only what you need: search results show data too.

## Calls

With the MCP tools; give file paths with forward slashes, or pass the documents inline
as `problem` and `protocol`.

| Tool | Arguments |
|---|---|
| `keel_schema` | `{"part": "protocol"}`; parts: `problem`, `protocol`, `evidence`, `properties`, `verdicts`, `candidate_ids`, `workload`, or none for all |
| `keel_verify` | `{"problem_file": "keel/flow.problem.json", "protocol_file": "keel/flow.design.json", "traces": true}` |
| `keel_unknowns` | the same files and `"unknowns": ["design.dedup", "failures.lost_acks"]` |
| `keel_repair` | the same files and `"max_steps"`: the number of steps of the current design, at most 4 (Keel's limit); widen only if nothing is found (a wider search can take minutes and gigabytes) |
| `keel_migrate` | the same files and the chosen repair as `"target"` (its protocol JSON), so the repair is not searched again |

## Procedure

### 1. Learn the vocabulary

Call `keel_schema` for the parts `protocol` (steps, workers, deduplication and what each
needs), `problem` (capabilities, requirements, failures and their defaults) and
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
  history); whether a business rule is checked inside it, only read before it, or absent.
- **Request path**: every other step the handler runs, in order, and which ones reach a
  broker, a partner or a file share.
- **Recovery**: outbox tables and the jobs that read them; when a relay marks a row sent
  (after the send succeeds, or before); jobs that purge rows, and whether they purge sent
  rows only; change data capture.
- **Consumers**: for each one, how it applies the effect; how it recognizes a copy it
  already applied; whether that record and the effect commit together; when it
  acknowledges, including when its handler fails; whether every copy of an event carries
  the same identity.
- **Retries and order**: client retries with the same operation id; redelivery; whether
  one aggregate's events must be applied in order, and what keeps them in order.
- **Preconditions**: what must hold for the flow to run at all, such as a job registered
  by configuration or the folder a consumer reads. Keel assumes them; each one you cannot
  confirm is a question for the report.

Stop when every hop from the commit to the consumer's effect is accounted for. A hop you
could not find is a question, not an assumption.

### 4. Translate

Code to design (check the exact fields in `keel_schema`):

| In the code | In the design |
|---|---|
| The rule is read, then a separate transaction writes | `read_check`, then `db_commit` with `check: false` |
| One transaction checks the rule and writes the effect | `db_commit` with `check: true`, `effect: true` |
| No rule can refuse the decision (a delivery, a notification, an export) | `db_commit` with `check: false`, no `read_check` |
| A lookup that finds a retried request's earlier record | nothing: it decides how to write, not whether, so it is not a `read_check` |
| ... and the transaction inserts an outbox row | ... and `outbox: true` |
| A connector reads the database's change log (CDC) | `history: true` and worker `history_relay` |
| The handler sends to a broker, a partner or a file share, with no durable record of the send | `publish` |
| The handler writes outbox rows in its transaction and publishes them itself after the commit, and no job reads them again | `outbox: true`, then `publish`, and no worker: nothing recovers an unpublished row, and Keel recognizes a direct dual write |
| A job sends unsent outbox rows and marks each sent once the send succeeds | worker `outbox_relay` (`ordered`, `positional` as the schema describes) |
| A job deletes outbox rows | worker `outbox_cleanup`, `require_sent: true` only if it deletes sent rows only |
| The consumer records the event's id and applies the effect in one transaction | `dedup: "atomic"` |
| Any other duplicate check, or none | `dedup: "none"` |

**Several consumers.** A design has one `dedup`. When the flow's events reach several
consumers, model the weakest deduplication among those whose effect matters, and say in
the report which consumer the design stands for.

**Sends and their records.** Keel's relay sends a row and marks it sent in one step, and
its consumer applies the effect and acknowledges in one step: a crash alone never
separates them. The window between a send and its record exists in Keel only as
`failures.lost_acks`. Keep `lost_acks: true` whenever the code sends, then records the
send in a separate step (writes a file or publishes, then marks the row; applies the
effect, then acknowledges or removes the file), even when the transport has no
acknowledgement, and cite the two steps as its evidence.

Cases the vocabulary does not express (rule 7):

- A relay that marks a row sent before the send succeeds: model `outbox_relay` and report
  that a crash between the mark and the send loses the event.
- A relay that gives each attempt a new identity (a new message id, a new file name):
  deduplication by id cannot recognize the copies, so model `dedup: "none"`.
- Deduplication that replaces by key or reads past a watermark: model `dedup: "none"`.
- A sender that gives up: bounded retries, then the row marked failed and never sent
  again. Keel assumes that a failure never lasts forever, so its sends eventually
  succeed: model the send as written, and report that the code loses the event without
  any crash.
- A consumer that acknowledges even when its handler fails (an acknowledgement after a
  catch-all, or in a `finally`): model it as Keel's consumer, and report that a failed
  effect is lost.
- A handler that catches an exception and returns normally inside the transaction: what
  it wrote before the exception commits, such as an outbox row without its effect. Keel
  commits the effect and the outbox row together: report it.
- A send that does not wait for the broker's confirmation: a message the broker drops
  counts as sent. Report it.
- A file written to a share and picked up on a schedule: the write is a publication, the
  pickup a consumer without acknowledgement, which reads the file again while it stays in
  place (keep `lost_acks`). Ask whether the consumer removes the file, and whether before
  or after loading it.

The problem:

- `allowed_authorities`: the design's authority; add another only if the team would accept
  moving the commit point there (it widens what `keel_repair` may propose).
- `capabilities`: rule 3. `atomic_local_transaction` is shown by the transaction that
  wraps the commit step's writes; `atomic_deduplication` by the consumer's transaction.
- `requirements`: start from the five required ones (`db_first_visibility`,
  `at_most_once_effect`, `eventual_publication`, `eventual_materialization`,
  `eventual_consumer_effect`); add `per_key_order` when the consumer depends on the order
  of one aggregate's events. Say in the report which ones you chose and why: the choice
  belongs to the user. Evidence on a requirement is welcome as context, such as an
  incident a comment records.
- `domain`: when a rule can refuse the decision (a stock, a balance, a limit), two
  operations competing for it (`"stock": 100, "quantities": [60, 60]`). When nothing can
  refuse it, a domain whose capacity never binds (`"stock": 2, "quantities": [1, 1]`):
  otherwise INV-08 reports a capacity violation that does not exist.
- `failures`: rule 4 and "Sends and their records". `limits`: the defaults.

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

Call `keel_verify` with the problem and the design, traces on. Fix input errors as the
message says. Then read:

- `verdict`, and `violated`: each violated property with its counterexample. Check that
  the counterexample goes through behavior the code shows. When the code proves another
  route to the same violation, one that avoids an unknown (a partner's acknowledgement,
  say) or needs fewer faults (no crash at all), describe it in the findings.
- `unknown_capabilities`: what a CONDITIONAL verdict waits on.
- `assumptions`: the model's fixed choices, such as "a retried commit is a no-op".
  Compare each with the code; a gap goes under "Outside the model".
- `evidence.unsupported`: the claims without evidence. For each, find evidence and cite
  it, or withdraw the claim (a capability back to `unknown`; a design element you cannot
  confirm becomes a question for step 6). Verify again after each change.

### 6. Find the decisive questions

Call `keel_unknowns` with the facts you could not settle: `design.dedup` when the
consumer's deduplication is unclear, `failures.<name>` for each fault you could neither
confirm nor rule out, `capability.<name>` for the capabilities left unknown that the
design or a likely repair needs (Keel adds those the design needs). Its `decision` tree orders the questions to ask, with the verdict each
answer leads to; `decisive` lists the facts that can change the verdict, and
`not_worth_asking` those that never do. A fact the code settles is not a question: leave
it out and say why.

Keel's questions assume that every copy of an event carries its operation's identity.
Before asking one, translate it into the domain's terms and check it against what step 3
found: when each attempt gets a new identity (a new file name, a new message id), "does
the consumer record the operation id?" becomes "does the consumer record an identity that
every copy shares?".

### 7. When the design is not verified

Call `keel_repair` bounded as in "Calls", then `keel_migrate` with the chosen repair as
its target. Translate each repair like the questions: Keel's "dedup none -> atomic"
assumes that copies share an identity; when they do not, the repair also needs a stable
identity on the sending side. A CONDITIONAL repair waits on capabilities: ask about them,
even when `keel_unknowns` found them not worth asking for the current design.

`keel_migrate` verifies each intermediate design as if deployed on an empty system (its
`scope` says so). Ask which durable records exist today, such as unsent or failed outbox
rows, and what the first new step would do with them. Present the repairs as options;
the decision belongs to the team.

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
# keel repair searches up to the problem's "limits": {"max_steps": n}: set n to the
# number of steps of the design first (at most 4)
```

`keel verify` prints the evidence after the properties; add `--json` for the full result
and `--assumptions` for the model's fixed choices. The protocol schema is the one
`keel_schema` describes; `keel catalog` lists reference designs.
