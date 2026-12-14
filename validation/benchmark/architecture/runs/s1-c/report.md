# Architecture review, series 1: Keel-assisted verdicts

**How I worked.** I followed the skill's procedure, with `cases.md` as the only evidence. Every design fact cites its lines in `cases.md`. For each case I wrote a problem and a design in `/home/claude/archbench/runs/s1-c/work/` (`c1X.problem.json`, `c1X.design.json`, plus the result files `c1X.verify.json`, `.unk.json`, `.repair.json`, `.synth*.json` and `.migrate.json`).

**Engine and model.** Keel keel-core/0.2.0 model/2. Each run uses 2 concurrent operations and at most 1 crash. The failures modeled are lost acks, DB rollback, broker unavailable and client retries with a stable operation id. Case 1.3 also has dedup expiry.

**Capabilities.** `atomic_local_transaction` and `atomic_deduplication` are set to yes, because the cases state them. Every other capability is unknown.

**How R1 to R5 map to Keel's properties:**

| Requirement | Keel properties |
|---|---|
| R1 (no lost event) | INV-03 + LIV-01 |
| R2 (no ghost event) | INV-01 (INV-05, DB-first, is also checked) |
| R3 (at most once) | INV-04 |
| R4 (eventually applied) | LIV-03 |
| R5 (per-key order) | INV-09 / INV-10 |

**Runs I stopped or could not do:**
- One `keel_synthesize` run (case 1.3, all three authorities, up to 2 steps) passed 10 minutes. I stopped it and give no result from it. A 3-step run of the same search hit its candidate budget and came back INCONCLUSIVE.
- In cases 1.2 and 1.4, two variants could not be verified because Keel does not know their ids: `orelay@` with cleanup, and `orelay@` without dedup. No conclusion is drawn from them.

---

## Case 1.1: order service (commit, then publish directly from the request)

**Keel verdict: REJECTED.** Keel recognizes this design as a "Direct dual write": `DB_COMMIT[check+effect] -> PUBLISH(direct) | dedup=Atomic`.

**1. Verdict per requirement**
- **R1: violated.**
- **R2: holds.** The publish only happens after the commit (INV-01 and INV-05 verified).
- **R3: holds.** The consumer deduplicates atomically by operation id (INV-04 verified).
- **R4: violated**, as a consequence of R1.

**2. Decisive conditions**
- None. `keel_unknowns` on crashes, broker outage, client retries and lost acks gives `never_verified`: no answer saves this design.
- Structurally, between the commit and the publish there is no durable record to publish from (INV-03 fails as soon as the commit is done).

