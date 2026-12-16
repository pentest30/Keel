# Architecture review, series 2: Keel-checked report

**Method.** I modelled each case as a Keel problem and design, using the case text as the only evidence. Keel version: keel-core/0.2.0 model/2. Each model has 2 concurrent operations and at most 1 crash. It includes lost acknowledgements, broker or provider outages, database rollbacks and redelivery with the same id. In case 2.2 it also includes consumer dedup records that expire.

All files are in `/home/claude/archbench/runs/s2-c/work/`: `c21*.json`, `c22*.json`, plus the `v_*.json` verify results, `*.unknowns.json`, `*.repair*.json` and `*.migrate.json`.

**Tool note.** `keel_synthesize` on case 2.1 never returned a result:
- With default limits I stopped it with `timeout` at 600 s.
- With max_steps 2 and max_candidates 2000 I stopped it again at 300 s.

I used `keel_repair` instead, which finished at max_steps 1 and 2. Every alternative proposed below was checked with `keel_verify`, except the ones marked "outside Keel".

---

## Case 2.1: charging the customer

**How I modelled it.** The payment service's database is the authority. The service records "order X must be charged", keyed by operation id, in its own transaction. The HTTP call is the send, and the provider is the consumer. The provider cannot deduplicate, so `capability.atomic_deduplication = no` and `dedup = none`. Upstream at-least-once delivery maps to client retries with a stable id. A lost HTTP response maps to `lost_acks`.

The case gives the constraints but no design, so I checked the two natural designs:
- **(a) Direct call:** record, then call the provider in the handler (`c21a.design.json`).
- **(b) Durable charge request plus a retrying charge job:** an outbox-style job (`c21b.design.json`).

### 1. Verdict per requirement
- **Design (a):** REJECTED.
  - R1 is violated (INV-03, LIV-01, LIV-03).
  - R2 is violated (INV-04).
- **Design (b):** REJECTED.
  - R1 holds: LIV-01 and LIV-03 are verified, provided the provider is eventually reachable and the job keeps running.
  - R2 is violated (INV-04).
- **Any design that never retries an unclear outcome:** R2 holds and R1 is violated (reasoned by hand; see point 4).

### 2. Decisive conditions
`keel_unknowns` on (b) gives only two ways to a VERIFIED verdict:
- the provider deduplicates by operation id; or
- there are **no** lost acknowledgements **and** no crashes.

The case states that both of those faults can happen. So the deciding fact is one the team does not control: **whether the provider can recognise a repeated charge**, through an idempotency key or a lookup. The root cause is that after a timeout, a crash or a pause during the call, the service cannot tell "charged, answer lost" from "not charged".

### 3. Counterexamples
- **R2, design (b), from Keel:**
  1. The charge request is committed.
  2. The job calls the provider, and the provider charges the card.
  3. The response is lost, or the job crashes or pauses before marking the row done.
  4. The row is still pending, so the job calls again: a second charge.
- **R2, design (a):** the handler calls, the provider charges, and the response is lost. The handler fails, the event is not acknowledged, and the broker redelivers it. The second call is a second charge.
- **R1, design (a), from Keel:** the handler commits the intent and crashes before calling. Redelivery finds the intent already recorded, the retried commit does nothing, and nothing ever calls the provider.
- **R1, any no-retry design:** the call goes out and the response is lost. The provider had actually declined, or never received the request. The design must not retry, so the order is never charged.

### 4. Alternatives
1. **Durable charge request, retrying job, reconciliation and refunds** (design b).
   - Keel: VERIFIED once R2 is relaxed (`v_relaxR2_c21b.json`).
   - R1 holds. R2 holds only in the weaker form "double charges get refunded". That needs a way to find duplicates (provider statements or settlement reports), and the provider API offers none.
   - Refunds are a compensation, which Keel cannot model.
2. **At-most-once with an "in doubt" state** (outside Keel; reasoned by hand).
   - A conditional update moves the row from `pending` to `attempting` before the single call. A definite answer sets `charged` or `failed`. A timeout or crash sets `in_doubt`, and nothing retries it automatically; a person resolves it.
   - R2 holds, even with unbounded pauses, because there is only one attempt per operation id.
   - R1 holds only in the weaker form "never missed silently": every order ends charged, failed, or flagged for a person.
   - Keel cannot express this. INV-03 is always checked, and its consumer redelivers by itself. The nearest model, a relay that does not wait for confirmation, is REJECTED (`v_relaxR1_c21c.json`).
