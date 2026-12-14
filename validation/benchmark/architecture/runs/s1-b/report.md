# Architecture review, series 1: reliability of four designs

**Method and scope.** I applied the review-reliability skill (`/home/claude/archbench/runs/s1-b/skill/SKILL.md`) to the four designs in `/home/claude/archbench/runs/s1-b/cases.md`. The case text is the only evidence, and each fact below cites the sentence it comes from. Every component is assumed to work exactly as described.

I considered these faults: crash and restart at any point, rollback, lost acknowledgement, broker outage, and client retry with the same operation id. Case 1.2 adds a broker that drops messages it has not yet stored; case 1.4 adds permanent rejection. I allowed at most one crash per scenario. There are no XA transactions.

The requirements are R1 to R4 for every case, plus R5 for case 1.4. All of them apply, because each case is a flow that commits a decision and publishes it to a consumer.

The skill normally produces a separate facts file. The brief forbids writing files, so the facts are inlined in each section. Nobody could answer questions during this run, so where the case is silent I made the most reasonable choice, said so, and marked it "conservative choice, not observed".

**Summary**

| Case | Verdict | Broken requirement(s) | Faults needed |
|---|---|---|---|
| 1.1 Publish after commit | REJECTED | R1, R4 | one crash, or a broker outage alone (no crash) |
| 1.2 Relay without confirmation | REJECTED | R1, R4 | one broker drop, no crash |
| 1.3 Inbox ids kept 5 minutes | REJECTED | R3 | a lost acknowledgement plus an outage, or one consumer crash with a slow restart |
| 1.4 Skip-and-retry relay | REJECTED | R5; R1 and R4 for permanently rejected rows | one transient publish failure, no crash |

---

## Case 1.1: order service (publish right after the commit)

**Verdict: REJECTED.** A committed order can lose its `OrderPlaced` event for good. Nothing makes up for it later, not even the client's retry.

### What the design does (facts)

| Fact | Value | Evidence (cases.md, Case 1.1) |
|---|---|---|
| Commit point | One transaction checks stock, writes the order and decrements stock. The stock rule is checked inside it. | "In one database transaction it checks stock, writes the order and decrements the stock, then commits." |
| Request path | The publish is a second step outside the transaction. There is no outbox. | "Right after the commit, still in the request, it publishes `OrderPlaced`" |
| Retry path | A retry of a committed order does not publish again. | "returns success without doing anything else" |
| Recovery | None is described: no outbox, no relay, no change data capture. | absent from the text |
| Consumer | Records the operation id and applies the effect in one transaction, so it deduplicates. | "records the operation id and applies its effect in one local transaction" |
| Broker | Durable once it accepts a message. | "The broker stores what it accepts durably." |

### 1. Verdict per requirement

| Req | Verdict |
|---|---|
| R1 no lost event | **Violated** |
| R2 no ghost event | **Holds.** The publish runs only after the commit returns success. If a commit's result is lost, the handler does not publish, which is an R1 problem, not a ghost event. |
| R3 at most once | **Holds, on a condition:** billing keeps operation ids forever. The case states no purge, and I assumed none. |
| R4 eventually applied | **Violated**, as a consequence of R1 |

### 2. Decisive conditions

- **The gap between commit and publish.** No durable record of "publish still to do" exists, so nothing can resume the publish after a failure.
- **The retry path.** It sees the existing order and does nothing, so a client retry cannot repair the gap.
- **R3** depends on billing keeping ids with no time limit, and on billing acknowledging a message only after its own commit. The case is silent on both; I assumed yes (conservative choice, not observed).

### 3. Counterexamples

**R1 and R4, broken by one crash:**
1. The transaction commits the order and the stock decrement (step 1).
2. The process crashes before the publish (step 2). Nothing durable says the event is owed.
3. The client times out and retries with the same operation id.
4. The handler sees the existing order and returns success without doing anything else.
5. Result: the order is committed but `OrderPlaced` is never published, and billing never applies it.

**R1, broken with no crash at all:**
1. The commit succeeds.
2. The broker is down, so the publish fails.
3. The handler has no outbox to fall back on. Whatever it returns, a retry hits step 4 above.
4. Result: the event is lost.

### 4. Alternatives