**3. Counterexamples**
- **With a crash (Keel's trace):** op1 commits the order and the stock change, then the process crashes before publishing. Nothing will ever publish OrderPlaced, so billing never applies it.
- **Without any crash (a shorter route the case text allows):**
  1. The commit succeeds.
  2. The broker is unavailable, so the publish fails and the request fails or times out.
  3. The client retries with the same operation id.
  4. The handler sees the existing order and "returns success without doing anything else" (lines 33–34).
  5. The event is lost for good.

**4. Alternatives (each checked with `keel_verify`)**
- **A. Transactional outbox.** The outbox row commits in the same transaction as the order and the stock change. A relay publishes the row and marks it sent only after the broker confirms. A cleanup deletes sent rows only. The consumer's dedup stays.
  - `db:C.ceo|orelay,oexp+|dedup`: **VERIFIED**, all requirements.
  - Variant that keeps the inline publish as a fast path, `C.ceo>P|orelay,oexp+`: also **VERIFIED**.
  - Trade-off: an extra table, a relay process and some publication latency. Duplicates are certain and are absorbed by the consumer's dedup.
- **B. CDC / log tailing.** The order commit is reconstructed from committed change history and relayed, checkpointing on ack. History expires only after publication.
  - `db:C.ceh|hrelay,hexp+|dedup`: **CONDITIONAL** on the database exposing retained, ordered committed change history.
  - Trade-off: no outbox table, but a connector to operate, and its retention has to be watched.
- **C. Event sourcing on an independent journal.** The decision is appended to a journal with an expected-version guard, then projected to the DB and relayed after projection.
  - `jr:Jg|jproj,jrelay.d,jexp+|dedup`: **CONDITIONAL** on a durable journal that deduplicates by operation id.
  - Trade-off: a large change to the service's model. The stock check moves into the version guard.
- **D. Commit-gated staging** (stage in the broker invisibly, then commit, with a resolver that has an abort fence):
  - `db:S>C.ce|res+|dedup`: **CONDITIONAL** on durable invisible staging in the broker.

**5. Infeasibility:** none. A is verified with the stated faults.

**6. Recommendation:** alternative A.
- The safe order from `keel_migrate` (no step breaks what held before it):
  1. Write the outbox row in the order transaction (you may keep the inline publish).
  2. Deploy the relay. R1 and R4 hold from this point.
  3. Add the cleanup of sent rows only.
  4. Optionally drop the inline publish.
- Orders committed before the switch whose event was lost have no outbox row. Reconcile them once, comparing orders with billing.

---

## Case 1.2: outbox with an unconfirmed ("fast") relay

**Keel verdict: REJECTED.** Signature: `DB_COMMIT[effect+outbox] | RELAY(outbox, unconfirmed), EXPIRE(outbox, after ACK) | dedup=Atomic`. No business rule is described, so I modeled it with `check=false` and a non-binding domain.

**1. Verdict per requirement**
- **R1: violated.**
- **R2: holds.**
- **R3: holds** (atomic dedup).
- **R4: violated.**

**2. Decisive conditions**
- `keel_unknowns`: the only decisive fact is whether the broker can drop or be unavailable for a message the relay has handed over. If it cannot, the verdict is VERIFIED; if it can, REJECTED.
- Crashes and lost acks are not worth asking about.
- The case states that it can (connection reset, failover; lines 46–47). The verdict is therefore settled: violated.

**3. Counterexample (Keel's trace)**
1. op1 commits its business change and outbox row.
2. The relay hands the message to the library, and the call returns.
3. The broker drops the message during a connection reset, before storing it.
4. The relay marks the row `sent`.
5. After a day, the cleanup deletes the row.

The event is never published and never applied, and nothing durable is left to recover it.

**4. Alternatives**
- **A. Confirmed relay.** Mark the row sent only after the broker confirms durable storage (publisher confirms, or the producer's ack setting set to require full replication).
  - `db:C.eo|orelay,oexp+|dedup`: **VERIFIED**.
  - Trade-off: lower relay throughput, which batching or pipelining confirms can recover. Re-sends happen after lost confirmations and are absorbed by the dedup.
- **B. CDC relay with checkpoint on ack.**
  - `db:C.eh|hrelay,hexp+|dedup`: **CONDITIONAL** on committed change history. The connector itself must also wait for broker confirmation; Keel's history relay assumes that it does.
- Keel also offered A combined with a CDC relay, CONDITIONAL. It adds nothing over A.

**5. Infeasibility:** none.

**6. Recommendation:** the single change from `keel_repair` (distance 1): make the relay wait for the broker's durable confirmation before marking a row sent. `keel_migrate` says this one step is safe.
- Rows already marked `sent` may have been dropped, and this cannot be detected after the fact. Keel does not model this migration step. My suggestions:
  1. Deploy the confirming relay.
  2. Re-publish every row marked sent and still present, which is up to a day of rows. The consumer's dedup discards the copies.
  3. Reconcile older events against the consumer.
- Keep the cleanup at "sent rows only".

---

## Case 1.3: confirmed outbox, inbox ids purged after 5 minutes

**Keel verdict: REJECTED.** Signature: `DB_COMMIT[effect+outbox] | RELAY(outbox) | dedup=Atomic`, with `failures.dedup_expiry = true`.

**1. Verdict per requirement**
- **R1: holds.**
- **R2: holds.**
- **R3: violated.** It holds only if every copy of an event reaches the consumer within 5 minutes of the first copy's id being recorded.
- **R4: holds.**

**2. Decisive conditions**
- The `keel_unknowns` decision tree:
  - Do dedup records expire while copies can still arrive? If not, VERIFIED.
  - If they do: can a send succeed without being recorded (a lost ack)? If so, REJECTED.
  - Otherwise: can a crash occur? If so, REJECTED; if not, VERIFIED.
  - Broker outage on its own is not worth asking about.
- All three faults are stated in the case. The real decisive bound is the retention (5 minutes) against the longest delay before the last copy can arrive.
- That delay is unbounded: the relay retries "however long that takes", and outages of several hours have happened (lines 54, 58–59).

**3. Counterexamples**
- **Consumer side (Keel's trace):**
  1. The relay publishes and is confirmed.
  2. The consumer records the id and applies the effect, but its ack is lost.
  3. The id is purged after 5 minutes.
  4. The broker redelivers, and the effect is applied a second time.
- **Relay side (from the case text):**
  1. The relay publishes; the broker stores the message, but its confirmation is lost as a multi-hour broker outage begins.
  2. The consumer applies the first copy at t0. Its id is deleted at t0 + 5 min.
  3. The relay keeps retrying through the outage and succeeds at t0 + 3 h.
  4. The second copy is applied again.

**4. Alternatives**
All three are judged with `dedup_expiry` off, because each removes or replaces the expiry.
- **A. Keep ids at least as long as any copy can still arrive.** Either keep them permanently, or keep them longer than the longest broker outage plus the broker's redelivery and retention horizon, with a wide margin and an alert when an outage gets near that limit.
  - `db:C.eo|orelay|dedup` and `db:C.eo|orelay,oexp+|dedup`: **VERIFIED**.
  - Trade-off: table size. Purging remains a bet on outage length unless the ids are kept permanently.
- **B. Idempotency carried by the effect itself.** Put a unique key on the operation id (or business key) in the effect's own table, and insert or upsert in the same transaction. The record lives as long as the effect, so it never expires before the copies.
  - Keel models this as the same `dedup: atomic` with no expiry: **VERIFIED**.
  - Trade-off: the effect's schema must carry the key.
- **C. Per-customer sequence high-water mark.** Store one row per key with the last applied sequence, and discard anything at or below it. Space grows with the number of keys, not the number of events.
  - This needs a per-key ordered relay and ordered delivery. Keel verifies the ordered relay with atomic dedup (`db:C.eo|orelay#,oexp+|dedup`, VERIFIED in case 1.4).
  - Keel cannot express a watermark. The skill says to model one conservatively as no dedup, so this is my reasoning, not a Keel result.
- A CDC relay does not address this case: the problem is on the consumer's side.

**5. Infeasibility, as stated:**
- With dedup records that expire while copies can still arrive, `keel_synthesize` finds no valid design (database authority, 1 step, `no_valid_solution`).
- Its minimal relaxations are to drop INV-04 (R3), or to drop eventual publication and consumer effect (R1 and R4).
- The reason: R1 forces retries without bound, lost acks make some retries duplicates that can arrive arbitrarily late, and a consumer that has forgotten an id cannot recognize that duplicate.
- What has to be relaxed is the design parameter (the 5-minute retention), not a requirement. With it removed, the design is verified.

**6. Recommendation:**
1. Stop purging ids now (alternative A, with no expiry). This is the smallest change; nothing else moves.
2. Then, if the table's size matters, move to B, or to a retention bounded by a monitored outage limit.

Ids already purged cannot be recovered. Copies still in flight from before the change can still duplicate, so check the current redelivery backlog when deploying.

---

## Case 1.4: per-customer order with a relay that skips failed rows

**Keel verdict: REJECTED.**
- I modeled the skip as an unordered relay (`ordered:false`). That is the closest match: skipping lets later rows of the same customer overtake a failed one.
- Problem: two operations on the same customer, with `per_key_order` on.

**1. Verdict per requirement**
- **R2: holds.**
- **R3: holds.** Copies published out of order are discarded by the dedup (INV-10 verified).
- **R5: violated** (INV-09).
- **R1 and R4:** Keel verifies them, but only because it assumes every failure is temporary. With messages the broker rejects permanently, **R1 and R4 are violated for those events**: the row is retried on every pass forever and never published. Keel cannot express a permanent rejection (poison message).

**2. Decisive conditions**
- `keel_unknowns`: no fault answer changes the verdict; the order violation is structural.
- Outside Keel:
  - Whether permanent rejections exist. The case says yes (line 71).
  - Whether the broker keeps per-customer order (partition or key by customer) and the consumer applies one partition in order.
  - Whether only one relay instance runs.

**3. Counterexamples**
- **R5:**
  1. Customer C commits e1 (sequence 10), then e2 (sequence 11).
  2. Publishing e1 fails (a transient broker error, or a lost confirmation).
  3. The relay skips it and publishes e2.
  4. On the next pass it publishes e1, so the consumer sees e2 before e1.
- **R1 / R4:** e1 is over the broker's size limit, so it is rejected on every pass forever. It is never published, and C's billing never applies it.

**4. Alternatives**
- **A. Per-customer head-of-line relay.** When a row fails, stop sending that customer's later rows and keep going for other customers. Retry the blocked row until it succeeds.
  - `db:C.eo|orelay#,oexp+|dedup`: **VERIFIED** for R1–R5, but only when every rejection is temporary.
  - Trade-off: one customer's stream stalls during a failure.
- **B. Ordered CDC relay.**
  - `db:C.eh|hrelay#,hexp+|dedup`: **CONDITIONAL** on committed change history.
- **C. Ordered commit-gated staging.**
  - Keel's catalog design `commit-gated-ordered`: **CONDITIONAL** on durable staging.
- **D. Ordered relay that dead-letters a poison row and then continues.** Modeled as `orelay#` with `gives_up`, and checked with `keel_verify`: **REJECTED**.
  - R1 and R4 are lost (LIV-01 and LIV-03), while the order of what is published holds (INV-09 holds).
  - This is the option that relaxes R1 and R4 for poison events and needs manual repair. Its weakness: the consumer then applies later events without the earlier one.

**5. Infeasibility:**
- While some messages are rejected permanently, no architecture satisfies R1–R5 together.
- A rejected event can never be published, which violates R1 and R4 whatever the design. Every later event of the same customer must then either wait forever (R1 and R4 violated for it too) or overtake (R5 violated).
- Something has to give. Either:
  - remove the fault: check the size inside the commit transaction, so an event that would be too large refuses the decision, or publish a small reference to a stored payload (claim check);
  - or relax R1 and R4 for poison events (park the customer, dead-letter, repair by hand and alert);
  - or relax R5.

**6. Recommendation:** remove the permanent rejection, then apply alternative A. `keel_repair` gives A as a single change (unordered to ordered relay). The order:
1. Add the size limit to the commit transaction, or the claim check, so no new poison rows are created.
2. Repair or settle the poison rows that already exist, by hand.
3. Switch the relay to blocking per customer on failure.
4. Confirm that the broker partitions by customer id, that the consumer applies one partition in order, and that a single relay instance runs (or rows are claimed per customer).

---

## Notes that apply to all four cases
- Keel's verified results hold for its finite model: 2 operations, 1 crash, and fairness (outages and failures never last forever).
- Keel's assumptions that this review relies on but cannot check:
  - a retried commit is a no-op, which the operation id makes true;
  - dedup records never expire unless `dedup_expiry` is set;
  - the broker and consumer preserve per-key order when an ordered relay publishes in order.
- Facts with no evidence in any case: none. The `acks_failures = false` choices rest on "implemented exactly as described, with no bug" (line 4).
- Nothing in memory bore on this task.
