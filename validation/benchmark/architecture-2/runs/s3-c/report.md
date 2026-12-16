# Architecture review, series 3: Keel-checked verdicts

**Method.** I followed the `model-codebase` skill and used the case text as the only evidence. Every design fact cites a line of `cases.md`. For each case I encoded the design as a Keel problem and design, ran `keel_verify` with traces, then `keel_unknowns`, then `keel_repair` or `keel_migrate`. I verified every alternative with `keel_verify` before proposing it.

**Model scope.** Keel version keel-core/0.2.0 model/2. Each model has 2 concurrent operations and at most 1 crash. The faults are lost acks, DB rollback, broker outage and client retries with stable operation ids, and Keel assumes fairness.

**What Keel does not model.** It has no clock and no timeouts. It treats a process pause only as an arbitrary delay between steps. It has no sequence-number or isolation semantics. Where a case depends on those, I say so and reason by hand.

**Files.** All files are in `/home/claude/archbench2/runs/s3-c/work/`:
- `gen.py` builds every problem and design file.
- The models are `c3X*.problem.json` and `c3X*.design.json`.
- The results are `v*.json` (verify), `u*.json` (unknowns), `r*.json` (repair) and `m34*.json` (migrate).

**A gap found in every case.** No case says when its consumer acknowledges. Keel flags `design.acks_failures` as a claim without evidence. I assumed each consumer acknowledges only after its transaction commits. `keel_unknowns` shows this assumption is decisive for 3.3, for the 3.4 repair and for the 3.5 alternative.

---

## Case 3.1: batched outbox relay

### 1. Verdicts
| Req | Verdict |
|---|---|
| R1 no lost event | **Violated** |
| R2 no ghost event | Holds. The relay only sees committed rows. |
| R3 at most once | Holds. The consumer's deduplication is atomic and keeps ids forever, so a batch re-sent after a crash before the UPDATE is discarded. |
| R4 eventually applied | **Violated**, as a consequence of R1. |

### 2. Decisive condition
Whether an outbox row can **commit with an id lower than the batch's largest id after the relay's SELECT**. A sequence value is taken at insert time, not at commit time. Concurrent transactions therefore commit out of id order, and the case says many run concurrently. R1 would hold only if outbox inserts were serialized in commit order.

### 3. Counterexample
1. Transaction A takes id 41; transaction B takes id 42.
2. B commits. The relay's SELECT sees 42 but not 41, which is uncommitted and invisible under READ COMMITTED.
3. The relay publishes 42 and gets the broker's confirmation. A process pause at any point widens this window without bound.
4. A commits.
5. The relay runs `UPDATE … WHERE sent=false AND id <= 42`. Under READ COMMITTED the UPDATE sees row 41, now committed, and marks it sent.
6. Row 41 is never published. After a week it is deleted, so even the evidence of the loss disappears.

### What Keel says
- **Encoded faithfully** (`c31.design.json`), the design is **VERIFIED**. Keel's relay has no notion of range marking, so it cannot see this flaw.
- **Closest conservative encoding** (`c31.approx.design.json`, rule 7): `outbox_relay` with `unconfirmed: true`, because a row is marked sent without a confirmation of its own send. This is **REJECTED** for INV-03, LIV-01 and LIV-03. Keel's trace goes through a broker drop rather than a late commit, but the end state is the same: a row marked sent that was never published.
- `keel_repair` finds as its closest VERIFIED repair the plain confirmed relay, which marks exactly the rows it sent.

### 4. Alternatives
- **A. Mark exactly what was confirmed.** Use `UPDATE outbox SET sent=true WHERE id IN (<ids of the batch>)`, or mark each row as it is confirmed. Keel: **VERIFIED** (`c31.design.json`).
  - Satisfies R1–R4.
  - Late-committing lower ids are simply picked up by the next SELECT.
  - Trade-off: there is no global id-order publication, which this case does not require.
- **B. Log-tailing relay (CDC).** The relay reads the database's committed change log, which is in commit order, and keeps a position. Keel (`c31.cdc.design.json`): **CONDITIONAL** on `committed_change_history`, meaning the database must expose a retained, ordered change log.
  - Satisfies R1–R4 if that holds.
  - Trade-offs: CDC infrastructure is needed, and the retention of the log must outlast relay outages.
