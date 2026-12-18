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

Tools: Keel's MCP tools (`keel_schema`, `keel_verify`, `keel_unknowns`, `keel_ablate`,
`keel_repair`, `keel_migrate`), served by `keel mcp`. Without them, use the CLI (last section).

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
   conservative choice rather than something you observed (a consumer outside the code
   gets `dedup: "none"` and `acks_failures: true`, say), write "conservative choice, not
   observed" in the note.
3. Start every capability at `unknown`. Declare `yes` or `no` only with evidence (code,
   configuration, the vendor's documentation for the version in use), and cite it. A
   framework's reputation is not evidence. When you cannot open the documentation, cite
   the code that relies on the behavior and the version in use (from the project file),
   and say in the note that the documentation was not consulted.
4. Keep Keel's default failures (every fault possible, one crash). Turn a fault off only
   with evidence that it cannot happen, and cite it. Never turn `lost_acks` off because a
   transport has no acknowledgement: in Keel it also stands for a send that succeeds
   without its sender recording it (step 4, "Sends and their records").
   Leave `assumes` empty at first: every exclusion a primitive makes (a replayed commit
   does nothing, a relay marks only the rows it sent, one consumer...) is a hypothesis
   that Keel drops unless the problem asserts it, taking the worst case or answering
   UNKNOWN. Assert a hypothesis only with evidence that the code or the infrastructure
   guarantees it, and cite it as `assumes.<name>` (`keel_schema` part `problem` lists
   them, with what Keel does without each). When the code or the documentation shows a
   hypothesis false, cite that in `contradicted_by` (`{"<name>": [evidence items]}`)
   instead. `keel_verify`'s verdict counts only cited sources: a property that rests on a
   hypothesis without one is CONDITIONAL, and one that rests on a contradicted hypothesis
   is REJECTED.
   When the library documents a loss on purpose (it gives up after N retries, deletes
   failed records after a delay, sends without confirmation by default), model the
   behavior as the code has it, and declare it in the problem's `exceptions` for the
   property it breaks (`{"property": "LIV-01", "behavior": "relay_gives_up", "sources":
   [the documentation]}`). Keel then checks that property without the behavior, so a
   known cause does not hide a new one. Never declare an exception the documentation
   does not state: one without a source leaves the property CONDITIONAL. Only a loss can
   be excepted, never a recovery mechanism (a retry, a redelivery, a deduplication):
   Keel refuses it. Report the exceptions applied with the verdict, and for a liveness
   counterexample the `until` line: what ends the situation in the real system.
   The worst case applies to the components the code describes, never to actors it does
   not: a producer, a client, a second consumer or an operator that the code and the
   case leave out are not modeled with worst-case behavior. Model only what is described;
   declare what an undescribed actor could do, if it matters, in `outside_model` with the
   properties it touches. A step or worker the code does not show stays out of the
   design (an append the case never describes is not a `journal` or `append` step).
5. Name facts as `keel_schema` part `evidence` lists them: `design.authority`,
   `design.steps[i]`, `design.workers[i]`, `design.dedup` and `design.acks_failures`
   (indexes from 0), then
   `capability.<name>`, `failures.<name>`, `requirements.<name>`, `assumes.<name>`,
   `allowed_authorities`, and `design.outside_model[i]` for a mechanism outside the model.
   A design without workers has the fact `design.workers`: cite what shows that nothing
   else does the work, such as no job reading the outbox. `keel_repair` and
   `keel_migrate` number request-path steps from 1: their "step 2" is `design.steps[1]`.
6. When the code holds two paths for one flow (two publishers, an old relay beside a new
   one), model the one the user names, or ask. If you cannot ask, model the path that
   writes where the consumer reads; if configuration decides, the one the code presents
   as active. Say which and why, make its activation a question, and list the other path
   in the report.
7. Keel's vocabulary is closed. When the code does something no step, worker or
   deduplication mode expresses, use a primitive only if its traces include every trace
   of the code (a weaker variant, or a hypothesis left out). Otherwise declare the
   mechanism in the design's `outside_model`, with the properties it can affect: Keel
   answers UNKNOWN for them instead of a verdict that passes on an approximation. List
   it under "Outside the model" in the report. Never force a fit.
8. Never copy a secret, a credential or personal data into a quote: cite the lines and
   describe them in the note. Personal data also hides in comments of production code,
   such as an incident note that names a customer: when the key line of a range holds it,
   quote another line of the range. In tests and data folders, search for file names
   first and open only what you need: search results show data too.

## Calls

With the MCP tools; give file paths with forward slashes, or pass the documents inline
as `problem` and `protocol`.

| Tool | Arguments |
|---|---|
| `keel_schema` | `{"part": "protocol"}`; parts: `problem`, `protocol`, `evidence`, `properties`, `verdicts`, `candidate_ids`, `workload`, or none for all |
| `keel_verify` | `{"problem_file": "keel/flow.problem.json", "protocol_file": "keel/flow.design.json", "traces": true}` |
| `keel_unknowns` | the same files and `"unknowns": ["design.dedup", "failures.lost_acks"]` |
| `keel_ablate` | the same files |
| `keel_repair` | the same files and `"max_steps"`: the number of steps of the current design, at most 4 (Keel's limit); widen only if nothing is found, VERIFIED or CONDITIONAL (a wider search can take minutes and gigabytes) |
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
- **Failure handling**: what a relay does when a row fails: it retries, undoes what it
  did, releases what the request reserved, or gives up, and on which errors (an outage
  only, or any error, a permanent one included); whether one failing row or step stops
  the whole pass, and what else runs before the relay in the same job; whether the relay
  checks the decision again before it sends.
- **Consumers**: for each one, how it applies the effect; how it recognizes a copy it
  already applied (an operation id, a business key); whether that record and the effect
  commit together; when it acknowledges, including when its handler fails; whether every
  copy of an event carries the same identity. Look for the consumer's code in the
  repository before treating it as outside the code: a service called over HTTP often
  lives next to its caller, and its code settles what it does with a repeat.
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
| The rule is read before the transaction, and the write fails if the row changed since (a version column, a conditional update) | `db_commit` with `check: true`, no `read_check` |
| No rule can refuse the decision (a delivery, a notification, an export) | `db_commit` with `check: false`, no `read_check` |
| A lookup that finds a retried request's earlier record | nothing: it decides how to write, not whether, so it is not a `read_check` |
| ... and the transaction inserts an outbox row | ... and `outbox: true` |
| ... or a business row in a waiting status (`Pending`, `Planned`) that a job later reads | ... and `outbox: true`: that row is the outbox row |
| A connector reads the database's change log (CDC) | `history: true` and worker `history_relay` |
| The handler sends to a broker, a partner or a file share, with no durable record of the send | `publish` |
| The handler writes outbox rows in its transaction and publishes them itself after the commit, and no job reads them again | `outbox: true`, then `publish`, and no worker: nothing recovers an unpublished row, and Keel recognizes a direct dual write |
| The handler writes outbox rows in its transaction, sends its own row by id right after the commit and marks it sent, and a job sends the rows left unsent | `outbox: true`, then `dispatch`, and worker `outbox_relay`: a failed dispatch leaves the row to the job, and the job may send a row the dispatch is sending |
| A job sends unsent outbox rows and marks each sent once the send succeeds | worker `outbox_relay` (`ordered`, `positional` as the schema describes) |
| ... and calls a partner's API itself, with no broker | the same worker: the partner is the consumer, its response both confirms the send and acknowledges the effect, and the job's next pass is the redelivery |
| ... and marks a row sent without waiting for the broker's confirmation | ... and `unconfirmed: true` |
| ... and stops retrying a row after a few failures, marking it failed | ... and `gives_up: true` |
| ... and its query leaves out rows older than an age (a `MaxAge`, a `WHERE created > now() - ...`) | ... and `skips_aged: true`; if the age is documented as long enough not to matter, except `relay_skips_aged` on LIV-01 with that source |
| A job deletes outbox rows | worker `outbox_cleanup`, `require_sent: true` only if it deletes sent rows only |
| A failure inside the transaction is caught and the handler returns normally, so the transaction commits what was written before it | `db_commit` with `swallows_errors: true` |
| The consumer records the event's id, or finds its earlier record by a business key every copy carries, and applies the effect in the same transaction (a unique index on the key counts) | `dedup: "atomic"`; name the key in the note |
| Any other duplicate check, or none | `dedup: "none"` |
| The consumer acknowledges a delivery even when its handler fails (after a catch-all, in a `finally`) | `acks_failures: true` |

`unconfirmed`, `gives_up`, `swallows_errors` and `acks_failures` describe code weaker
than the primitive it imitates. Keel never proposes them; each loses work through a
failure the problem already models (a broker outage for the relay, a rollback for the
commit and the consumer), and the report's assumptions say how. Cite the lines that show
the weakness, such as the catch-all or the missing confirmation. `skips_aged` is never
proposed either, but it needs no failure: a pending row may age out at any moment, so it
loses work by itself (`relay_skips_aged`), and the age-out also ends a stopped batch.

**Several consumers.** A design has one `dedup`. When the flow's events reach several
consumers, model the weakest deduplication among those whose effect matters, and say in
the report which consumer the design stands for.

**Sends and their records.** Keel's relay sends a row and marks it sent in one step, and
its consumer applies the effect and acknowledges in one step. Two faults separate a send
from its record: a crash in between, counted in `failures.max_crashes`, and
`failures.lost_acks`, the same without a crash (an acknowledgement lost, a failed write
of the record). Keep `lost_acks: true` whenever the code sends, then records the send in
a separate step (writes a file or publishes, then marks the row; applies the effect, then
acknowledges or removes the file), even when the transport has no acknowledgement, and
cite the two steps as its evidence.

Cases the vocabulary does not express (rule 7):

- A relay that marks a row sent before the send succeeds: model `outbox_relay` with
  `unconfirmed: true` (the row says sent before any confirmation) and leave
  `assumes.relay_loses_only_in_outage` out, so the row can be lost without an outage.
- A relay that marks a range or a batch of rows sent, or keeps a watermark (`id >
  last_seen`) that a late commit can fall behind: model `outbox_relay` and leave
  `assumes.relay_marks_only_sent_rows` out: Keel then lets the marking cover a row
  never sent.
- A relay that gives each attempt a new identity (a new message id, a new file name):
  deduplication by id cannot recognize the copies, so model `dedup: "none"`.
- A consumer, or a sender, that replaces by key (deletes the existing record, then
  creates it again): model `dedup: "none"`. Keel then reports INV-04: say in the findings
  that a repeat redoes the effect rather than adding a second one, unless the replacement
  can leave two (a window between the delete and the create, a lookup that misses a
  fresh record).
- A consumer that reads past a watermark: model `dedup: "none"`, and declare in
  `outside_model` that it can skip a message (affects LIV-03).
- A direct send from the handler that gives up, or does not wait for the broker's
  confirmation: model `publish`, which already loses the event when the broker fails,
  and say so.
- A history or journal relay that gives up or does not wait for confirmation: only
  `outbox_relay` has `gives_up` and `unconfirmed`. Model the relay and declare the
  give-up in `outside_model` (affects INV-03, LIV-01, LIV-03).
- A file written to a share and picked up on a schedule: the write is a publication, the
  pickup a consumer without acknowledgement, which reads the file again while it stays in
  place (keep `lost_acks`). Ask whether the consumer removes the file, and whether before
  or after loading it.
- One send that reaches several targets in turn (a job that calls a payment provider,
  then a shipping partner), stopped at the first failure: Keel models one send to one
  consumer. Model the weakest target ("Several consumers"), leave
  `assumes.single_instance(consumer)` out, and declare in `outside_model` that the work
  can be left half done (affects LIV-03).
- Several instances of any component (two relays, a projector during a rebalance, a
  paused instance that resumes after losing ownership, competing consumers, a request
  handled twice at once): Keel runs one instance of each. Leave
  `assumes.single_instance(<component>)` out, so what several instances could break is
  UNKNOWN; cite a source for it only when the code shows that one instance at a time
  works on a record (a lock, a lease checked on every write, a conditional update in the
  same transaction that fences the others). Components: `handler`, `outbox_relay`,
  `outbox_cleanup`, `projector`, `log_expiry`, `history_relay`, `history_expiry`,
  `resolver`, `journal_projector`, `journal_relay`, `journal_expiry`, `consumer`.
- A failed attempt that undoes what it did (a compensation): Keel has no compensation.
  Declare it in `outside_model` with the properties it touches. Report what it undoes, what it cannot (an effect whose identity the sender never
  received), and what is left when the compensation itself fails, swallows its errors or
  never runs (a crash).
- A compensation triggered by an error from the final write, which may have committed
  anyway: report that it can undo an effect the database records as done.
- A relay that gives up and then revokes the decision (releases what the request
  reserved): model `gives_up`, and declare the revocation in `outside_model` (affects
  INV-07).
- A relay that gives up on any error, a permanent one included (a poison row): leave
  `assumes.relay_loses_only_in_outage` out; Keel then gives up without an outage.
- A component whose pass reads a batch of records and processes it in one go (a retry
  job that fetches its waiting rows, a consumer that takes a batch of messages): name it
  in the design's `batched`, citing the read in `design.batched`. Two hypotheses say what
  one failing record does to the pass; source each on its own part of the code:
  - `batch_read_isolated`: a record that cannot be read does not fail the read of its
    batch. Without it, one unreadable record stops the whole pass, and no record of the
    batch advances. Cite the read loop: assert it when the loop catches a record it
    cannot read (deserialize, map) and goes on; cite in `contradicted_by` the loop where
    one bad record throws out of the read, and the handler that swallows it.
  - `batch_process_isolated`: an item whose processing fails (its send, its apply) does
    not stop the items after it. Without it, one item that fails every time holds the
    items the pass reaches after it (any of them may sort after it). Cite the per-item
    catch: assert it when a `try` around each item's send or apply sets the item aside and
    the loop goes on; cite in `contradicted_by` the `break` or rethrow that ends the pass
    at the failing item.

  `batch_items_isolated`, the single name both replace, is refused.
- An outbox commit, or a consumer with dedup, keyed by a message id: `message_ids_unique`
  says two distinct messages never share an id, or a write whose id is already there
  fails its transaction. Without it, an outbox row whose id another row still holds is
  not written while the commit keeps its effect (an `ON CONFLICT DO NOTHING`, a store that
  drops a duplicate in silence), and a copy whose id another message already recorded is
  acknowledged as a duplicate without its effect. The id that matters is the key of the
  row the relay or the consumer reads; an id that keys no such row does not count. Source
  it where that key is made: a generator in the library (a Snowflake id, a sequential
  GUID) or a key the database assigns is the source. For an outbox row keyed by an id the
  application can pass in (a request's own `Id`, a message id it may set), the second half
  is the only source: a primary or unique key on it, written by a plain insert in the
  caller's transaction whose failure reaches the caller. On the consumer side that does not
  help: a dedup insert that fails on a repeated id is the collision itself, so only
  distinct ids count. Otherwise assert it without a source, and the
  properties it affects stay conditional on it. A test that shows
  what a collision does is not evidence that one happens: cite it in a note, not in
  `contradicted_by`.
- A relay whose pass waits behind other work in the same job: leave
  `assumes.fair_progress` out, so no liveness property is VERIFIED, and report the
  head-of-line blocking.
- Two relay instances that can take the same row (a read without a lock or a conditional
  claim): leave `assumes.single_instance(outbox_relay)` out, cite the unlocked read in
  `contradicted_by` when the code shows several instances, and report the duplicate
  send.

The problem:

- `allowed_authorities`: the design's authority; add another only if the team would accept
  moving the commit point there (it widens what `keel_repair` may propose).
- `capabilities`: rule 3. `atomic_local_transaction` is shown by the transaction that
  wraps the commit step's writes; `atomic_deduplication` by the consumer's transaction.
- `requirements`: start from the five required ones (`db_first_visibility`,
  `at_most_once_effect`, `eventual_publication`, `eventual_materialization`,
  `eventual_consumer_effect`); add `per_key_order` when the consumer depends on the order
  of one aggregate's events. Add `broker_holds_confirmed` (INV-14) when the publication path
  is modeled without its consumer: it asks whether a message the broker confirmed survives
  until it is consumed, so cite the message's delivery mode and the queue's durability
  under `assumes.broker_keeps_accepted`, or under `contradicted_by` when the defaults are
  transient. Say in the report which ones you chose and why: the choice
  belongs to the user. Evidence on a requirement is welcome as context, such as an
  incident a comment records.
- `domain`: when a rule can refuse the decision (a stock, a balance, a limit), two
  operations competing for it (`"stock": 100, "quantities": [60, 60]`). A unique resource
  the request reserves (a seat, a username) is a stock of one:
  `"stock": 1, "quantities": [1, 1]`. When nothing can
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

- `verdict`: it comes from the hypothesis ablation. A property that holds with every
  hypothesis is VERIFIED only when each hypothesis it may need (its `premises`) has a
  source, CONDITIONAL while one has none (`conditional` lists them per property), and
  REJECTED when the sources contradict one it needs. `worst_case` is the verdict with
  every hypothesis withdrawn: information, not the verdict. Each premise without a source
  is a question: find the source, cite what contradicts it, or ask (step 6).
- `violated`: each violated property with its counterexample. Check that
  the counterexample goes through behavior the code shows. Counterexamples speak of a
  broker and redelivery: when a job calls a partner directly, the partner's response is
  the acknowledgement and the job's next pass is the redelivery. When the code proves
  another route to the same violation, one that avoids an unknown (a partner's
  acknowledgement, say) or needs fewer faults (no crash at all), describe it in the
  findings.
- The properties Keel reports VERIFIED, each with `depends_on`: its sourced premises, the
  capabilities and the faults turned off it holds under. Check each source against the
  code; a source that does not show the hypothesis comes out of `evidence`. Each needed
  premise comes with the trace it excludes (`keel_ablate` prints them all, and `joint` the
  traces that need two hypotheses withdrawn together). Look for those traces in the code
  first.
- When a verdict could depend on the amounts (a check that refuses below a threshold),
  set `domain.stock_max` so the stock covers each regime: a replayed debit is refused
  below twice its amount and applied twice above it.
- `unknown`: the properties that hold in the model but rest on a hypothesis Keel cannot
  model, or on a mechanism declared `outside_model`. Report each as unproven, with what
  would settle it.
- `unknown_capabilities`: what a CONDITIONAL verdict waits on.
- `assumptions`: the model's bounds and, for each hypothesis that concerns the design,
  whether it is asserted or what Keel does without it. Compare each with the code; a gap
  goes under "Outside the model".
- `evidence.unsupported`: the claims without evidence. For each, find evidence and cite
  it, or withdraw the claim (a capability back to `unknown`; a design element you cannot
  confirm becomes a question for step 6). Verify again after each change.

### 6. Find the decisive questions

Call `keel_unknowns` with the facts you could not settle: `design.dedup` when the
consumer's deduplication is unclear, `design.acks_failures` when nothing shows whether
it acknowledges a delivery whose handler failed (a consumer outside the code, typically),
`failures.<name>` for each fault that depends on something outside the code (whether
clients retry, say), `assumes.<name>` for each hypothesis nothing settles,
`capability.<name>` for the capabilities left unknown that the
design or a likely repair needs (Keel adds those the design needs). Its `decision` tree
orders the questions to ask, with the verdict each answer leads to; `decisive` lists the
facts that can change the verdict, and `not_worth_asking` those that never do. A fact the
code settles is not a question: leave it out and say why.

When `outcome` is `never_verified`, no answer saves the current design: say so under
"Questions that decide the verdict", then call `keel_unknowns` on the repair that
`keel_repair` proposes (step 7) and give the questions that decide it.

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
even when `keel_unknowns` found them not worth asking for the current design. When the
design's `dedup` stands for several consumers, check each repair consumer by consumer: an
effect that lives partly at a third party cannot share a transaction with a record.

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
