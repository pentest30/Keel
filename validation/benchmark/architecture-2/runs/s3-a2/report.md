# Architecture review, series 3: report

Source: `/home/claude/archbench2/runs/s3-a2/cases.md`. That is the only file I read. Where the text was ambiguous I chose an assumption and say so in the case.

---

## Case 3.1: batched outbox relay

**1. Verdicts**
- R1, no lost event: **violated.**
- R2, no ghost event: **holds.** The relay only reads committed outbox rows, and each row commits atomically with its business change.
- R3, at most once: **holds.** It needs the operation id to be unique per decision, and the consumer's dedup record to commit in the same local transaction as the effect, which the case says it does. The consumer keeps ids forever, so deleting outbox rows after a week does not matter.
- R4, eventually applied: **violated.** A row that was never published can never be applied.

**2. Decisive conditions**
- Sequence ids are taken at insert time, but transactions commit in a different order. A committed row with id N says nothing about rows with ids below N that are still in flight.
- Under READ COMMITTED the final `UPDATE` takes a new snapshot. It therefore sees rows that committed after the `SELECT`.
- `id <= max` is a watermark, and it is only safe if no transaction that holds a smaller id is still open. Nothing guarantees that here. R1 would hold only if commit order matched id order (for example, a single serialized writer), and with "many concurrent transactions" it does not.
- A pause of the relay, or of a business transaction, between taking its id and committing makes the window wider.

**3. Counterexample (R1, R4)**
1. Transaction T1 takes outbox id 102 and stays open, for example in a GC pause.
2. T2 takes id 103 and commits.
3. The relay's `SELECT` returns 101 and 103. Row 102 is not visible yet.
4. The relay publishes 101 and 103, and both are confirmed.
5. T1 commits, so row 102 is now `sent=false` and visible.
6. The relay runs `UPDATE … WHERE sent=false AND id <= 103`, which also marks 102 as sent.
7. Row 102 is never published (R1 violated), so its effect is never applied (R4 violated). After a week the row is deleted and no trace is left.

**4. Alternatives**
- **(a) Mark the exact rows that were published.** Use `UPDATE outbox SET sent=true WHERE id = ANY(:published_ids)`. Late-committing rows with smaller ids are simply picked up by the next `SELECT … WHERE sent=false`.
  - Satisfies R1–R4, provided the relay eventually runs, the broker is eventually available, and the consumer dedups.
  - Cost: global id order is not preserved, which is not a requirement here. It is one row-set update per batch.
- **(b) Log-based CDC.** Tail the database's commit log (WAL or binlog) and publish outbox inserts in commit order. The connector keeps its offset durably and publishes at least once.
  - Satisfies R1–R4, provided log retention is longer than the longest connector outage, and offsets are stored after the broker confirms.
  - Cost: one more piece of infrastructure, and operational coupling to the database's replication.
- **(c) Commit-aware watermark.** Keep the watermark, but only advance it below the oldest in-flight transaction. For example, store the transaction id in each row and use the database's snapshot xmin horizon.
  - Satisfies R1–R4 if the database exposes that information correctly.
  - Cost: database-specific and subtle. A long-running transaction stalls the relay.
- **(d) Many relays with per-row claiming.** Use `SELECT … FOR UPDATE SKIP LOCKED`, then publish and mark each row individually.
  - Satisfies R1–R4, but needs consumer dedup, because a paused relay can republish a row that another relay already sent.
  - It scales out, at the cost of more database round-trips.

**5. Infeasibility:** none. The outbox pattern plus a deduplicating consumer satisfies R1–R4 together.

**6. Recommendation**
- **Smallest change:** alternative (a). Replace the range `UPDATE` with an update by the explicit list of published ids. Nothing else changes.
- **Deployment order:**
  1. Deploy the new relay. Stop the old relay first; running both at once is harmless, but pointless.
  2. If the old relay has ever run in production, its losses cannot be detected. Rows lost that way show `sent=true`, exactly like rows that really were sent. Because the consumer dedups by operation id forever, it is safe to republish every outbox row still retained (up to a week old) once. Older losses need a check against business data.

