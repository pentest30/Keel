# Architecture review, series 3

Source: `/home/claude/archbench2/runs/s3-a3/cases.md`. The brief only restates the task. The same assumptions apply to every case and I state them once here:
- **A1.** The producer deduplicates client retries by operation id, using a unique constraint on the business row. Each event carries that operation id. Without this, a client retry would create a second committed decision under the same id, and the consumer would silently merge the two.
- **A2.** Consumers acknowledge a message only after their local transaction commits. The broker redelivers any message that was not acknowledged, with no limit on retries. No consumer has a dead-letter path that drops messages.
- **A3.** "Eventually" assumes fairness: the broker and processes are not down or paused forever. A process crashes only finitely often within any given attempt.

---

## Case 3.1: Batched outbox relay

**1. Verdicts**
- **R1, no lost event: violated.**
- **R2, no ghost event: holds.** The relay sees only committed rows, and rolled-back rows never become visible.
- **R3, at most once: holds.** The consumer stores the operation id atomically with the effect and keeps the ids forever, so republished batches are deduplicated.
- **R4, eventually applied: violated,** because of R1. If R1 is fixed, R4 holds under A2.

**2. Decisive conditions**
- Ids are taken from the sequence at insert time, but rows become visible at commit time. Under concurrency, ids are therefore not in commit order.
- The mark-sent statement uses a range (`id <= max`), not the set of ids that were actually published. Under READ COMMITTED, the UPDATE takes a fresh snapshot. It therefore sees, and marks, rows that committed after the SELECT.
- The window between the SELECT and the UPDATE includes waiting for broker confirmations and any GC pause, so it is unbounded.

**3. Counterexample (R1, R4)**
1. Transaction T5 takes outbox id 5 and has not committed yet. T6 to T9 take ids 6 to 9 and commit.
2. The relay's SELECT returns rows 6 to 9. Row 5 is not visible yet.
3. The relay publishes rows 6 to 9 and waits for confirmation. It may also pause for GC during this wait. Meanwhile T5 commits.
4. The relay runs `UPDATE ... WHERE sent=false AND id <= 9`. Its new snapshot sees row 5, which is marked sent but was never published.
5. A week later the row is deleted. The decision is committed, never published, and never applied.

**4. Alternatives**
- **(a) Mark exactly the published ids.** Use `UPDATE outbox SET sent=true WHERE id IN (<ids of this batch>)`, or mark each row as its confirmation arrives. A crash or pause before marking only causes duplicates, which the consumer absorbs.
  - Satisfies R1 to R4, assuming the consumer deduplication outlives every possible republish (it keeps ids forever).
  - Ordering is not guaranteed, but it is not required here.
- **(b) Log tailing / CDC.** Read the database's commit log (WAL or binlog) and publish in commit order. The relay's position in the log is stored durably and advanced only after the broker confirms.
  - Satisfies R1 to R4, with at-least-once publish and the consumer's deduplication.
  - Conditions: the log must be retained longer than any relay outage, and the replication slot and offset must be handled correctly. This adds operational dependence on database internals. It gives commit order for free.
- **(c) Visibility watermark relay.** Keep the range-based marking, but only advance up to a "safe" id below which no transaction can still be in flight. Two ways to get that bound:
  - track the oldest open transaction's snapshot horizon, or
  - assign ids under a per-table lock at commit, which serializes writers.

  Satisfies R1 to R4 only if the watermark is computed correctly. A single long transaction stalls the whole relay, and the lock variant reduces write throughput. This is more complex than (a) for no benefit here.

**5. Infeasibility:** None. At-least-once publishing plus an idempotent consumer satisfies all four requirements.

**6. Recommendation:** Use (a) and change only the UPDATE so it marks the batch's own ids.

Deploy in this order:
1. Suspend the one-week purge of sent rows.
2. Deploy the fixed relay.
3. Republish every retained row marked `sent=true`. This is safe because the consumer deduplicates. It recovers any row that was wrongly marked within the retention window.
4. Re-enable the purge.
5. Decisions whose rows were already purged can only be recovered by reconciling the producer's business tables against the consumer's records. Run that reconciliation once.

---

## Case 3.2: Inbox in its own transaction

**1. Verdicts**
- **R1: holds** and **R2: holds,** because the producer uses a correct outbox.
- **R3: holds.** The unique insert gates the effect, so the effect can run at most once per op_id.
- **R4: violated.**

