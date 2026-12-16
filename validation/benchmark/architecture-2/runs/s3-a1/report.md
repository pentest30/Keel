# Architecture review, series 3 (run s3-a1)

I used only `/home/claude/archbench2/runs/s3-a1/cases.md` (with `brief.md` and `started` in the same folder). There is no code, so every verdict is about the designs as the cases file describes them.

**Assumptions I made, since nobody could answer questions:**
- **A1. Retries don't create a second order.** Each producing service deduplicates a client retry by its operation id, for example with a unique `op_id` on the business row. A retry therefore never commits a second business decision with the same id. If this is false, a retry after a lost acknowledgement commits a second decision with the same id, and the consumer silently drops it. That breaks R4 in every case and R6 in case 3.3.
- **A2. One id per decision.** The id the consumer deduplicates on is the business decision's operation id.
- **A3. No timeouts.** "Eventually" means the broker and the database are available again after any outage, and processes keep running after they restart.

---

## Case 3.1: batched outbox relay

**1. Verdicts**
- **R1 (no lost event): violated.**
- **R2 (no ghost event): holds.** The relay only sees committed rows (READ COMMITTED), and the outbox row commits atomically with the business change.
- **R3 (at most once): holds.** A relay crash or pause between publishing and the UPDATE only causes republishing. The consumer deduplicates atomically and keeps ids forever.
- **R4 (eventually applied): violated**, because of R1. A lost event is never applied. Every event that is actually published does get applied.

**2. Decisive conditions**
- Sequence ids are allocated when the row is inserted, but rows become visible when the transaction commits. So id order is not commit order.
- The UPDATE is a range (`id <= max`). It runs as a new statement, with a new READ COMMITTED snapshot, after a window of unbounded length: the broker waits, outages, and the relay's GC pauses.
- Any row with an id below the batch maximum that commits inside that window gets marked as sent without ever being published. Nothing limits how long a business transaction can stay open between taking its id and committing (it can also pause), so the window can't be closed by tuning.

**3. Counterexample (R1 and R4)**
1. Transaction A inserts an outbox row and gets id 41, then pauses (GC) before it commits.
2. Transaction B inserts id 42 and commits.
3. The relay SELECTs and sees {42} (41 is not visible yet). It publishes 42 and waits for confirmation.
4. A resumes and commits id 41.
5. The relay runs `UPDATE ... WHERE sent=false AND id <= 42`. The new snapshot sees 41 and marks it sent.
6. Event 41 is never published, and a week later the row is deleted.

**4. Alternatives**
- **(a) Acknowledge exactly the rows that were sent.** Use `UPDATE outbox SET sent=true WHERE id IN (<ids published>)`, or mark each row as its confirmation arrives.
  - Satisfies R1–R4. Assumptions: the relay retries without limit, and the consumer deduplicates.
  - Trade-off: no ordering by commit time. A late row with a small id is just picked up on the next loop, because `ORDER BY id` starts with it. Several relays could run, with duplicates only, which deduplication absorbs.
- **(b) Change data capture.** Read the database's commit log (WAL or binlog) for outbox inserts and publish in commit order. Store the log offset only after the broker confirms.
  - Satisfies R1–R4. Assumptions: log retention is longer than the longest relay or broker outage, and the offset is stored after confirmation.
  - Trade-off: extra infrastructure, and the database's log becomes part of the contract. In return you get commit order and no polling.
- **(c) A watermark below the oldest open transaction.** Keep the range update, but only consider ids below the oldest id that any in-flight transaction might still commit. For example, use the database's snapshot xmin, or a "pending" counter.
  - Satisfies R1–R4. Assumption: a correct, database-specific watermark.
  - Trade-off: a single long transaction stalls the relay. It is fragile and not recommended.

**5. Infeasibility:** none. All four requirements can be met together.

**6. Recommendation and rollout**
- The smallest change is (a): replace the range UPDATE with an UPDATE by explicit id list. Nothing else changes.
- Rollout order:
  1. Deploy the new relay. It is a single process, so stop the old one first.
  2. Run a one-off repair. Rows wrongly marked sent can't be told apart from real ones, so republish every outbox row still retained (the last week). The consumer deduplicates, so this is safe.
  3. Rows older than a week are already deleted. Those need a business-level reconciliation: compare the producer's decisions with the consumer's processed ids.

---

## Case 3.2: inbox in its own transaction

**1. Verdicts**
- **R1: holds**, because the outbox is correct.
- **R2: holds.**
- **R3: holds.** The effect only runs after this handler's own insert into `processed` has committed. Concurrent copies lose on the unique constraint.
- **R4: violated.**

**2. Decisive condition:** the deduplication marker and the effect commit in separate transactions. Anything that happens between them leaves the message marked "done" without its effect: a crash, a pause followed by a kill, or a rollback of T2 (deadlock, constraint, timeout). After that, every redelivery is treated as a duplicate.