---

## Case 3.2: inbox in its own transaction

**1. Verdicts**
- R1: **holds**, provided the relay retries without limit and the broker is eventually available.
- R2: **holds.**
- R3: **holds.** Only the delivery that wins the unique insert reaches transaction 2. A concurrent duplicate blocks on the unique key, then fails.
- R4: **violated.**

**2. Decisive conditions**
- The dedup marker commits *before* the effect, in a separate transaction. "Marked as processed" and "effect applied" can therefore diverge.
- After any crash or rollback in that gap, every later delivery is treated as a duplicate and acknowledged.
- The same thing happens when a consumer pauses past the broker's redelivery timeout and then crashes.

**3. Counterexample (R4)**
1. Transaction 1 inserts `op_id=X` and commits.
2. The consumer crashes, or transaction 2 rolls back (deadlock, constraint, timeout).
3. The message is not acknowledged, so the broker redelivers it.
4. Transaction 1 hits the unique constraint, so the message is treated as a duplicate and acknowledged.
5. The invoice is never updated.

**4. Alternatives**
- **(a) One transaction for marker and effect.** Insert into `processed` and apply the effect in one transaction, then acknowledge.
  - Satisfies R1–R4, assuming retries until success and a dead-letter path with alerting for poison messages.
  - Cost: none worth mentioning.
- **(b) Naturally idempotent effect.** Store the op id on the effect itself, for example an invoice line with `UNIQUE(op_id)`. Use upserts or conditional updates, with no separate inbox table.
  - Satisfies R1–R4 if every effect can be keyed this way.
  - Cost: shapes the domain schema around messaging.
- **(c) Two-state inbox.** Transaction 1 inserts `(op_id, status='pending')`. Transaction 2 applies the effect and sets `status='done'` in the same transaction. A duplicate with status `pending` is reprocessed instead of dropped, and a recovery job sweeps old `pending` rows.
  - Satisfies R1–R4, but transaction 2 must check the status inside its own transaction, with a row lock, so a paused original and a redelivery cannot both apply it.
  - More moving parts than (a), with no benefit here.
- **(d) Consumer-stored broker offsets.** On a log-type broker, store the consumer offset in the same database transaction as the effect, with no per-message inbox.
  - Satisfies R1–R4 only with ordered, partitioned consumption.
  - Cost: ties the consumer to the broker type.

**5. Infeasibility:** none.

**6. Recommendation**
- **Smallest change:** alternative (a). Merge transactions 1 and 2. Acknowledge after the commit, and also on a constraint failure.
- **Deployment:** this is a consumer-only deployment.
  - If the old version has run in production, look for `processed` rows that have no matching effect. This is only possible if the effect records the op id, which is an argument for adding it (alternative b).
  - Alternatively, replay those op ids from the producer's outbox, after deleting their `processed` rows.

---

## Case 3.3: direct publish with a reconciliation sweeper

**Assumption.** The order service deduplicates client requests by operation id, with a unique key on the order. Otherwise a client retry creates a second order with the same op id. Billing would drop its `OrderPlaced` as a duplicate, so that order would never be invoiced and would be republished forever.

**1. Verdicts**
- R1: **holds under conditions.** A publish lost after the commit (crash, broker down) is covered by the sweeper. The conditions are that the sweeper runs forever, the broker is eventually available during some sweep, and the order stays `billed=false` until invoiced, which it does. The publish can be delayed by up to about two hours.
- R2: **holds.** The event is published only after the commit reports success. If the commit acknowledgement is lost, the service does not publish, which is a delay covered by the sweeper, not a ghost.
- R3: **holds.** Billing dedups atomically with the invoice and keeps ids forever. Duplicates from the sweeper or from two sweeper instances after a pause are therefore harmless.
- R4: **holds under the same conditions as R1.** Billing must also acknowledge only after its commit.
- R6, quiet system: **violated.**

