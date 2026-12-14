# Architecture review, series 2

**Method.** I followed the review-reliability skill (`/home/claude/archbench/runs/s2-b/skill/SKILL.md`). For each case I mapped the flow, picked the guarantees that match the stated requirements, walked every listed fault through the flow, and wrote down the decisive conditions. The only evidence is the case text in `/home/claude/archbench/runs/s2-b/cases.md`, and each fact below quotes it. Where the text is silent I made a conservative choice and labelled it. No question could be asked, so I recorded each assumption where I made it. I wrote no files.

**Faults considered in both cases.** A crash, or a pause of unbounded length followed by a resume, at any point. A lost acknowledgement. A broker outage. Concurrent instances. A poison row or message. I use one fault per scenario unless I say otherwise.

---

## Case 2.1: charging the customer

**Short answer.** No design can meet R1 and R2 together while the provider's API stays as described. Today's design can only give one of the two. Something has to change: relax a requirement, or get a provider capability that removes the doubt about whether a charge happened.

### Facts (from the case text)

| Fact | Value | Evidence |
|---|---|---|
| Input | At-least-once delivery, with a stable operation id per event | "Delivery is at least once, and each event carries a stable operation id" |
| Effect | One HTTP call to an external provider | "charge the customer's card through an external payment provider's HTTP API" |
| Provider identity | None per charge | "**no idempotency key**" |
| Provider query | None | "**no way to ask** whether a given charge already happened" |
| Local state | The service has its own database | "The payment service has its own database" |
| Faults | Crash or unbounded pause, lost ack, broker outage | Case preamble |

**Conservative choice, not observed.** The text says nothing about deduplication or about when the service acknowledges the event. I take the natural reading: consume, charge, record the result, acknowledge. I also show the other reading (record first, then charge), because it fails the other requirement.

**Assumption.** A "failure" response from the provider means it definitely did not charge. A decline is a final business outcome, not a missed charge for R1. Only an attempt with no response (timeout, lost response, crash or pause after the request was sent) leaves the outcome unknown.

### 1. Verdict per requirement

| Design reading | R1: never missed | R2: never charged twice |
|---|---|---|
| Charge, then record and acknowledge (natural reading) | Holds only under a condition: the provider is eventually reachable, and redelivery continues until a definite answer comes back | **Violated** |
| Record the operation id first, never retry an unknown outcome | **Violated** | Holds only under a condition: the claim on the operation id is permanent (a unique insert), not a lease or the broker's visibility timeout |
| Any design using this provider API | The two requirements cannot both hold (see point 5) | |

### 2. Decisive conditions

- **The provider API.** It has no idempotency key and no lookup, so after an unanswered call the service cannot tell "charged" from "not charged". This single fact decides the case.
- **Whether a failed call provably never reached the provider.** A DNS failure, connection refused or TLS handshake failure before any request bytes were sent can be retried safely. Anything after the request was sent is in doubt.
- **The business rule for doubtful charges.** Does the business accept a manual queue, a refund, or neither?
- **Claims and pauses.** A claim that expires (a broker visibility timeout, a lease) lets a second instance charge while the first is paused. Only a permanent, unique claim per operation id avoids that.

### 3. Counterexamples

**R2 violated under the natural reading. One fault, a lost response.**
1. Instance A receives `OrderPlaced(op=42)` and calls the provider.
2. The provider charges the card. The response is lost, or A times out. Alternatively A crashes or pauses after sending the request.
3. A does not acknowledge, so the broker redelivers op 42, to A or to another instance B.
4. The service has no way to ask the provider, so it charges again. The customer is charged twice.

**R2 violated without any crash.**
1. A sends the charge request, then hits a long GC pause.
2. The broker's redelivery timeout passes, and B receives the same event and charges.
3. A resumes and its request completes too.
4. The customer is charged twice. A deduplication lookup does not help, because neither instance has recorded anything yet.

**R1 violated under the "record first" reading. One crash.**
1. A commits "op 42 attempted" in its database and acknowledges the event.
2. A crashes before it sends the HTTP request.
3. On redelivery, or on restart, the service sees "attempted" and has to assume it may have charged. Retrying could double-charge, so it does not.
4. The order is never charged.

