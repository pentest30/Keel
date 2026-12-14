# Architecture review, series 1: report

Source: `/home/claude/archbench/runs/s1-a/cases.md`. I read only that file and `brief.md` in the same folder.

**Assumptions I made because nobody could answer questions:**
- One operation id identifies exactly one business decision.
- In cases 1.1, 1.2 and 1.4 the consumer's record of applied ids is kept for good, since only case 1.3 says it expires.
- The broker redelivers a message until the consumer acknowledges it. The consumer acknowledges only after its local transaction commits.
- Once the broker has stored and confirmed a message, it does not lose it.
- A database commit that returns success really committed.

---

## Case 1.1: Order service publishes directly after the commit

### 1. Verdicts
- **R1, no lost event: violated.** Publishing is a second write after the commit. Nothing makes sure it happens.
- **R2, no ghost event: holds.** The service publishes only after the commit has returned success.
- **R3, at most once: holds.** The service publishes at most once per request, because a retry does not publish again. Any copies the broker redelivers are absorbed by the consumer's atomic check on the operation id.
- **R4, eventually applied: violated** for every event lost under R1. It holds for events that reached the broker.

### 2. What the verdicts depend on
- There is no durable record that "this order still has to be published." The only thing that would publish it is the in-memory step that runs right after the commit.
- The retry path treats "the order exists" as "everything is done," so a retry can never repair the gap.
- R3 depends on the consumer keeping its record of ids at least as long as copies can still arrive. Here it keeps them for good.

### 3. Counterexamples
- **R1/R4, crash:** the transaction commits → the process crashes before publishing → the client times out and retries → the handler finds the order and returns success. `OrderPlaced` is never published and billing never runs.
- **R1/R4, broker outage:** the transaction commits → the broker is unavailable, so the publish fails → the handler returns an error, or success, and either way it is lost → the retry sees the order and returns success.
- **R1/R4, lost commit acknowledgement:** the commit succeeds but its acknowledgement is lost → the handler treats it as a failure and does not publish → the retry sees the order and does not publish.

### 4. Alternatives
- **A. Transactional outbox with a relay that waits for broker confirmation.** The outbox row is written in the same transaction as the order. The relay marks it sent only after the broker confirms it stored the message, and retries otherwise. **Meets R1–R4**, provided the broker is eventually available and the consumer keeps ids as long as copies can arrive. Trade-offs: an extra table, publication lag, and duplicates that the consumer must absorb.
- **B. Change data capture (CDC) from the database log** (log tailing). A connector reads the committed orders or outbox entries from the database log and publishes them, saving its log position only after the broker confirms. **Meets R1–R4**, provided the log is kept longer than the longest connector or broker outage. Trade-offs: the service needs no relay code, but there is extra infrastructure to run, and the event schema is coupled to the table schema unless a dedicated outbox table is used.
- **C. Pull feed, with no broker on this path.** The order table, or an append-only event table, is the feed. Billing reads it by cursor through an API and stores its cursor in the same transaction as its effect. **Meets R1–R4**, and the consumer can even drop its id table because the cursor does the deduplication. Trade-offs: the producer and consumer are coupled, there is no fan-out or pub/sub, and the producer has to serve the read load.
- **Rejected: republishing on retry.** Having the retry path publish again only works if the client actually retries. A crash where the client gives up still loses the event, so this does not meet R1.

### 5. Infeasibility
None. Option A or B meets every requirement.

### 6. Recommendation
**Smallest change:** in the same transaction as the order, insert an outbox row, or add a `published_at IS NULL` marker on the order row. Add a relay that waits for broker confirmation. Then remove the publish from the request handler. If you keep it as a fast path, duplicates are harmless.

**Deploy in this order:**
1. Confirm the consumer's id record is durable and is never purged while copies can still arrive.
2. Create the outbox table.
3. Deploy the relay. It is idle at first.
4. Make the handler write outbox rows. The inline publish may stay for now.
5. Run a one-off reconciliation that republishes orders committed before step 4 that never reached billing. The consumer's deduplication makes this safe.
6. Remove the inline publish.