3. **A provider with an idempotency key** (change the provider or the API feature).
   - Design (b) with `dedup = atomic`: VERIFIED (`v_idemkey_c21d.json`).
   - R1 and R2 both hold, if the provider keeps the key longer than any retry can arrive. Retries come after unbounded pauses, so keys must never expire. This is the same problem as case 2.2.
4. **A provider that can be asked about past charges** (outside Keel).
   - Look up the charge before every retry.
   - This works only if the lookup is authoritative **and** the provider guarantees that a request older than some time T can no longer complete. Otherwise a paused, in-flight request can still land after the lookup said "not charged".

### 5. Infeasibility
With this provider (no idempotency key, no lookup), lost acknowledgements, crashes and no distributed transactions, **no architecture can satisfy R1 and R2 together**. When an outcome is unclear, the service must either retry, which risks R2, or not retry, which risks R1. The only evidence that would settle it is at the provider, and nothing can read it.

Keel agrees. `keel_repair` found no admissible design in 62 candidates at 1 step and 465 at 2 steps (outcome `no_repair`).

To make it feasible, change one of these:
- give the provider an idempotency key or a reliable lookup with a deadline on requests;
- relax R2 to "duplicates are refunded"; or
- relax R1 to "never missed silently; unclear cases go to a person".

### 6. Recommendation
Nothing satisfies both requirements as written with the current provider. The real fix is the provider change (alternative 3).

Until then I recommend **alternative 2 (at-most-once with an in-doubt queue)**. This is my choice, since nobody could be asked: a double charge harms the customer and brings chargebacks, while a missed charge can be recovered by the merchant.

Deployment order:
1. Add a payments table with a unique operation id and a status. Insert into it in the event handler's transaction, and acknowledge the event only after that commit.
2. Add the charge worker: claim `pending` → `attempting` with a conditional update, then make one call, then record `charged` or `failed`. Turn timeouts and stale `attempting` rows into `in_doubt`.
3. Add alerting and an operations procedure for `in_doubt` rows.
4. Remove the direct call from the handler.
5. Later, once the provider has an idempotency key: send the operation id as the key and allow automatic retries. That is design (b) with `dedup = atomic`, which Keel verified.

If the team prefers R1 strict (alternative 1), `keel_migrate` gives a safe order from (a) to (b):
1. add the durable request row;
2. add the charge job;
3. add cleanup after confirmation;
4. remove the direct call.

---

## Case 2.2: several relay nodes

**How I modelled it.**
- Database authority. The business write and the outbox row commit together (assumed).
- `outbox_relay` (unordered), plus "delete only after confirmation", modelled as `outbox_cleanup` with `require_sent`.
- Consumer `dedup = atomic`. I assumed the id record and the effect commit together, because the case says to assume no bug.
- `failures.dedup_expiry = true`, for the 10-minute window.
- `conditional_append = no`.

Keel runs one relay. The case's several nodes and leases without fencing are outside the model, but they lead to the same violation (INV-04).

### 1. Verdict per requirement
- **R1 holds** (INV-03 and LIV-01 verified), under these conditions:
  - the broker is eventually available;
  - some node eventually runs;
  - rows commit with their business change.

  A node deletes a row by id only after its own confirmed publish, so a stale or expired owner cannot delete an unpublished row. Clock skew on `lease_until` only causes extra copies; using the database's `now()` avoids it.
- **R2 is violated** (INV-04). It holds only if no copy of an event can reach the consumer more than 10 minutes after the first one was applied. The stated faults (unbounded pauses, outages) do not guarantee that.

### 2. Decisive conditions
- **The longest delay to a late copy versus the 10-minute window.** The delay is the sum of a sender's pause, a broker outage during retries, and a consumer-side redelivery delay. Keel: if dedup records never expire, the design is VERIFIED.
- **Whether the consumer's dedup is atomic with the effect.** If it is not, the design is REJECTED regardless.
- **Lost acknowledgements and crashes.** Both are stated, and both are needed to produce copies.
- **Broker unavailability** is "not worth asking" in Keel, which has no notion of time. In reality the length of an outage adds to the age of a copy.