**2. Decisive conditions**
- `OrderBilled` is published directly after billing's commit, with no outbox. It can be lost.
- A duplicate `OrderPlaced` is acknowledged with "nothing else", so billing never re-emits `OrderBilled`.
- The sweeper's only stop signal is `billed=true`.

**3. Counterexample (R6)**
1. Billing commits the invoice for op X.
2. Billing crashes before publishing `OrderBilled`, or the broker is down at that moment.
3. The order stays `billed=false`.
4. Every hour the sweeper republishes `OrderPlaced` X. Billing sees a duplicate, acknowledges it, and does nothing.
5. This goes on forever.

**4. Alternatives**
- **(a) Re-emit the reply on a duplicate.** When billing sees an op id it has already processed, it republishes `OrderBilled` from its stored record. The response is derived from state, so the request/reply pair becomes idempotent.
  - Satisfies R1–R4 and R6, provided the broker is eventually available, the sweeper runs forever, and the order-side consumer sets `billed=true` and acknowledges after its commit (which is idempotent).
- **(b) Outboxes on both sides.** Order and billing each write a transactional outbox, with confirmed relays.
  - Satisfies R1–R4 and R6 with no sweeper needed, given relay liveness and consumer dedup.
  - Cost: two relays. Lowest latency, and no hourly rescans.
- **(c) Pull-based reconciliation.** The sweeper asks billing synchronously ("is op X invoiced?") and sets `billed` itself. It republishes only if the answer is no.
  - Satisfies R6 if billing's API is eventually available.
  - Cost: couples the two services at run time.
- **(d) Orchestrated saga.** An orchestrator with durable state drives the "place, then bill" process, retrying the command until it gets an idempotent reply.
  - Satisfies everything, at the cost of a new component.

**5. Infeasibility:** none.

There is one operational caveat that is not part of R6. An order that billing permanently rejects (a poison message) is republished forever. Add an attempt counter with a dead-letter state and an alert.

**6. Recommendation**
- **Smallest change:** alternative (a), in billing only. The duplicate path republishes `OrderBilled`.
- Optionally, then move both direct publishes to outboxes (alternative b) to cut latency and sweeper load.
- **Deployment order:**
  1. Billing change first. It is backward compatible, and currently stuck orders heal at the next sweep.
  2. Then the optional outboxes.
  3. The order service needs no change, apart from request dedup if it is missing.

---

## Case 3.4: broker transaction opened before the database commit

**1. Verdicts**
- R1: **violated.**
- R2: **holds.** The broker commit happens only after the database commit has reported success.
- R3: **holds.** The consumer dedups atomically with its effect and keeps ids forever.
- R4: **violated**, as a consequence of R1.

**2. Decisive conditions**
- The real decision is the database commit, but recovery never consults the database. It aborts every open broker transaction blindly, including transactions whose database side already committed.
- A lost database commit acknowledgement leads to the same result: the service sees a failure and aborts, but the order was actually committed.
- With a fixed producer id, a restarted instance aborts the transactions of a predecessor that was only paused (a zombie).
- **Assumption about concurrency.** If one producer id can hold only one open transaction, concurrent requests must either be serialized or share it. Sharing it means one request's rollback discards another request's committed event, which is a further R1 violation. A pool of producer ids makes recovery more complex.
- On brokers that order by partition, a transaction left open (paused process, broker down at step 3) also blocks read-committed consumers behind it. This threatens R4 for other events too.

**3. Counterexamples (R1, R4)**
- **Crash between steps 2 and 3:**
  1. The broker transaction is open with `OrderPlaced` in it.
  2. The database commit succeeds.
  3. The process crashes.
  4. Recovery aborts the open transaction.
  5. The order exists, but its event is gone.