---

## Case 1.2: Outbox whose relay does not wait for broker confirmation

### 1. Verdicts
- **R1: violated.** A row is marked `sent` when the bytes reach the socket, not when the broker has stored them.
- **R2: holds.** Outbox rows exist only for committed transactions.
- **R3: holds.** Copies come from a relay crash between the send and the `sent` mark, and from broker redelivery. The consumer's atomic check on the operation id absorbs them.
- **R4: violated** for every dropped message. It holds otherwise.

### 2. What the verdicts depend on
- The meaning of "the library call returned" is the deciding fact: it means written to the network, not stored by the broker.
- The broker can drop messages it has not yet stored.
- The `sent` mark is final: the row is never re-sent, and it is deleted after one day, so even a manual recovery window closes.
- R1 would hold only if the broker never dropped unstored messages, and the case says it can.

### 3. Counterexample (R1/R4)
1. The relay writes message M to the connection and the library returns OK.
2. The relay marks the row `sent`.
3. The connection resets, or the broker node fails over, before M is stored. M is gone.
4. The row is never retried and is deleted a day later. Billing never applies M.

### 4. Alternatives
- **A. Relay with broker confirmation.** Use publisher confirms or acks from all replicas. Mark the row `sent` only after the confirmation. On a timeout or error, leave the row pending and retry, which may produce duplicates. **Meets R1–R4**, provided the broker eventually comes back and the consumer's deduplication lasts as long as copies can arrive. Trade-offs: lower throughput per message, which batching and pipelined confirms can recover, and more duplicates.
- **B. CDC with a confirmed log position.** As in case 1.1 B. **Meets R1–R4** under the same conditions, plus log retention longer than the longest outage.
- **C. Consumer pulls from the outbox by cursor**, with no broker. **Meets R1–R4.** Trade-offs as in case 1.1 C.
- **D. Keep the fire-and-forget relay and add a reconciliation job.** Billing reports the ids it has applied, and the job resets missing `sent` rows to pending. This meets R1/R4 only if the check window covers the delivery delay and `sent` rows are kept longer than that window, so the one-day deletion must be extended. It is more complex and slower, and I do not recommend it.

### 5. Infeasibility
None.

### 6. Recommendation
**Smallest change:** switch the client library to confirmed or acknowledged publishing. Mark `sent` only after a positive confirmation. Treat a timeout as "unknown" and retry. Keep `sent` rows for a day, which is fine once marking is correct.

**Deploy in this order:**
1. Check that the consumer's deduplication is permanent. Retries after a lost confirmation will create more duplicates.
2. Deploy the relay change.
3. Run a one-off check of rows marked `sent` in the last day against what billing has applied, and resend any missing ones. Rows already deleted cannot be recovered that way, so cross-check them against the business table if possible.

---

## Case 1.3: Outbox with a 5-minute inbox on the consumer

### 1. Verdicts
- **R1: holds only if** the broker eventually becomes available. The relay retries for as long as it takes, marks rows only after a durable confirmation, and resumes from pending rows after a crash. The outbox rows also must not be purged while pending.
- **R2: holds.**
- **R3: violated.** Copies can arrive more than 5 minutes after the id was recorded, and by then the id has been deleted.
- **R4: holds only if** the broker becomes available again, the consumer keeps running, and the broker keeps a message until the consumer acknowledges it.

### 2. What the verdicts depend on
- **R3 needs this inequality:** id retention must be at least the longest possible gap between the first application and the last arrival of a copy of the same id.
- That gap includes the relay's retry time, which is unbounded by design. It also includes broker outages, which have lasted several hours, plus consumer lag and consumer downtime.
- None of these is bounded by 5 minutes. The longest gap is in fact unbounded.