- **C. Keep the range UPDATE but make the range safe.** Advance the watermark only to an id below which no transaction is still in flight. Examples: a commit-time sequence taken under a lock, or a "safe horizon" from the database's active-transaction snapshot.
  - Once the watermark is safe, this behaves like A, and Keel verifies that shape.
  - The safe-horizon condition itself is outside Keel.
  - Trade-off: either serialized commits, which cost throughput, or vendor-specific machinery.

### 5. Infeasibility
None. The requirements can all be met.

### 6. Recommendation
Change the relay's UPDATE to mark the batch's own ids (A). Since there is a single relay, deploying it is a restart.

Then reconcile past damage:
- Within the one-week retention, compare outbox rows marked sent against the consumer's recorded operation ids, and re-publish what is missing. The consumer's deduplication makes this safe.
- Rows older than a week are gone, so recovering those needs reconciliation against the business tables.

---

## Case 3.2: inbox in its own transaction

### 1. Verdicts
- R1: holds. The producer is a correct outbox.
- R2: holds.
- R3: holds. Once T1 has committed, every copy is discarded.
- R4: **violated**.

### 2. Decisive conditions
- **Can transaction 2 roll back, or the consumer crash between T1 and T2?** Both are stated faults.
- `keel_unknowns`: `failures.db_rollback` is the only decisive fact (rollback → REJECTED, no rollback → VERIFIED). Lost acks and broker outages are not worth asking about.
- Keel only sees the rollback route. The crash route described below reaches the same violation.

### 3. Counterexample
1. A message arrives.
2. T1 inserts `processed(op_id)` and commits.
3. The consumer crashes, or T2 rolls back.
4. The broker redelivers, because nothing was acknowledged.
5. T1 fails on the unique constraint, so the message is treated as a duplicate and acknowledged.
6. The invoice is never updated.

**Keel** (`c32.design.json`, modeled as atomic deduplication plus `acks_failures: true`, the closest expression of "the duplicate marker commits before the effect"): **REJECTED** for LIV-03, with trace: the outbox delivers, the consumer's handler fails, and the copy is dropped.

`keel_repair` proposes one change: acknowledge a delivery only after its effect is applied.

### 4. Alternatives
- **A. One transaction.** Insert into `processed` and update the invoice in a single transaction, then acknowledge. Keel: **VERIFIED** (`c32.fix.design.json`).
  - Satisfies R1–R4.
  - Trade-off: none of note.
- **B. Deduplication key inside the effect.** Put a unique `op_id` on the invoice line, and insert the line and adjust the total in one transaction. A duplicate fails on the key. There is no separate `processed` table.
  - Same Keel shape as A, **VERIFIED**.
  - Satisfies R1–R4.
  - Trade-off: the schema change makes past effects auditable by operation id.
- **C. Durable inbox plus processor.** The consumer stores the whole message in an inbox table (unique `op_id`) and acknowledges the broker at once. A local processor then applies the effect and marks the inbox row done in one transaction, retrying forever.
  - Keel: at the processor this is atomic deduplication, the same shape, **VERIFIED**.
  - Satisfies R1–R4, provided the processor never gives up.
  - Trade-offs: fast acknowledgements and no dependence on broker redelivery, at the cost of one more table and worker.

### 5. Infeasibility
None.

### 6. Recommendation
Merge T1 into T2 (A).
- Deploy the consumer change alone; the producer side does not change.
- Past losses are `processed` rows whose effect never landed. They can only be detected if the effect records `op_id`, which is a reason to add B's column.

---

## Case 3.3: direct publish with a reconciliation sweeper

### 1. Verdicts for the OrderPlaced → invoice flow
- **R1 holds**, conditionally. The direct publish can be lost, but the order row with `billed=false` acts as the durable outbox row. The sweeper republishes it hourly, forever, until `billed=true`. Conditions:
  - the sweeper runs as described (a single instance, forever);
  - the broker is eventually available.
- **R2 holds.** The publish happens only after the commit.
- **R3 holds.** Billing deduplicates atomically, ids are kept forever, and the republished event carries the same operation id.
- **R4 holds**, under the same conditions as R1.
- **R6 is violated.**

**Keel, OrderPlaced flow** (`c33.design.json`: commit, then direct publish, with the sweeper modeled as the relay): **VERIFIED**.
- `keel_unknowns` says the only decisive fact is whether billing acknowledges a delivery whose handler failed.
- Keel's relay counts a broker acknowledgement as "sent". The real sweeper waits for `billed=true`, an end-to-end acknowledgement, so it also covers that case. In the real design, R4 survives even if billing acknowledged failures.