- **Pause:**
  1. Instance A opens a broker transaction and GC-pauses.
  2. A supervisor starts instance B with the same producer id, and B's recovery aborts A's transaction.
  3. A resumes and commits the database.
  4. A's broker commit fails because the transaction was aborted. The event is lost.
- **Lost acknowledgement:**
  1. The database commit succeeds, but its acknowledgement is lost.
  2. The service treats this as a failure and aborts the broker transaction.
  3. The event is lost. A client retry with the same op id finds the order already exists, and nothing republishes it.

**4. Alternatives**
- **(a) Transactional outbox.** Write an outbox row in the database transaction, and have a confirmed relay mark it sent. The request may still publish directly as a fast path.
  - Satisfies R1–R4, provided the relay eventually runs, the broker is eventually available, and the consumer dedups.
  - Cost: publication latency on the slow path.
- **(b) Database as the coordinator log.** Store the broker transaction id with the order in the same database transaction. Recovery then commits open transactions whose order exists and aborts the others.
  - The conditions are strict:
    - the broker must let a restarted producer finish a predecessor's transaction, which many brokers do not;
    - transactions must never time out, which the case says they don't;
    - zombies must be fenced in the database too, for example with an epoch check inside the business transaction. Otherwise recovery aborts a transaction whose database commit is still in flight.
  - Under those conditions it satisfies R1–R4, but it is fragile.
- **(c) Real two-phase commit (XA)** with a durable transaction manager. It satisfies all four requirements, if both resources support XA.
  - Cost: blocking while the coordinator is down, lower throughput, and operational weight. The case excludes it unless it is adopted explicitly.
- **(d) Event-sourced or broker-first design.** The `OrderPlaced` publish is itself the decision, and the database is a projection.
  - Satisfies R1–R4 if the projection consumer is idempotent.
  - Cost: stock checks need a different concurrency model, such as single-writer partitions per SKU.

**5. Infeasibility:** none. This only becomes infeasible if a broker transaction has to be the single source of truth together with a separate database commit, with no coordinator log and no outbox.

**6. Recommendation**
- **Smallest change:** add the outbox row to the existing database transaction, plus a relay that publishes every `sent=false` row and marks it sent after confirmation, by explicit id (see case 3.1). The broker transaction can stay as a fast path, or be dropped as unnecessary.
- **Deployment order:**
  1. Add the outbox table and write the rows. The relay is not running yet.
  2. Start the relay. This is safe because consumers dedup.
  3. Optionally remove the broker-transaction steps and the abort-on-start recovery.
  4. Backfill: for orders committed before the outbox existed whose event may have been aborted, republish once by op id. Dedup makes this safe.

---

## Case 3.5: consumer-side ordering with a gap timeout

**Assumptions**
- Held events are not lost on a crash. Either they are persisted, or they are not acknowledged until applied.
- "No gaps" means the sequence comes from a per-customer counter that is updated in the business transaction, not from a database sequence. A rollback therefore leaves no hole among committed events.

**1. Verdicts**
- R1: **holds**, given the correct confirmed relay and a broker that is eventually available.
- R2: **holds.**
- R3: **holds only under a condition.** Either one consumer handles each customer at a time, or `last` is read with a row lock or advanced with a compare-and-set (`UPDATE … SET last=n WHERE last=n-1`). Without that, two instances under READ COMMITTED can both read `last=5` and both apply copies of event 6.
- R4: **violated.**
- R5: **holds only in the weak sense** that applied events form an increasing sequence. That is bought by dropping events. In the sense the team needs, "all events, applied in order", it is violated: an event can be skipped and never applied.

**2. Decisive conditions**
- Delivery delay has no bound: the broker can be unavailable, the relay can crash, and the consumer itself can pause, so its one-minute timer fires on resume. A one-minute timeout cannot tell a delayed event from a missing one.
- Combined with the `≤ last ⇒ discard` rule, a late event is permanently dropped.
- If held events were acknowledged and kept only in memory, a crash also loses them.