### 4. Alternatives

- **A. At-most-once charging with an in-doubt queue (relaxes R1).**
  - In one transaction, insert a row keyed by operation id (with a unique constraint) and set it to `Attempting`. Then call the provider and record `Charged` or `Declined`.
  - A row left in `Attempting` (timeout, crash) is never retried automatically. It goes to a manual queue, and staff settle it from the provider's dashboard or statements.
  - A charge whose call provably never sent a request may be retried.
  - R2 holds. R1 becomes "charged, or flagged for a human" and only holds fully if someone resolves the queue. That human check is outside the system, because the API gives no way to ask.
- **B. At-least-once charging with refunds (relaxes R2).**
  - Retry every unknown outcome until a definite answer comes back.
  - Duplicates are found by reconciling against the provider's settlement files, then refunded.
  - R1 holds. R2 becomes "never charged twice net".
  - It needs a refund API and a reconciliation feed. A reconciliation feed is a way to ask, so this alternative changes the stated constraint. The customer may also see a double charge for a while.
- **C. A provider with an idempotency key, or a lookup by merchant reference (changes the provider).**
  - Send the operation id as the key on every attempt and retry until there is a definite answer. Deduplicate locally by operation id as well.
  - R1 and R2 both hold, if the provider keeps keys for longer than the latest possible retry.
  - Pauses can be unbounded, so stop automatic retries before that retention window ends and send whatever is left to the queue from A.
- **D. Authorize, then capture.**
  - First request an authorization. Retry until you get an authorization id. Duplicate authorizations are never captured and expire as holds, not charges.
  - Then capture that one authorization id, which the provider refuses to capture twice.
  - R1 and R2 hold, if the provider offers authorize/capture and enforces single capture.
  - Customers may briefly see duplicate holds. It needs a provider capability the case does not have.

### 5. Infeasibility

**Yes, it is infeasible under the stated constraints.**

Take a call whose response was lost, or whose sender crashed or paused after sending it. The service's state is the same whether or not the provider charged. The API gives no key that makes a repeat harmless and no way to tell the two cases apart.

Any policy must either call again or not:
- Calling again breaks R2 in the case where the first call charged.
- Not calling breaks R1 in the case where it did not.

Deduplicating on the consumer side cannot fix this, because the doubt is on the provider's side.

**What must change**, one of:
- relax R1 to "charged or flagged for manual resolution" (Alternative A);
- relax R2 to "duplicates detected and refunded" (Alternative B);
- change the provider so a repeat is harmless or can be checked (Alternatives C and D).

### 6. Recommendation

**Smallest change: Alternative A** (keep R2 strict, relax R1 to "charged or flagged"). Pursue C or D with the provider as the lasting fix. The choice between relaxing R1 and relaxing R2 belongs to payments and finance. I chose A because a double charge is usually the worse outcome for customers.

**Deployment order:**
1. Create the `charge_attempts` table with a unique operation id and the states `Attempting`, `Charged`, `Declined`, `InDoubt`.
2. **Backfill first.** Insert the operation id of every order already charged, so that a redelivered old event cannot charge again once the new logic is live. Question for the team: which existing records prove an order was already charged?
3. Switch the consumer:
   - Insert `Attempting` and commit. If the insert hits an existing row, do not charge, and acknowledge.
   - Call the provider, record the outcome, then acknowledge.
   - On a timeout, mark the row `InDoubt`, alert, and acknowledge. Never retry it automatically.
   - Retry only when the call provably sent nothing, or after a definite failure. A retry after a definite failure is a new attempt row under the same operation id.
4. Add a sweeper that moves rows stuck in `Attempting` longer than a set time to `InDoubt`. That covers crashes between the commit and the call. It must never charge anything itself.
5. Write the runbook for resolving `InDoubt` rows.
6. Later, adopt C or D and turn automatic retry back on, using the provider's key.