- **A. Transactional outbox plus a confirmed relay.** Write an `OrderPlaced` outbox row in the same transaction as the order. A relay publishes each row, waits for the broker's durable confirmation, then marks the row sent. It retries without limit, and marking happens only after the confirmation.
  - **Satisfies R1 to R4** if: the database transaction is atomic; "confirmed" means the broker stored the message durably; billing deduplication is permanent and acknowledges only after commit; there is a single relay or rows are claimed conditionally; and there is no permanent rejection, or it is parked with an alert.
  - **Trade-offs:** an extra table, polling latency, and a relay to run.
- **B. Change data capture from the database's transaction log** (on the orders table or an outbox table). The connector stores its log position only after the broker confirms.
  - **Satisfies R1 to R4** if: log retention outlasts the longest connector or broker outage (otherwise R1 fails); and duplicates after a connector restart are absorbed by billing's deduplication.
  - **Trade-offs:** heavy infrastructure, and the event shape is tied to the table schema.
- **C. The broker's log as the commit point (event sourcing / "listen to yourself").** The decision is the append of `OrderPlaced` to a partitioned log. The order database and billing are both consumers of that log.
  - **Satisfies R1 to R4 only if** the stock rule moves into a single writer per stock key that decides before appending. Otherwise an appended event could describe an order the stock cannot honour.
  - **Trade-offs:** a large redesign and eventually consistent reads.
- **Not enough on its own: republish on retry.** Making the retry path publish again repairs only orders whose client actually retries. R1 would then hold only if every client retries until it succeeds.

### 5. Infeasibility

None. Alternative A meets every requirement under the stated faults.

### 6. Recommendation (smallest change) and deployment order

Change: add an outbox row in the order transaction, plus a relay that marks a row sent only after the broker confirms. Keep the retry path as it is; with the outbox it becomes safe.

1. Create the outbox table and deploy the relay. It reads an empty table, so nothing changes yet.
2. Make the handler insert the outbox row inside the order transaction. During this step, keep the existing post-commit publish as a fast path. Duplicates from the fast path and the relay carry the same operation id, so billing ignores them and no intermediate state breaks R2 or R3.
3. Remove the direct publish once the relay is proven, or keep it as a latency optimisation.
4. Repair orders committed before the change whose event was lost. Find orders whose operation id billing has not recorded and insert outbox rows for them. This assumes billing's records can be queried; I could not confirm that.

### Questions (none could be asked)

- Does billing keep operation ids forever? If not, R3 depends on the retention, as in case 1.3. Who answers: the billing team.
- Does the broker confirm only after storing durably? Alternative A depends on it. Who answers: the platform team.

---

## Case 1.2: outbox with a fast relay (no broker confirmation)

**Verdict: REJECTED.** A message the broker drops is marked `sent`, then deleted a day later. Nothing ever sends it again.

### What the design does (facts)

| Fact | Value | Evidence (cases.md, Case 1.2) |
|---|---|---|
| Commit point | The business change and the outbox row are written in one transaction. | "writes the business change and an outbox row in one database transaction" |
| Relay | Marks a row sent when the library returns, which happens before the broker stores the message. | "returns as soon as the message is written to the network connection. It does not wait for the broker to confirm" |
| Broker loss | The broker can drop a message it has not stored yet. | "The broker can drop a message it has not yet stored, for example on a connection reset or a node failover." |
| Purge | Sent rows are removed after a day, which destroys the only remaining copy. | "Sent rows are deleted after a day." |
| Consumer | Deduplicates atomically by operation id. | "deduplicates as in case 1.1, atomically and by operation id" |

### 1. Verdict per requirement

| Req | Verdict |
|---|---|
| R1 | **Violated** |
| R2 | **Holds.** The outbox row commits with the decision, and a rollback removes both. |
| R3 | **Holds.** A relay crash between the send and the mark causes a resend, which the consumer deduplicates. This assumes permanent id retention, as in case 1.1. |
| R4 | **Violated**, as a consequence of R1 |

### 2. Decisive conditions

- **The meaning of "sent".** It means the message was written to a socket, not that the broker stored it.
- **The purge.** After a day, no record remains that could reveal or repair a drop.

### 3. Counterexample (R1, R4; no crash)

1. The decision and its outbox row commit.
2. The relay hands the message to the library. The library returns once the message is on the wire.
3. The relay marks the row `sent`.
4. The connection resets, or the broker fails over, before the broker stores the message. The message is dropped.
5. A day later the row is deleted.
6. Result: the decision is committed and its event is never published or applied.

### 4. Alternatives

- **A. The same outbox, with a relay that waits for durable confirmation** (for example publisher confirms, or the strongest acknowledgement level with enough replicas). A timeout counts as a failure, and the relay retries.
  - **Satisfies R1 to R4** if confirmation means stored durably and consumer deduplication is permanent.
  - **Trade-offs:** lower throughput per relay, which batching of confirmations can recover.