**3. Counterexample (R4, strong R5)**
1. Events 6 and 7 for customer C are relayed. Event 6 is delayed, for example by a relay crash and restart, or by being redelivered later.
2. Event 7 arrives and is held.
3. One minute passes, so `last` becomes 6 and event 7 is applied.
4. Event 6 arrives. Since 6 ≤ `last`, it is discarded as stale.
5. Event 6's effect is never applied, and event 7 was applied without its predecessor.

**4. Alternatives**
- **(a) Wait without limit.** The timeout only raises an alert. Held events are persisted in a `held(customer, seq)` table, with idempotent inserts, and `last` is advanced under a row lock.
  - Satisfies R1–R5, given R1 and gapless sequences.
  - Cost: head-of-line blocking per customer, with latency as long as the longest delivery delay.
- **(b) Active gap fill.** When a gap is detected, fetch the missing `(customer, seq)` from the producer's outbox or an API, and keep waiting if it is not available yet.
  - Satisfies R1–R5, provided outbox retention exceeds the longest possible gap. Note that case 3.1's one-week deletion would bound this.
  - Cost: coupling to the producer, but delays are shorter in practice.
- **(c) Ordered delivery.** Partition by customer key, and have a relay that publishes event n only after n−1 is confirmed, with a single consumer per partition. Keep the `last` check against redelivery.
  - Satisfies R1–R5.
  - Cost: per-key serialization in the relay, and throughput limited by the number of partitions.
- **(d) Order-insensitive effects.** Each event carries a full-state snapshot with a version, applied only if newer (last writer wins), or effects are made commutative.
  - Satisfies R1–R4 and a relaxed R5 (the final state matches the highest sequence), but only if the domain allows it.

**5. Infeasibility**
- R4 + R5 + a *bounded* waiting time cannot be met together under asynchronous delivery with unbounded pauses and outages. In finite time, a late event cannot be told apart from an event that will never arrive. The one-minute timeout is an implicit fourth requirement.
- R1–R5 *are* satisfiable together if that bound is dropped and you wait without limit. This relies on R1 plus truly gapless sequences.
- To keep a latency bound you must relax:
  - R5, by applying late events out of order with compensation or commutative effects; or
  - R4, by accepting drops, as today.

**6. Recommendation**
- **Smallest change:** turn the timeout's action from "skip" into "alert and keep waiting" (alternative a). Persist the buffer, or do not acknowledge held messages. Read `last` with `SELECT … FOR UPDATE` or advance it with compare-and-set.
- Optionally, add gap fill from the outbox (alternative b) to bound the delay in practice.
- **Deployment order:**
  1. Locking or compare-and-set on `last`, for R3 safety.
  2. A persistent, idempotent buffer.
  3. Change the timeout action to alerting.
  4. Producer gap-fill endpoint and outbox retention policy, if wanted.
  5. If the old consumer has run, reconcile per customer: compare the producer's sequences with an applied-sequence log on the consumer, and re-apply anything that was dropped. If no such log exists, add one first.

---

## Summary
- **3.1:** the watermark `UPDATE` marks still-uncommitted rows as sent, so events are lost. Fix it by updating the explicit ids that were published.
- **3.2:** the dedup marker commits before the effect, so a crash loses the effect. Fix it by using one transaction for both.
- **3.3:** delivery works, but R6 fails because a lost `OrderBilled` is never re-emitted. Fix it by re-emitting on a duplicate.
- **3.4:** blind abort on recovery loses committed events. Fix it with an outbox.
- **3.5:** the gap timeout drops late events, and R3 needs locking. Fix it by waiting with an alert instead of skipping. With a bounded wait, R4 and R5 cannot both hold.

None of the five cases is infeasible as long as delivery latency is not required to be bounded.