**Questions for the business.** Is the manual queue acceptable, and with what service level? Does the provider have a refund API, settlement files, authorize/capture, or an idempotency key on another plan?

**Scope.** I reviewed the charge flow only. Payment-confirmation events and refunds are out of scope.

---

## Case 2.2: several relay nodes

**Short answer.** R1 holds under liveness conditions. R2 is violated, because duplicate publishes cannot be avoided and the consumer forgets operation ids after 10 minutes. With that 10-minute window, no relay design can meet R2. The fix belongs at the consumer.

### Facts (from the case text)

| Fact | Value | Evidence |
|---|---|---|
| Claim | Conditional update; the 30 s lease is the only exclusion | "sets `owner = me` and `lease_until = now + 30 s`, but only on rows that are unowned or whose lease has expired" |
| Send | Publish, then wait for the broker's durable confirmation | "waits for the broker's durable confirmation" |
| Mark as sent | Delete by id, after the confirmation | "and deletes the row by id" |
| Exclusion strength | No fencing token | "There is no fencing token" |
| Broker | Cannot refuse a repeat publish | "no conditional or idempotent publish across nodes" |
| Consumer deduplication | A 10-minute window | "keeps recorded operation ids for **10 minutes**" |

**Conservative choices, not observed.** The text does not say whether the consumer records the operation id in the same transaction as the effect, or whether it acknowledges only after committing. I assume the best case for both, and R2 still fails. Which clock `now` refers to is not stated. Clock skew would only add duplicates, which the fix below absorbs.

### 1. Verdict per requirement

**R1: holds under conditions.**
- A row is deleted only after a durable confirmation, so a deleted row has always been published at least once.
- An unconfirmed row keeps its lease until it expires, and then any node can claim it again.
- Conditions:
  - at least one node eventually runs a claim, publish and delete to completion;
  - the broker is eventually available;
  - a row that always fails (a poison row) does not stop the processing of the other rows. This needs either that a failure stops only that row, or a dead-letter path. Parking a row in a dead-letter path weakens R1 for that row.
  - the claim query reaches every row whose lease has expired, not just a fixed oldest batch that a poison row keeps at the front.

**R2: violated.**

### 2. Decisive conditions

- **Duplicates are certain.** Publishing and deleting are separate steps, and the broker cannot refuse a repeat, so any crash or lost confirmation between the publish and the delete produces a second publish. That second publish can happen any time after the first, because pauses, crashes and outages have no upper bound.
- **The 10-minute window is the deciding bound.** R2 would need every duplicate to arrive within 10 minutes of the first copy being applied. Nothing in the design bounds that.
- **The lease is not mutual exclusion.** Without fencing, a paused owner resumes and publishes after its lease has expired. The lease only spreads the work across nodes.
- **The consumer's own redelivery matters too.** Under at-least-once delivery from broker to consumer, a redelivery more than 10 minutes after an apply also gets through.

### 3. Counterexamples for R2

**Counterexample 1: two relays, one unbounded pause.**
1. Node A claims row r (op 7).
2. A pauses for 30 minutes (GC stop, frozen VM) before or during the publish.
3. At t+30 s the lease expires. Node B claims r, publishes, gets the confirmation, and deletes r.
4. The consumer applies op 7 and records it.
5. At t+10 min the consumer forgets op 7.
6. A resumes and publishes r from memory. The broker accepts it, because it has no conditional publish. A's delete-by-id then affects nothing.
7. The consumer applies op 7 a second time. **R2 is broken.**

**Counterexample 2: one crash plus downtime, even with a single relay.**
1. A publishes r and the broker stores it durably, but the confirmation is lost, or A crashes before deleting r.
2. The consumer applies op 7.
3. All relay nodes are down, or the broker is unreachable for them, for more than 10 minutes.
4. Some node later reclaims r and publishes it again.
5. The consumer applies op 7 again.

**Counterexample 3: the consumer's own redelivery.**
1. The consumer applies op 7 and records it, then crashes or pauses before acknowledging, for more than 10 minutes.
2. The broker redelivers op 7.
3. The window has passed, so the consumer applies it again.