### 2. Decisive conditions
- The sweeper keeps running.
- The order commit is idempotent on operation id. I assumed this, because the case is silent; without it a client retry creates a second order.
- For R6: **nothing re-sends `OrderBilled`**.

### 3. Counterexample for R6
1. Billing commits the invoice.
2. Billing crashes before publishing `OrderBilled`, or the broker is down at that moment.
3. `billed` stays false.
4. Every hour the sweeper republishes `OrderPlaced`. Billing recognizes a duplicate, acknowledges it and does nothing.
5. Steps 3–4 repeat forever.

**Keel, OrderBilled flow** (`c33b.design.json`: commit, then direct publish, no worker): **REJECTED** for INV-03 and LIV-01, with trace "commit, crash". Keel reads the plain direct publish as a dual write.

### 4. Alternatives, all fixing R6
For these models I turned off at-most-once for `OrderBilled`. Setting `billed=true` is an idempotent overwrite, and R3 is not asked of this flow.
- **A. Billing re-emits `OrderBilled` when it sees a duplicate `OrderPlaced`.** The invoice is the durable record, the sweeper plus billing's duplicate path form the relay, and `billed=true` is the acknowledgement.
  - Keel: **VERIFIED** (`c33b.reemit.none.design.json`).
  - Satisfies R1–R4 and R6, provided the sweeper keeps running and the OrderBilled consumer acknowledges only after its commit (decisive per `keel_unknowns`).
  - Trade-off: worst-case latency is about one hour plus the duration of an outage.
- **B. Transactional outbox in billing for `OrderBilled`.** The invoice, the deduplication record and the outbox row commit in one transaction, and a relay sends them.
  - Keel: **VERIFIED** (`c33b.fix.none.design.json`).
  - Satisfies everything without relying on the sweeper.
  - Trade-off: a new table and relay in billing.
- **C. Outboxes on both sides; retire the sweeper.** The order service gets an outbox for `OrderPlaced` as well. Keel: `c33.outbox.design.json` **VERIFIED**, and billing as in B.
  - Satisfies everything.
  - Trade-off: the most change. It also loses the sweeper's end-to-end check, so keep the sweeper as an alarm only.

### 5. Infeasibility
None.

### 6. Recommendation
Do A. It is a few lines in billing's duplicate path and deploys in billing only; no order-service change is needed. Orders already stuck will heal at the next sweep after deployment.

---

## Case 3.4: broker transaction opened before the database commit

### 1. Verdicts
- **R1: violated.**
- R2: holds. The broker transaction commits only after a successful DB commit.
- R3: holds. The consumer deduplicates atomically and keeps ids forever.
- **R4: violated**, as a consequence of R1.

### 2. Decisive conditions
- Recovery aborts open broker transactions **without checking whether the order committed**.
- Two further points matter for any repair:
  - whether a restarted service can commit a broker transaction opened by its previous incarnation (the case says the transaction belongs to the producer id, so I assumed yes);
  - whether each open transaction can be mapped to its operation id.

### 3. Counterexamples
- **(a)** The DB commit (step 2) succeeds. The service crashes before step 3. On restart, recovery aborts the open transaction, and the order exists with no event.
- **(b)** The DB commit succeeds but its acknowledgement is lost. The service treats this as a failure and aborts the broker transaction, so the event is lost.
- **(c)** The service pauses after step 1 and is replaced by an instance with the same producer id. That instance's recovery aborts the transaction. The paused process resumes and commits the DB, but the broker commit fails, so the event is lost.

**Keel** (`c34.design.json`: stage, then DB commit with check, then release; worker: resolver that discards without evidence): **REJECTED** for INV-03, LIV-01 and LIV-03. Keel's trace is (c): the event is discarded, then the DB commits.