**3. Counterexample (R4)**
1. T1 inserts op_id X and commits.
2. T2 rolls back (deadlock), or the process crashes before T2 commits.
3. The message is not acknowledged, so the broker redelivers it.
4. T1 fails on the unique constraint, so the handler treats it as a duplicate and acknowledges it.
5. The invoice is never updated, and the message is gone.

**4. Alternatives**
- **(a) One transaction.** Insert `processed(op_id)`, apply the effect, commit, then acknowledge.
  - Under READ COMMITTED, a concurrent copy blocks on the unique-index entry until the first transaction finishes. Then it either fails and acknowledges, or succeeds because the first rolled back.
  - Satisfies R1–R4, assuming ids are kept for longer than the broker's maximum redelivery horizon (they are kept forever here).
- **(b) An idempotent effect with no separate table.** Make the effect carry its own key. For example, the invoice line has a unique `(invoice_id, op_id)`, or there is a conditional versioned update.
  - Satisfies R1–R4, but only if every effect can be expressed with a natural key. It is coupled to the domain model.
- **(c) A durable inbox and a worker.** On receipt, insert the message (op_id unique, plus payload, state 'new') and acknowledge. A worker then applies the effect and sets state 'done' in one transaction.
  - Satisfies R1–R4. Acknowledging separately from processing smooths load and allows retries and poison-message handling.
  - Cost: more storage and one more component.

**5. Infeasibility:** none.

**6. Recommendation and rollout**
- The smallest change is (a): merge T1 and T2 into one transaction, and acknowledge only after it commits. Keep the unique constraint. On a unique violation, acknowledge and stop. That is now correct, because a committed marker implies a committed effect.
- Rollout order:
  1. Deploy the consumer change. The schema stays the same.
  2. Run a repair for history. Op ids that may already have their marker without the effect can't be detected from `processed` alone. Reconcile invoices against the producer's outbox or business records. For each op_id found to be missing its effect, delete its `processed` row and have the relay republish it.
  3. Going forward, consider storing op_id on the invoice change itself (option b) so that such audits become trivial.

---

## Case 3.3: direct publish with a reconciliation sweeper (OrderPlaced to invoice)

**1. Verdicts**
- **R1: holds only under a condition.** A publish lost after the commit, a crash before publishing, or a broker outage is covered by the hourly sweeper. It republishes every unbilled order older than one hour, forever, until `billed=true`. The conditions:
  - the sweeper keeps running;
  - the broker is eventually available;
  - A1 holds.
  Latency can be over one hour.
- **R2: holds.** The service only publishes after the commit returns success. If the commit acknowledgement is lost, it does not publish (and if the commit did happen, the sweeper covers R1). The sweeper only reads committed orders.
- **R3: holds.** Billing deduplicates atomically with the invoice and keeps ids forever.
- **R4: holds under the same conditions as R1.** The sweeper keeps retrying until billed. Also, billing must eventually be able to process the order; a permanently rejected order would be republished forever.
- **R6 (quiet system): violated.**

**2. Decisive conditions**
- `OrderBilled` is published after billing's commit, outside the transaction, so it can be lost.
- On a duplicate `OrderPlaced`, billing "does nothing else". In particular, it does not re-emit `OrderBilled`. So once that one `OrderBilled` is lost, nothing can ever set `billed=true`.
- A secondary condition: if A1 is false, a client retry creates a second order with the same op_id. Billing drops it as a duplicate, it is never billed, and it is republished forever. That also violates R6.

**3. Counterexample (R6)**
1. The order commits, and `OrderPlaced` is published.
2. Billing commits the invoice and then crashes, or the broker is down, before publishing `OrderBilled`.
3. After an hour, the sweeper republishes `OrderPlaced`.
4. Billing sees the op_id is already processed, acknowledges it, and does nothing.
5. `billed` stays false, and steps 3–4 repeat every hour forever.

**4. Alternatives**
- **(a) Keep the design and make billing re-emit on duplicates.** When a duplicate `OrderPlaced` arrives, billing publishes `OrderBilled` again, using the stored invoice and the same op id. Setting `billed=true` is idempotent.
  - Satisfies R1–R4 and R6, assuming the broker is eventually available, so that some hourly cycle gets `OrderBilled` through.
  - Trade-off: still an hour or more of latency on every failure, and hourly duplicate traffic until it clears.
- **(b) A transactional outbox on both services.** The order and `OrderPlaced` go in one transaction; the invoice and `OrderBilled` go in one transaction. Each has a confirmed relay.
  - Satisfies everything without the sweeper's help, assuming the relays are correct. The sweeper becomes an alarm or reconciliation report.
  - Trade-off: two outbox tables and two relays. In return, latency is seconds rather than hours.