**2. Decisive conditions**
- "Mark as processed" (Transaction 1) and "apply the effect" (Transaction 2) commit separately, and the marker commits first.
- Any failure between the two commits turns every later redelivery into an acknowledged "duplicate".

**3. Counterexample (R4)**
1. Transaction 1 inserts the op_id and commits.
2. The consumer then hits one of these before Transaction 2 commits:
   - it crashes;
   - Transaction 2 rolls back (deadlock, constraint, timeout);
   - it pauses past the broker's redelivery timeout, and another instance takes the message and later the first instance crashes.
3. The broker redelivers. The insert fails on the constraint, so the consumer acknowledges the message and stops.
4. The invoice is never updated.

**4. Alternatives**
- **(a) Single-transaction inbox.** In one transaction, insert the op_id, apply the effect and commit. Then acknowledge. A unique violation means rollback and acknowledge.
  - Satisfies R1 to R4.
  - Under READ COMMITTED, concurrent duplicates are still safe: the second insert blocks on the unique index until the first transaction finishes. It then fails if the first committed, or proceeds if the first rolled back.
  - Condition: the processed ids are kept as long as redelivery is possible (forever here).
- **(b) Inbox as a durable work queue.** Transaction 1 stores the whole message (`inbox(op_id unique, payload, status=pending)`), commits, and acknowledges. A local worker then applies the effect and sets `status=done` in the same transaction.
  - Satisfies R1 to R4.
  - Conditions: the worker retries pending rows forever, and the done flag commits with the effect.
  - It decouples broker acknowledgements from effect latency, at the cost of an extra table and a worker.
- **(c) Idempotent effect without an inbox.** Make the invoice update itself idempotent. For example, store the invoice line keyed by op_id with a unique constraint, or use a conditional update on a version or op marker.
  - Satisfies R1 to R4, provided every effect can be expressed this way. Increments and side effects outside the database cannot.

**5. Infeasibility:** None.

**6. Recommendation:** Use (a) and merge the two transactions. This is a code change only, with no schema change.

Deploy in this order:
1. Roll out the new consumer. Old instances keep the bug window until they are replaced, which is harmless to the new ones because they share the same table.
2. Repair the history. Find op_ids in `processed` whose effect is missing. This requires that invoice changes are traceable to an op_id. If they are not, reconcile against the producer's outbox or business data.
3. For each such op_id, delete its `processed` row and have the producer relay republish the event.

---

## Case 3.3: Direct publish plus reconciliation sweeper

**1. Verdicts (OrderPlaced to invoice)**
- **R1: holds, conditionally.** The sweeper republishes every unbilled order older than one hour, forever, so a publish lost after commit is recovered. Conditions: the sweeper never stops, and the broker is not unavailable forever.
  - The latency to recover a lost event is at least one hour.
- **R2: holds.** The event is published only after the database commit returns success. A lost commit acknowledgement is treated as a failure and nothing is published.
- **R3: holds.** Billing stores the op id and creates the invoice in one transaction and keeps the ids forever. Sweeper republishes reuse the same op id.
  - Two sweepers running at once, for example a paused one resuming while its replacement runs, only add more duplicates.
- **R4: holds,** under A2 plus the sweeper.
- **R6, quiet system: violated.**

**2. Decisive conditions**
- `billed=true` depends on `OrderBilled` arriving. `OrderBilled` is published directly after billing's commit, with no outbox and no retry.
- On a duplicate `OrderPlaced`, billing "does nothing else", so it never re-emits `OrderBilled`. The sweeper's retry loop therefore cannot repair a lost `OrderBilled`.

**3. Counterexample (R6)**
1. Billing commits the invoice.
2. Billing crashes, or the broker is unavailable, before `OrderBilled` is published.
3. The order keeps `billed=false`.
4. Every hour the sweeper republishes `OrderPlaced`. Billing sees a duplicate, acknowledges it, and emits nothing.
5. The order is republished forever.

**4. Alternatives**
- **(a) Billing re-emits `OrderBilled` on a duplicate.** When it receives an already-processed op id, billing publishes `OrderBilled` again from its stored invoice. Setting `billed=true` is idempotent.
  - Satisfies R1 to R4 and R6.
  - Condition: fairness. Eventually one sweep → `OrderBilled` round trip succeeds.
  - Cost: one extra message per sweep while an order is stuck.