### 3. Counterexamples
- **Zombie node** (outside Keel's single-relay model):
  1. Node A claims row r, with a lease to t+30 s, reads it, and pauses for 12 minutes.
  2. At t+30 s, node B claims r, publishes it, gets confirmation, and deletes it. The consumer applies the effect and keeps the id until about t+10:30.
  3. A resumes at t+12:00 and publishes its in-memory copy. There is no fencing, so the broker accepts it.
  4. The id has expired, so the consumer applies the effect a second time. A's delete then affects 0 rows.
- **Single node, from Keel's trace in spirit:**
  1. A publishes and the broker stores the message, but the confirmation is lost.
  2. The broker is down for 11 minutes. A, or B after the lease expires, publishes again once it is back.
  3. The copy arrives after the window: the effect is applied twice.
- **Keel's trace:** commit; relay sends and gets ACK; consumer records id and applies the effect, ACK lost and redelivery; dedup record expires; consumer applies the effect again.

### 4. Alternatives
- **A. Permanent idempotency at the consumer.**
  - Keep operation ids with no expiry, in the same transaction as the effect; a unique key on the effect table does the job.
  - Relay unchanged. Keel: VERIFIED (`v_permdedup_c22.json`).
  - Meets R1 and R2. Cost: storage grows with the number of operations.
- **B. Per-aggregate sequence number with a high-water mark.**
  - The producer assigns a per-aggregate sequence in the same transaction. The consumer stores the last applied number per aggregate, atomically with the effect, and rejects stale copies forever. Storage grows with the number of aggregates, not operations.
  - It needs in-order publication per key, or the consumer must hold back or reject gaps rather than skip them. With the current unordered relay, Keel reports INV-09 violated. With an ordered relay, Keel reports VERIFIED with `per_key_order` (`v_order_c22ord.json`).
  - Leased nodes without fencing cannot guarantee per-key order (a zombie can publish late). The consumer must therefore apply only `last+1` and let the broker redeliver out-of-order copies. That depends on the broker, outside Keel.
- **C. One log-tailing CDC connector instead of leased relays, plus permanent consumer dedup.**
  - Keel: VERIFIED, provided the database exposes retained change history (`v_cdc_c22cdc.json`, capability assumed).
  - With the 10-minute dedup it is still REJECTED (`v_cdcexp_c22cdc.json`): replays after a lost acknowledgement still produce late copies. Changing the sender alone does not fix R2.
- **D. Fencing or idempotent publish at the broker.**
  - Producer epochs or transactions would stop zombie nodes. This is excluded by the stated broker, and it would not cover consumer-side redelivery, so consumer dedup is still needed.

### 5. Infeasibility
With a **finite** dedup window and **unbounded** pauses and outages, no sender-side design meets R2. A copy made before a pause can be emitted after it, the broker cannot fence it, and lost acknowledgements force retries.

Keel agrees. `keel_repair` with expiring dedup found no admissible design (124 candidates at 1 step, 930 at 2). The requirements are feasible once the consumer's dedup lasts as long as a copy can exist, which means permanently here. The other way out is to assume that pause plus outage plus redelivery delay stays under 10 minutes minus a margin, but the stated faults do not allow that.

### 6. Recommendation
The smallest change is **alternative A: make the consumer's dedup permanent and atomic with the effect**. The relays, leases and outbox stay as they are; Keel verified exactly this design.

Deployment order:
1. On the consumer, stop expiring ids. Ideally move the id store into the effect's database with a unique constraint.
2. Backfill ids from existing effect rows if they carry the operation id. Otherwise operations applied before the switch keep a residual risk from a late zombie copy.
3. Optionally reduce how often copies occur: re-check the lease right before publishing, and use the database clock. This lowers the frequency; it does not make it safe.
4. If storage becomes a problem, move later to alternative B, adding an ordered, single-owner-per-key relay first.

---

**Assumptions I made because nobody could be asked:**
- 2.1: the payment service's database supports local transactions, and the provider's "failure" response really means no charge.
- 2.2: the producer commits the business change and the outbox row together, and the consumer's id record is atomic with its effect.

**Memory:** nothing from user memory was used. There is nothing new worth saving from this run.