### 4. Alternatives
- **A. Commit-gated recovery** (`keel_repair`'s one-change repair). For each open transaction, recovery looks up the order by operation id:
  - if the order is committed, it commits the broker transaction;
  - otherwise it first writes an ABORT marker in the database, which the order transaction must refuse (a unique `op_id` row), and then aborts.
  - The request path must also abort only after a *definite* rollback, never after an ambiguous commit result.
  - Keel: **VERIFIED** (`c34.fenced.design.json`). `keel_migrate`: a single change, safe.
  - Assumptions: open transactions can be committed after a restart and identified by operation id; consumers acknowledge only after commit (decisive).
  - Trade-offs: one producer id usually allows one open transaction at a time, which serializes requests; broker-specific semantics are involved.
- **B. Transactional outbox.** The order, the stock change and an outbox row commit in one transaction, and a confirmed relay sends them. No broker transaction.
  - Keel: **VERIFIED** (`c34.outbox.design.json`).
  - `keel_migrate` gives a safe order: add the outbox row and relay first, then drop the staging and release, and remove the abort-on-start recovery **last**. Removing it first leaves staged transactions open (LIV-05).
- **C. CDC relay.** Keel: **CONDITIONAL** on `committed_change_history` (`c34.cdc.design.json`).

### 5. Infeasibility
None.

### 6. Recommendation
The smallest change is A: replace the blind abort with a check against the order table plus an abort marker, and stop aborting after ambiguous commits. Deploy the marker table and its check in the order transaction first, then the new recovery.

If the broker cannot commit another incarnation's transaction, A is unavailable; then use B, in the order `keel_migrate` gave.

---

## Case 3.5: consumer-side ordering with a gap timeout

### 1. Verdicts
- R1: holds. The relay is a correct confirmed outbox.
- R2: holds.
- R3: holds. The watermark `last` commits with each effect, and anything at or below `last` is discarded.
- **R4: violated.**
- **R5: violated.**

### 2. Decisive conditions
- **Can a missing event arrive more than one minute after a later one?** Yes, under the stated faults: unbounded pauses, broker outages and relay retries. No finite timeout is safe.
- Not stated, and assumed: held events are not acknowledged before they are applied, or the buffer is durable. Otherwise a consumer crash loses buffered events, which is a second route to violating R4.

### 3. Counterexample
1. Customer C's events 7 and 8 are committed.
2. The relay publishes 8; the publish of 7 is delayed more than a minute by a relay pause or a broker outage.
3. The consumer holds 8. After one minute it gives up, sets `last=7`, applies 8 and sets `last=8`.
4. Event 7 arrives. Since 7 ≤ `last`, it is discarded.
5. Event 7 is never applied, which violates R4. Event 8's effect was applied without its predecessor's, which violates R5.

**Keel.** It cannot express the resequencing buffer or the timeout.
- Current design (`c35.design.json`, unordered relay, `per_key_order` on): **REJECTED** for INV-09, publication out of order. That flaw is the premise the buffer tries to compensate for; the loss above comes from the give-up rule, which I reasoned by hand.
- Ordered relay (`c35.ordered.design.json`, and the positional variant `c35.positional.design.json`): **VERIFIED**.

### 4. Alternatives
- **A. Remove the give-up.** Wait indefinitely for the gap, hold events unacknowledged or in a durable buffer, and alarm on long gaps.
  - Satisfies R1–R5, because R1 guarantees the missing event eventually arrives.
  - Trade-off: head-of-line blocking per customer during outages.
  - Outside Keel; reasoned by hand.
- **B. Order at the source.** An ordered (head-of-line per customer) outbox relay publishing to a broker partitioned by customer. The consumer keeps the `≤ last` check for copies.
  - Keel: **VERIFIED** (`c35.ordered.design.json`).
  - Assumptions: the broker preserves per-partition order through redelivery; the consumer acknowledges only after commit (decisive per `keel_unknowns`).
  - Trade-off: one stuck event blocks that customer's later events.
- **C. Fill the gap instead of skipping it.** On timeout, the consumer fetches the missing sequence number from the producer's retained event store or outbox, and keeps waiting until it gets it.
  - Satisfies R1–R5 if the producer keeps events until they are applied.
  - Trade-offs: a synchronous dependency, and retention bounded by consumer progress.
  - Reasoned by hand; the retention part is Keel's outbox cleanup "after ACK" pattern.

### 5. Infeasibility
R1–R5 are jointly satisfiable, by A, B or C.

What is infeasible is R4 and R5 **together with a bounded application delay** (which is what the one-minute timeout is buying), under unbounded pauses and outages. A design must either wait without bound or give up an event or its order. If the team needs bounded latency, it must relax one of these:
- R5, by making the effect order-insensitive or last-writer-wins by sequence number;
- R4, by accepting skipped events with a compensating reconciliation.

### 6. Recommendation
Remove the timeout-skip (A). Keep `last` and the buffer, do not acknowledge held events until they are applied, and alert on gaps older than a threshold. This is a consumer-only deployment.

Optionally add B later to make gaps rare.

Before deploying A, audit events already discarded as "stale" after a give-up. They can be found by comparing the producer's outbox sequence numbers with each customer's applied history.