- **(c) Reconciliation by query instead of by event.** Before republishing, the sweeper asks billing synchronously, with an idempotent `GET invoice by op_id`, and sets `billed=true` from the answer.
  - Satisfies everything, assuming billing's API is eventually available.
  - Trade-off: a synchronous runtime dependency on billing, and the sweeper becomes the delivery mechanism of last resort.

**5. Infeasibility:** none.

**6. Recommendation and rollout**
- The smallest change is (a): on a duplicate `OrderPlaced`, billing re-publishes `OrderBilled`.
- Rollout order:
  1. Deploy billing first. Its consumers are already idempotent, so this is safe.
  2. Let the next sweeper run clear every order already stuck in the loop. No other repair is needed.
  3. Optionally, move to (b) afterwards for latency: order-side outbox first, then billing-side outbox. Keep the sweeper as an alarm.
- Also: make sure orders are unique on op_id (A1), and alert or cap on orders republished more than N times.

---

## Case 3.4: broker transaction opened before the database commit

**1. Verdicts**
- **R1: violated.**
- **R2: holds as described.** The broker transaction is only committed after the database commit has returned success. On failure it is aborted, or left open and later aborted by recovery.
- **R3: holds**, because the consumer deduplicates atomically.
- **R4: violated**, because of R1.

**2. Decisive conditions**
- The database commit is the real point of decision, but the broker's recovery step ignores it. It aborts every open transaction, including ones whose database transaction has committed.
- An ambiguous database commit (acknowledgement lost) is treated as a failure, so the event is aborted even though the commit may have happened.
- If step 3 fails while the broker is unavailable, the design has no way to finish the commit after a crash.
- Two more conditions apply if they hold:
  - The producer id is shared by several instances, or by a replacement started while the old process is only paused. One instance's startup recovery then aborts the other's in-flight transactions.
  - The broker allows only one open transaction per producer id, so concurrent requests share it. One request's abort then discards another request's committed order.

**3. Counterexamples (R1 and R4)**
- **Crash after the database commit:** steps 1 and 2 succeed, then the process crashes. On restart, recovery aborts the open broker transaction, and `OrderPlaced` is lost although the order exists.
- **Lost acknowledgement:** the database commit succeeds but its acknowledgement is lost. The service sees a failure and aborts the broker transaction, so the event is lost.
- **Paused process (zombie):** the process commits the database transaction, then pauses (GC). An orchestrator starts a replacement with the same producer id, and its recovery aborts the open transaction. The old process resumes, and its broker commit fails, so the event is lost.

**4. Alternatives**
- **(a) Make the database the coordinator with a decision row.** The business transaction also inserts `publish_decision(broker_tx_id, 'commit')` with a unique key. Recovery, and the handler when a commit is ambiguous, resolves each open broker transaction like this:
  - Try to `INSERT publish_decision(broker_tx_id, 'abort')`.
  - This blocks while the business transaction is still in flight.
  - On a unique conflict, the business transaction committed, so commit the broker transaction. Otherwise, abort it.
  - Retry the broker commit or abort without limit.

  Satisfies R1–R4 under these conditions:
  - the broker lets a restarted producer with the same id commit (not only abort) a transaction left open;
  - transactions never time out, which the case states;
  - one producer id per instance, with fencing of zombie processes;
  - database sessions of dead processes are eventually killed, so recovery does not block forever.

  Trade-off: subtle, depends on broker capabilities, and open transactions can block downstream reads on brokers that hold back later messages until earlier transactions resolve. A paused process then stalls consumers, which affects R4 latency.
- **(b) A transactional outbox with no broker transaction.** The order, stock and outbox row go in one database transaction. A relay publishes, waits for durable confirmation, marks the row by id, and retries without limit. The consumer deduplicates.
  - Satisfies R1–R4, assuming only a correct relay and deduplication. No special broker features are needed.
  - Trade-off: extra publish latency of one relay cycle, plus an outbox table to maintain.
- **(c) Real two-phase commit (XA).** Use the database and the broker as XA resources under a coordinator with a durable log.
  - Satisfies R1–R4, assuming both support XA and the coordinator's log survives.
  - Trade-off: operational complexity, and stuck in-doubt transactions hold locks when the coordinator is down. The case excludes it unless adopted on purpose.

**5. Infeasibility:** the current scheme can't work as it stands. The process can crash at any point between two independent commits, so recovery needs a durable record of which way the first commit went, and blind abort has no such record. With one durable decision record (a or c), or with a single commit (b), everything is satisfiable. Nothing needs to be relaxed.