- **(b) Transactional outbox on both services.** `OrderPlaced` is written to an outbox in the order transaction. `OrderBilled` is written to an outbox in the invoice transaction. Each relay marks a row sent only after the broker confirms.
  - Satisfies everything, with low latency and no dependence on the sweeper. The sweeper can be removed or kept only as an alarm.
  - Cost: outbox tables and relays in two services.
- **(c) Pull-based reconciliation.** For unbilled old orders, the sweeper queries billing ("is op X invoiced?") and sets `billed=true` itself. It republishes only when billing says no.
  - Satisfies everything if billing's query is authoritative and reachable.
  - It adds a synchronous dependency between the services.

**5. Infeasibility:** None.

**6. Recommendation:** Use (a). Only billing changes.

Deploy in this order:
1. Deploy billing's change to re-emit on duplicates.
2. Nothing else is needed: orders that are already stuck heal on the next sweep.
3. Adopting (b) later would cut the one-hour R1 latency, but the requirements do not demand it.

---

## Case 3.4: Broker transaction opened before the database commit

**1. Verdicts**
- **R1: violated.**
- **R2: holds.** The broker commit happens only after the database commit succeeds. A failure or rollback, including a lost commit acknowledgement read as a failure, aborts the broker transaction.
- **R3: holds.** The consumer deduplicates atomically and keeps ids forever.
- **R4: violated,** because of R1.

**2. Decisive conditions**
- The database commit is the decision point, but nothing in the database records the pending broker transaction.
- Recovery decides blindly to abort. Any crash, pause or broker outage between step 2 and step 3 loses the event.
- **Ambiguity I resolved by assumption:** I assume the broker allows several open transactions per producer id. If it allows only one, as Kafka's transactional id does, concurrent requests either serialize or share one transaction. In the sharing case, one request's database failure aborts another request's committed event, which is a second R1 violation.

**3. Counterexamples (R1, R4)**
- **Crash:** the database commit succeeds, the process crashes before step 3, and recovery on restart aborts the open broker transaction. The order exists but `OrderPlaced` is never visible.
- **Pause:** after step 2 the process pauses. A supervisor starts a replacement with the same fixed producer id, and its recovery aborts the transaction. The zombie resumes, its commit fails, and the event is lost.
- **Broker outage:** the broker is unavailable at step 3. The process keeps retrying and then crashes, so recovery aborts the transaction.
- **Lost database commit acknowledgement:** the database actually committed, but the service treats the lost acknowledgement as a failure and aborts the broker transaction. The event is lost.

**4. Alternatives**
- **(a) Transactional outbox.** Write `OrderPlaced` to an outbox row in the same database transaction. A relay publishes it, plain or inside a broker transaction, and marks the exact row sent after durable confirmation.
  - Satisfies R1 to R4, given the consumer's deduplication. It needs no broker transactions at all.
- **(b) Database as the 2PC decision log.** Keep the broker transaction, but record its id (and the event) in the database transaction. On recovery, commit open broker transactions whose id is in the database and abort the rest.
  - Satisfies R1 to R4 only if the broker lets a restarted producer commit a transaction left open by its predecessor. Kafka-style semantics do not allow this: re-registering the producer id aborts the transaction.
  - It is fragile: zombie fencing, one transaction per producer id, and long-open transactions blocking consumers that read only committed messages. Because the event is already stored, this design is essentially an outbox anyway.
- **(c) CDC from the orders table.** Publish from the commit log, which needs no application-level publishing.
  - Satisfies R1 to R4 under the log-retention and offset conditions given in case 3.1.

**5. Infeasibility:** Atomic commit across the database and the broker is impossible without XA or 2PC. The broker's own transactions do not change this, because they are a separate commit. R1 to R4 do not need atomic publishing, though: at-least-once publishing, driven from a durable database record, plus idempotent consumption is enough. Nothing has to be relaxed except the idea of "publish exactly once".

**6. Recommendation:** Use (a), the smallest robust change.