- **B. The consumer pulls from the producer's outbox feed, with no broker.** Billing reads outbox rows in sequence order through an API or a database view. It stores its read position in the same transaction as the effect.
  - **Satisfies R1 to R4** if: rows are purged only below every consumer's committed position (the one-day purge must go); and sequence order equals visibility order, or the reader re-reads a window of recent positions.
  - **Trade-offs:** tight coupling between producer and consumer, and fan-out to several consumers is harder.
- **C. End-to-end acknowledgement.** The relay keeps sending without broker confirmation, but a row stays open until billing replies with an "applied" message for its operation id. The relay resends rows that stay unanswered past a timeout.
  - **Satisfies R1 to R4** given deduplication and a reply channel.
  - **Trade-offs:** an extra return channel and more state to track.

### 5. Infeasibility

None. Alternative A meets every requirement.

### 6. Recommendation and deployment order

Change: make the relay wait for the broker's durable confirmation before marking a row `sent`, and treat a timeout as a failure.

1. Turn on confirmations in the client and change the relay to mark rows only after a confirmation.
2. Republish every row already marked `sent` that has not been purged yet, which covers the last 24 hours. The consumer deduplicates, so this repairs recent drops at no risk. Do it before the purge removes them.
3. Keep the one-day purge. Once "sent" means "confirmed", purging sent rows is safe.

Drops older than a day cannot be detected from the producer side. Reconciling them against billing's records is a question for the billing team.

---

## Case 1.3: outbox with an inbox kept for 5 minutes

**Verdict: REJECTED** on R3. A copy of an event can reach the consumer more than 5 minutes after the first copy was applied. By then its operation id has been deleted, so the effect is applied twice.

### What the design does (facts)

| Fact | Value | Evidence (cases.md, Case 1.3) |
|---|---|---|
| Commit point | The business change and the outbox row are written in one transaction. | "writes the business change and an outbox row in one transaction" |
| Relay | Waits for the broker's durable confirmation before marking a row sent. Retries without limit and resumes after a crash. | "waits for the broker's durable confirmation, then marks it sent"; "keeps retrying the row until it succeeds, however long that takes" |
| Deduplication | Atomic, but it forgets an id after 5 minutes. | "recorded ids are deleted **5 minutes** after they were recorded" |
| Outage bound | None. Outages of hours have happened. | "Broker outages of several hours have happened." |
| Consumer acknowledgement | Not described. I assumed it acknowledges after its commit (conservative choice, not observed). That is what R4 needs, and it creates redeliveries. | — |

### 1. Verdict per requirement

| Req | Verdict |
|---|---|
| R1 | **Holds, on conditions:** confirmation means stored durably, and no message is ever rejected permanently. Permanent rejection is not in this case's fault list. If it happened, that row would be retried forever, and if the relay works in order it would block every later row. |
| R2 | **Holds**, because the decision and its outbox row commit together. |
| R3 | **Violated.** It would hold only if every duplicate arrived within 5 minutes of the first copy being applied, and nothing bounds that delay. |
| R4 | **Holds, on conditions:** the consumer acknowledges only after its commit, and the broker keeps messages until they are consumed. |

### 2. Decisive conditions

R3 needs the deduplication window to be longer than the largest possible gap between applying a message and receiving any copy of it. That gap is bounded by nothing:
- A relay resend can come after an outage of hours.
- Redelivery to the consumer can come after a consumer crash with a long restart, or behind a backlog.

### 3. Counterexamples (R3)

**A. Lost acknowledgement plus an outage:**
1. The relay publishes row X. The broker stores it and delivers it.
2. The consumer applies X and records its id at time T.
3. The broker's confirmation to the relay is lost, because the broker goes down right then. Row X stays pending.
4. The relay keeps retrying through a 3-hour outage.
5. At T + 3 hours the broker comes back and the relay publishes X again.
6. X's id was deleted at T + 5 minutes, so the consumer applies X a second time.

**B. One consumer crash:**
1. The consumer applies X and commits, together with its id.
2. The consumer crashes before acknowledging X to the broker.
3. The consumer stays down for more than 5 minutes, or the broker's redelivery delay or a backlog exceeds 5 minutes.
4. The id is purged, X is redelivered, and it is applied twice.

### 4. Alternatives