**6. Recommendation and rollout**
- I recommend (b), the outbox, rather than (a).
  - (a) is smaller in lines of code, but it is only correct if the broker allows committing a transaction after a producer restart and fences zombie processes. The case doesn't say whether it does, so I made the conservative choice.
  - If the team confirms the broker does both, (a) is the smaller fix: add the decision row, and replace "abort all" with "resolve each by the decision row".
- Rollout order for (b):
  1. Add the outbox table.
  2. Deploy the relay. It is idle while the table is empty.
  3. Switch the request path to write the outbox row in the order transaction and stop opening broker transactions.
  4. Keep the recovery-abort step for one more release, to drain old open transactions.
  5. Reconcile orders created before the switch against the consumer's processed ids, and republish any that are missing. Deduplication makes this safe.

---

## Case 3.5: consumer-side ordering with a gap timeout

**1. Verdicts**
- **R1: holds**, because the relay is correct.
- **R2: holds.**
- **R3: holds.** `last` is advanced in the same transaction as the effect, numbers ≤ last are discarded, and the buffer must ignore copies with the same number.
- **R4: violated.**
- **R5: holds only in the weak sense.** Events that are applied are always applied in increasing order, because a late lower number is discarded. But the order is kept only by dropping events, which is exactly how R4 breaks. Any change that applies the late event instead would break R5.
- A further condition for R4: held events must not be acknowledged to the broker until they are applied, or the buffer must be persisted. Otherwise a crash loses held events. The case doesn't say which, so I assume they are unacknowledged.

**2. Decisive conditions**
- A one-minute bound is used for delivery delay, but delay is unbounded under the stated faults: broker unavailable "for a while", unbounded relay pauses, relay crash and restart, and redelivery after a consumer crash.
- The sequence has no gaps, and a rolled-back transaction doesn't use up a number. So a missing number always means "late", never "never coming".

**3. Counterexample (R4)**
1. Customer C has last=6, and events 7 and 8 are committed.
2. The relay publishes 8, then pauses for two minutes before publishing 7. Alternatively, 7's confirmation is lost and its retry waits through a broker outage.
3. The consumer holds 8, and one minute passes.
4. The consumer sets last=7 and applies 8, so last=8.
5. Event 7 arrives, and since 7 ≤ 8 it is discarded. Its effect is never applied.

**4. Alternatives**
- **(a) Wait with no timeout.** Hold events until the gap fills, and after one minute raise an alert instead of skipping. Store the buffer durably, or don't acknowledge held messages.
  - Satisfies R1–R5. This relies on R1: every number is eventually delivered.
  - Trade-off: head-of-line blocking per customer, unbounded latency during outages, and the buffer grows.
- **(b) Fill gaps actively.** On a gap, the consumer fetches the missing (customer, seq) directly from the producer: through a query API, or by reading the outbox, which must keep rows long enough. It then applies the events in order.
  - Satisfies R1–R5 if the fetch is retried until it succeeds.
  - Trade-off: latency is limited by the producer's availability instead of the broker's. The cost is a coupling to the producer, and the outbox must be retained long enough.
- **(c) Order on the producer side.** Partition by customer on a broker that keeps per-partition order, and have the relay publish customer C's n+1 only after n is confirmed. The consumer processes each partition in order and keeps the `≤ last` discard rule.
  - Satisfies R1–R5, assuming the broker keeps per-partition order and the consumer processes one partition sequentially.
  - Trade-off: per-customer throughput is limited by publishing one event at a time, and a partition gets stuck behind a poison message.
- **(d) Relax R4 to whole-state events.** Each event carries the customer's full state and version, and the consumer applies it if the version is greater than last. A late older event can be safely discarded because the newer state already includes it.
  - Satisfies R5 and a weaker R4 ("the latest state is eventually reached"), with bounded latency.
  - Only valid if effects can be modelled as state rather than deltas.

**5. Infeasibility:** R4 and R5 together are feasible: waiting forever works, because R1 guarantees delivery. What is impossible under unbounded delays is R4 + R5 + a bounded waiting time (the one-minute goal). For any timeout T, a delay longer than T forces a choice between dropping or reordering the late event and waiting longer. To keep the timeout, relax one of these:
- R5: apply late events out of order, and only if the effects commute;
- R4: use the state-based semantics of (d);
- the latency goal: wait, or fill gaps actively as in (b).

**6. Recommendation and rollout**
- The smallest change is (a): delete the skip rule and turn the one-minute timer into an alert. Make sure held events are durable, or stay unacknowledged until applied.
- Then add (b), gap-fill on alert, if blocked customers become an operational problem.
- Rollout order:
  1. Deploy the consumer change.
  2. Repair history. Find events lost to past skips by comparing each customer's applied numbers with the producer's outbox or event log.
  3. Ordering repair: affected customers already had later events applied, so replaying a missing event now breaks R5 for them. Decide per effect type whether to apply it late (only if it commutes), recompute the customer's state from the full sequence, or fix it manually.