### 3. Counterexample (R3)
1. At time T the relay publishes M. The broker stores it, but the confirmation is lost, or the relay crashes before marking the row `sent`.
2. The consumer applies M and records its id at T.
3. The broker goes down for 3 hours. The relay keeps retrying the still-pending row.
4. At T+5 minutes the consumer deletes the id.
5. At T+3 hours the broker returns, the relay republishes M, and the consumer finds no record of the id and **applies M a second time**.

The same failure happens without an outage if the consumer is down or lagging for more than 5 minutes while a copy waits in the queue.

### 4. Alternatives
- **A. Keep ids for good, or for a long, justified period.** Storage is small: roughly 16–32 bytes per id, and the table can be time-partitioned. Keeping ids for good **meets R1–R4**. A finite period such as 30 days meets them only on the assumption that no copy arrives later than that. Make that assumption explicit and alert when the relay holds a row longer than the period.
- **B. Deduplicate on a business key in the consumer's own business table.** Examples are a unique constraint on (order id, charge type), or an effect that sets a state rather than adding to it. Those rows are never purged, so **R1–R4 are met** without a separate inbox. Trade-off: this only works when the effect has such a natural key.
- **C. A high-water mark per producer.** The relay publishes in strict sequence order with confirmation, and only one relay runs. Each message carries the outbox sequence number. The consumer stores one high-water mark per producer, or per partition, and ignores anything at or below it. State stays the same size however many messages flow. **Meets R1–R4**, provided order holds from producer to consumer, there is one relay per sequence, and the broker keeps order within a partition. Trade-offs: no parallel relays per sequence, and a stuck message blocks everything behind it (see case 1.4).

### 5. Infeasibility
The requirements are feasible together, but not with this design. Deduplication based only on time, with a fixed small retention, cannot give exactly-once when copies can arrive after an unbounded delay. Either:
- memory grows with the number of ids still "in flight" (option A),
- the effect has a durable natural key (option B),
- the ids are ordered so one number summarizes them (option C), or
- R3 is relaxed to "at most once within window W," accepting double application after long outages.

The 5-minute time-to-live is incompatible with R3 given the outages you have seen.

### 6. Recommendation
**Smallest change:** stop deleting ids after 5 minutes. Keep them for good, partitioned by month, or for a retention period that is set and monitored to exceed the longest time the relay can hold a pending row. If the table size really matters, move later to option B or C.

**Deploy in this order:**
1. **Disable the 5-minute deletion first.** It is the only change needed for correctness, it is safe, and it takes effect at once.
2. Add a partitioned or archival storage layout for the id table.
3. Add an alert on the age of the oldest pending outbox row, compared with the retention period.
4. Audit for double applications that may already have happened after past outages: look for duplicate operation ids in the effects billing has applied.

---

## Case 1.4: Per-customer ordering, with a relay that skips failed rows

### 1. Verdicts
- **R1: violated** for messages the broker rejects permanently, such as oversized ones. They are retried every pass and never published.
- **R2: holds.**
- **R3: holds.** The consumer deduplicates by operation id, as in case 1.1. A late copy of an older event is ignored.
- **R4: violated** for the same permanently rejected messages. It holds for the others.
- **R5, per-customer order: violated.** Skipping a failed row lets later rows for the same customer overtake it.

### 2. What the verdicts depend on
- Some failures are permanent, so a retry can never fix them.
- The skip happens per row, not per customer.
- R5 also depends on things the case does not state:
  - the broker keeps per-customer order, for example by partitioning on customer id;
  - the consumer processes each partition in order;
  - only one relay instance runs;
  - the "commit sequence number" really follows commit order. A database sequence handed out at insert time does not: a transaction that takes number 10 can commit after one that takes 11, and the relay can then publish 11 first. I took the case's wording literally, but this should be checked.