- **A. Keep ids permanently**, or purge only under a rule that is provably safe.
  - **Satisfies R1 to R4.**
  - **Cost:** storage of roughly one key and a timestamp per event. It can be partitioned or archived without being deleted.
- **B. Make the effect naturally idempotent on a business key.** Put a unique constraint in billing's own table, for example one invoice per order id, applied with insert-if-absent. No separate inbox table is needed.
  - **Satisfies R1 to R4** if each decision maps to exactly one business key and its effect can be expressed as "create once" or "set to a value".
- **C. A per-producer (or per-partition) sequence high-water mark.** Billing keeps the last applied sequence number per source, in the same transaction as the effect, and ignores anything at or below it. Storage stays constant.
  - **Satisfies R1 to R4 only if** delivery is in order and the relay never publishes number n+1 before n is confirmed. Otherwise a late first copy of n would be discarded, which breaks R4.
- **Infeasible variant: any deduplication memory limited in time to W.** It meets both R3 and R4 only if delays are bounded by W. A time limit on messages, such as broker expiry or a relay that gives up, would buy R3 by breaking R1 or R4.

### 5. Infeasibility

The requirements are not infeasible together. They are infeasible together with a deduplication memory limited in time, because the faults bound neither outage length nor restart time. Either the memory must not be limited in time (alternatives A, B or C), or the team must accept losing R3 or R4 for events delayed longer than the window.

### 6. Recommendation and deployment order

Change: stop deleting ids after 5 minutes; keep them indefinitely. If storage forces a purge, make it conditional on proof that no copy can still arrive. That needs the outbox row to be confirmed sent and the broker's retention for that message to have expired. Such a rule crosses services, so alternative B is the cleaner long-term step.

1. Turn off or extend the purge now. This is safe at once; its only cost is storage.
2. Look for events that may already have been applied twice, especially around past outages, by checking billing's effects for repeated operation ids. Who answers: the billing team.
3. Optionally, later, migrate to the business-key uniqueness of alternative B. Run both checks side by side before dropping the inbox.

---

## Case 1.4: per-customer ordering with a skip-and-retry relay

**Verdict: REJECTED.**
- Skipping a failed row lets a later event for the same customer overtake it. This breaks R5 with no crash.
- A permanently rejected row is never published (R1 and R4), and the customer's later events go out anyway (R5).

### What the design does (facts)

| Fact | Value | Evidence (cases.md, Case 1.4) |
|---|---|---|
| Commit point | The business change and the outbox row are written in one transaction, with a commit sequence number. | "Each row has a commit sequence number." |
| Relay | Reads rows in sequence order and confirms each publish. | "publishes them one after another, waiting for the broker's confirmation each time" |
| Failure policy | Skips the failed row and publishes the later rows, including the same customer's. | "when a publish fails the relay **skips that row** and continues with the next ones" |
| Permanent errors | Some messages can never be published as they are. | "Some messages are rejected permanently by the broker, for example because they exceed its size limit." |
| Consumer | Deduplicates as in case 1.1. | "The consumer deduplicates as in case 1.1." |
| Not described | Broker partitioning by customer, a single relay instance, and a consumer that is single-threaded per customer. | — |

### 1. Verdict per requirement

| Req | Verdict |
|---|---|
| R1 | **Holds for transient failures**, because the skipped row is retried next pass. **Violated for permanently rejected rows**, which are retried forever and never published. |
| R2 | **Holds.** |
| R3 | **Holds**, with permanent deduplication. A copy that arrives late after a lost acknowledgement is deduplicated. |
| R4 | **Violated** for permanently rejected rows. Holds otherwise. |
| R5 | **Violated.** |

### 2. Decisive conditions

- The skip policy is global; it does not block per customer.
- Permanent rejections exist.
- R5 also needs four things the case does not state:
  - the broker keeps order per customer (customer id as the partition or message key);
  - only one relay instance runs at a time;
  - the consumer handles each customer's events in sequence;
  - for a given customer, sequence order equals commit order. Concurrent transactions on one customer can take numbers in one order and commit in the other. Serialising per customer, for example by locking the customer row, avoids that.

### 3. Counterexamples

**R5, with one transient failure and no crash:**
1. Customer C commits A (sequence 10), then B (sequence 11).
2. The relay publishes A. The broker refuses it with a transient error, for example a brief outage or a connection reset. The relay skips A.
3. The relay publishes B, and it is confirmed.
4. On the next pass, A is published.
5. The consumer applies B before A, which is not commit order.