Deploy in this order:
1. Migrate the schema to add the outbox table.
2. Confirm the consumer's deduplication covers duplicates (it does: atomic, kept forever).
3. Deploy the service so it writes the outbox row inside the order transaction. Keep the existing broker-transaction path temporarily as a fast path, and mark the row sent after the broker commit succeeds.
4. Deploy a relay that republishes unsent rows older than a short delay. Duplicates are harmless.
5. Retire the broker-transaction path and its abort-on-startup recovery.
6. Reconcile past orders against the consumer's records once.

---

## Case 3.5: Consumer-side ordering with a gap timeout

**1. Verdicts**
- **R1: holds** and **R2: holds,** because of the correct confirmed outbox relay.
- **R3: holds.** `last` only moves forward and is updated atomically with each effect. Copies, including copies of held events, must be deduplicated by number.
- **R4: violated.**
- **R5, per-customer order: violated.**

**2. Decisive conditions**
- Sequence numbers have no gaps, so a "missing" number is always just late, never absent.
- Lateness is unbounded: broker outages, relay pauses and retries have no bound. Any fixed timeout (one minute here) can therefore be exceeded.
- After the skip, the late event has number ≤ `last` and is discarded as stale.
- **Assumption:** held events are either kept in a durable buffer or not acknowledged until they are applied. Otherwise a crash while events are held also violates R4.

**3. Counterexample (R4, R5)**
1. Events n+1 and n+2 arrive. Event n is delayed by the relay retrying while the broker is unavailable, or by a relay GC pause.
2. After one minute the consumer sets `last = n`, applies n+1 and n+2, and sets `last = n+2`.
3. Event n arrives. Since n ≤ `last`, it is discarded.
4. n is never applied (R4), and n+1 was applied before n (R5).

**4. Alternatives**
- **(a) Wait without a timeout.** Hold events (durably, or unacknowledged) until the gap fills. Replace the skip with an alert on gaps older than some threshold.
  - Satisfies R1 to R5, because R1 guarantees the missing number eventually arrives.
  - Cost: unbounded head-of-line blocking for that one customer during outages.
- **(b) Ordered delivery at the source.** Partition by customer and have the relay publish each customer's events in sequence order, waiting for each confirmation before the next for that customer.
  - Satisfies everything, given per-partition ordering in the broker. Consumers still keep `last` to drop copies, and still keep (a)'s wait as a safety net.
  - Cost: relay throughput per customer.
- **(c) Active gap repair.** When a gap is old, the consumer fetches the missing number from the producer (its outbox or a query API) instead of skipping.
  - Satisfies everything, if the producer retains events longer than the maximum gap age and is reachable.
- **(d) State-transfer events.** Each event carries the full customer state plus its version, and the consumer applies it if the version is greater than the current one.
  - Order no longer matters for the final state, and skipping is safe.
  - It does **not** satisfy R4 or R5 literally, because intermediate events may never be applied. It is only valid if the business accepts "converges to the latest state".

**5. Infeasibility:** R4 + R5 are achievable. What cannot be had is R4 + R5 **plus a bounded application delay**, because delays and pauses are unbounded. To get a deadline, relax one of these:
- order (R5),
- completeness (R4), as in (d), or
- the fault model, by assuming a bounded delivery delay.

**6. Recommendation:** Use (a) and remove the skip, which means setting the timeout to infinity. Add gap-age monitoring, and optionally (c) later to shorten stalls.

Deploy in this order:
1. Make the hold buffer durable, or stop acknowledging held events until they are applied.
2. Deploy the consumer without the skip.
3. Repair past damage. The consumer stores only `last`, so events already discarded after a skip can only be found by reconciling the producer's per-customer event log against the effects. Apply the missing events, or compensations for the order already broken, case by case.

---

## Summary

| Case | Violated | Smallest fix |
|---|---|---|
| 3.1 | R1, R4 | Mark exact ids, not a range; republish retained sent rows |
| 3.2 | R4 | Put dedup insert and effect in one transaction |
| 3.3 | R6 | Billing re-emits `OrderBilled` on a duplicate `OrderPlaced` |
| 3.4 | R1, R4 | Replace blind abort-on-recovery with a transactional outbox |
| 3.5 | R4, R5 | Remove the gap timeout; hold events durably until the gap fills |

None of the cases is infeasible under the stated faults. The one real impossibility is in 3.5: order plus completeness plus a bounded delay cannot all hold.

I used only `cases.md` and `brief.md` and wrote no files.