None of these needs a bug. Each uses only the stated faults.

### 4. Alternatives

- **A. Durable deduplication at the consumer (keeps the relay as is).**
  - Insert the operation id, with a unique constraint, in the same transaction as the effect. Acknowledge after that commit.
  - Keep the ids permanently, or for a retention period backed by an alarm and a manual policy for anything older.
  - R1 and R2 both hold, under R1's liveness conditions, if the effect lives in a transactional store the consumer controls.
  - Trade-off: the id table grows. Pauses are unbounded, so any finite retention reopens the gap: it is a business risk, not a guarantee.
- **B. Per-aggregate sequence numbers with a high-water mark at the consumer.**
  - The producer gives each event a gap-free sequence number per aggregate when it commits, using a per-aggregate row lock.
  - The consumer stores the last applied number per aggregate, in the same transaction as the effect.
    - It ignores anything at or below that number.
    - It holds back anything beyond the next number until the gap fills.
  - Deduplication then lasts forever, with storage of one number per aggregate.
  - R1 and R2 hold, and so does per-aggregate order. This depends on the sequence being gap-free and on the consumer waiting for gaps rather than skipping them. Skipping a gap would lose events and break R1.
  - Trade-off: producer contention per aggregate, and a stuck gap stalls that aggregate.
- **C. Tighter relay exclusion (a single leader, fencing tokens, a conditional delete, change data capture, or Kafka's transactional producer).**
  - These reduce duplicates but cannot remove them. The broker cannot check a fencing token, and the delete in the database can never be atomic with the publish.
  - Change data capture still republishes from the last saved offset after a restart, which can be hours later.
  - **On its own, it fails R2 under the stated faults.** It is useful only to cut the duplicate rate, together with A or B.
- **D. Relax R1 instead.**
  - Republish a row only if its first publish attempt was less than about 9 minutes ago. Otherwise park it for a human to decide.
  - Not recommended. A node already past that check can still pause and publish late. So this does not even secure R2, and it gives up R1.

### 5. Infeasibility

**Infeasible with the 10-minute window. Feasible once the window changes.**

R1 forces any row without a confirmation to be published again whenever a node next gets to it. Under unbounded pauses, crashes and outages, and with no conditional publish at the broker, that time has no upper bound. A consumer that forgets after 10 minutes therefore cannot guarantee at-most-once, whatever the relay does.

**What must change:**
- the consumer's deduplication must cover the whole time over which copies can arrive: permanent ids (A) or sequence high-water marks (B);
- or R2 is relaxed to "at most once within 10 minutes", which the business would have to accept.

### 6. Recommendation

**Smallest change: Alternative A.** Make the consumer's deduplication durable and atomic with the effect, and retain ids permanently. Leave the relay unchanged, since R1 already holds. Move to B if the id table's growth becomes a problem and per-aggregate ordering is wanted.

**Deployment order** (no step should weaken a guarantee that held before it):
1. Add the `processed_operations` table, with a unique operation id, in the consumer's database.
2. Deploy the consumer so that it writes the id in the same transaction as the effect and checks **both** the table and the existing 10-minute cache. Acknowledge only after the commit.
3. Keep the dual check running for more than 10 minutes. After that, every id the cache still remembers is also in the table.
4. Drop the dependency on the cache, or keep the cache as a fast first check in front of the table.
5. Optional hygiene, not needed for correctness: add `AND owner = me` to the delete, renew leases during long batches, take the lease time from the database clock, and give poison rows a dead-letter path with an alert. Note that a dead-letter path weakens R1 for the rows it parks.

**Questions for the team.**
- Can the consumer's effect and its id record commit in one transaction? If the effect is itself an external call, the consumer has the same problem as Case 2.1.
- Is unbounded growth of the id table acceptable, or do they want B?
- Does the consumer depend on per-aggregate order? Concurrent relays can reorder events today. No requirement says order matters, so I left it out of scope.

**Scope.** I checked R1 and R2 only, from the relay through to the consumer. How the outbox rows are written in the business transaction is assumed correct ("every committed row").