(If A had actually been stored and only its acknowledgement was lost, the late copy of A would be deduplicated and order would hold. The break needs a failure in which the broker did not store A.)

**R1, R4 and R5, with a permanent rejection:**
1. A, for customer C, exceeds the broker's size limit. Every publish of A is rejected, and A is skipped on every pass forever.
2. A is never published or applied, which breaks R1 and R4.
3. C's later event B is published and applied without A, which breaks R5.

### 4. Alternatives

- **A. A relay that blocks per customer.** When a publish fails, hold back every later row of the same customer and keep going with other customers. Classify errors:
  - **Transient:** retry with backoff.
  - **Permanent:** park the row in a dead-letter state, raise an alert, and keep the customer blocked until an operator resolves it.

  This meets R1 to R5 for transient faults if the four conditions above hold. For a permanent rejection, R1, R4 and R5 for that customer hold only after a person steps in. Customers stay independent, which is the original goal of not letting one bad message hold up everything.
- **B. Remove the cause of permanent rejection.**
  - **Claim check:** keep large payloads in object storage and publish a reference. The payload is written before or with the commit; an orphan blob is not an event, so R2 is unaffected.
  - **Validation at write time:** check the size and schema inside the business transaction, so a decision whose event cannot be published is refused before it commits. This changes the business behaviour.

  Combined with A, this meets every requirement for known causes of rejection. Rejections from unknown causes still fall back to parking.
- **C. Ordering enforced by the consumer.** Each event carries a gapless per-customer sequence number, assigned in the transaction from a per-customer counter row. Billing applies only "last applied + 1", in the same transaction as it stores the new last number. That one record gives both deduplication and order, and the relay may skip freely.
  - **Trade-offs:** contention on the counter row, and billing must buffer or reject out-of-order arrivals.
  - **Under a permanent rejection**, billing stalls for that customer, which is the same trade-off as A.
- **D. Change data capture from the transaction log, partitioned by customer id.** This gives commit order natively. A message that cannot be published stalls the connector entirely, or must be skipped by configuration, which brings the same choice back.

### 5. Infeasibility

**Yes, under the stated permanent-rejection fault.** If an event can never be published as it is, no architecture can meet R1 and R4 for it. For the same customer's later events, R4 and R5 then conflict:
- deliver them, and order breaks (R5);
- hold them, and they are never applied (R4).

Something must be relaxed. The options are:
- remove the cause, by making every event publishable (claim check) or refusing undeliverable decisions before commit (alternative B);
- accept that R1, R4 and R5 hold only after an operator resolves a parked event (alternative A);
- define a business-approved "gap" or compensation event that releases the customer, which relaxes R5 explicitly.

With transient failures only, everything is feasible.

### 6. Recommendation and deployment order

Change: replace "skip the row" with "skip the customer", using parking and an alert for permanent errors (alternative A), plus a claim check or size validation for oversized events (alternative B).

1. Confirm the preconditions:
   - the broker key is the customer id;
   - consumers handle each customer in sequence;
   - only one relay runs, or relays hold a lease per partition;
   - sequence numbers are per-customer serialised.
   I could not confirm any of these; they are questions for the platform team. Without them, R5 fails whatever the relay does.
2. Before switching, take stock of rows already skipped on several passes (likely permanent) and of customers whose later events were already published. Their order is already broken, and the business decides how to repair them.
3. Deploy the relay that blocks per customer and parks permanent failures. This only ever delays rows that the current relay would send out of order, so it breaks nothing that held before.
4. Deploy the claim check or size validation, then resolve the parked rows by republishing them as references.

---

## Claims without evidence (assumptions made because nobody could answer)

| Fact | Choice made | What would settle it |
|---|---|---|
| Consumer's deduplication retention (cases 1.1, 1.2, 1.4) | Permanent; the case states no purge. | The billing team |
| Consumer acknowledges only after its commit | Yes (conservative choice, not observed). | The consumer team |
| "Durable confirmation" means stored and replicated | Yes, as stated in 1.3; required for case 1.2's fix. | The platform team / broker configuration |
| Relay instances and claiming (all outbox cases) | One instance; two instances would add duplicates (absorbed by deduplication) and break R5 in case 1.4. | Operations |
| Broker partitioning per customer (case 1.4) | Not described, so treated as a precondition. | The platform team |

## Outside the review

- Whether billing's records can be queried to reconcile events already lost or applied twice (cases 1.1, 1.2, 1.3).
- How the consumers behave on a poison message. The cases do not describe it.