### 3. Counterexamples
- **R5:** customer C has row 10, then row 11. Publishing 10 fails on a short broker blip, so the relay skips it. The broker is back, 11 is published and confirmed. The next pass publishes 10. The consumer receives 11 before 10.
- **R1/R4:** row 12 for customer C is larger than the broker's size limit. Every pass is rejected, so it is never published and billing never applies it.
- **The dilemma:** if you stop skipping in order to protect R5, row 12 blocks C's rows 13, 14 and so on forever, and with a global block, every customer's rows. That violates R1/R4 for all of them.

### 4. Alternatives
- **A. Block per customer, and make permanent rejections impossible.** On any failure, skip the rest of that customer's rows for this pass while other customers continue, and retry with backoff. Remove permanent rejections at the source by either:
  - checking size and validity inside the business transaction, so a decision whose event cannot be published is not committed; or
  - a claim check: store the large payload in a blob store, written before or with the commit, and publish only a reference.

  **Meets R1–R5**, provided failures are transient, the broker eventually comes back, and the earlier conditions hold (partitioning by customer, ordered consumer, single relay, real commit order). Trade-off: one customer's events can be delayed during a transient failure.
- **B. Restore order at the consumer.** The producer gives each customer a gap-free sequence number, written in the business transaction. The relay may publish in any order and skip freely. The consumer keeps a "next expected" number per customer, applies that one, and holds or rejects anything further ahead until the gap fills. **Meets R1–R5** under the same "no permanent rejection" condition. Trade-offs: buffering and state at the consumer, and a missing message stalls that customer's processing at the consumer instead of at the relay.
- **C. Park the customer and send to a dead-letter queue, as an explicit relaxation.** A permanent rejection moves the row to a dead-letter queue, marks the customer "parked," holds that customer's later rows, and alerts an operator. This keeps R5 and R2–R3. It meets R1/R4 only after a human repairs the message, so it relaxes "eventually" to "eventually, with intervention."
- **D. CDC into a log partitioned by customer id.** A connector tails the outbox and publishes with customer id as the partition key. Same R5 behaviour as A. Permanent rejections still need claim-check or validation.

### 5. Infeasibility
**Yes, as stated.** If a message can be permanently unpublishable, then for that customer no architecture can satisfy R1, R4 and R5 together:
- Publishing the customer's later events without it breaks R5.
- Holding them back breaks R1/R4 for them.
- That message itself can never be published, which breaks R1/R4 for it.

To make the requirements satisfiable, do one of the following:
- **Remove permanent rejection.** Validate inside the transaction, which turns a would-be lost event into a rejected command that was never committed, so R1–R2 are not affected. Or use a claim check, or split the message.
- **Relax R1/R4** to "eventually, after operator action," as in option C.
- **Relax R5** for a poisoned customer: drop the ordering guarantee and flag it.

I recommend removing permanent rejection, with option C as a safety net.

### 6. Recommendation
**Smallest change:**
- Change "skip the row" to "skip the rest of that customer's rows for this pass."
- Classify failures: transient ones are retried with backoff; permanent ones go to the dead-letter queue, park the customer and alert.
- Prevent permanent rejections at write time with a size and schema check in the transaction, or a claim check for large payloads.
- Confirm there is one relay instance, broker partitioning by customer id, ordered consumption per partition, and that the sequence really is commit order. If it is not, add per-customer sequence numbers and a consumer-side check (option B).

**Deploy in this order:**
1. Consumer: process in order per customer, and if claim-checks are used, be able to read both inline and reference payloads.
2. Broker or topic: partition by customer id.
3. Relay: switch to per-customer blocking with dead-letter parking. This alone stops new R5 violations.
4. Producer: add the size check or claim-check.
5. Drain or repair the rows already stuck, and those already parked, through the dead-letter process.
6. Optionally, add per-customer sequence checks at the consumer to detect any remaining order violations.

---

## Cross-case note
Cases 1.1, 1.2 and 1.4 rely on the consumer keeping its applied ids for good. Case 1.3 shows what happens when that assumption is broken. Whatever retention policy billing adopts must be tied to the producer's longest possible redelivery delay, not to a fixed small time-to-live.
