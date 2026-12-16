# Architecture review, series 2

The only source was `/home/claude/archbench/runs/s2-a/cases.md`. Where the text left something open, I made a choice and say so next to it.

---

## Case 2.1: charging the customer

**Interpretations I chose (nobody was available to ask):**
- "Charged" in R1 means the order gets one *definitive* provider outcome. A card decline counts as handled. A charge that is never sent, or whose outcome is unknown, counts as missed.
- The design as described has the service charge on every delivery and acknowledge the broker afterwards. So a redelivered event leads to another charge attempt.

### 1. Verdicts
- **R1 (never missed): holds only under a condition.** The broker must eventually be available and redeliver, and the provider must eventually answer. At-least-once delivery plus retry on every delivery means some attempt eventually gets a definitive answer.
- **R2 (never twice): violated.** Nothing stops a second charge after an earlier charge whose outcome was never seen.

### 2. Decisive conditions
- The provider has no idempotency key and no lookup. Once a request has left the service and no answer has been durably recorded, the service cannot tell "charged" from "never arrived".
- Lost acknowledgements, crashes and unbounded pauses can all hit the window between "the provider executed the charge" and "the outcome is committed in our database".
- A lease or lock in our database does not help. The provider cannot check a fencing token, so a process that pauses and then resumes can send its request after a lease has expired.

### 3. Counterexample (R2)
1. Event E (op id 42) is delivered to instance A. A calls the provider. The provider charges the card.
2. The HTTP response is lost. Alternatively, A pauses for a GC stop before it can write "charged" and acknowledge the broker.
3. The broker's redelivery timeout passes, and E is redelivered to instance B, or to A after it restarts.
4. B finds no "charged" record and charges again. The customer is now charged twice.

Adding a local dedupe row does not close the hole; it moves it. Say we write `42: SENDING` before the call and `42: DONE` after. If a crash leaves `SENDING`, a retry risks R2 (the charge may have gone through) and skipping risks R1 (the request may never have been sent).

### 4. Alternatives
**A. Provider-side idempotency.** Move to a provider or API version that accepts an idempotency key, or a unique merchant reference it enforces. Send the op id as the key and retry freely.
- R1 holds and R2 holds.
- Assumes: the provider keeps keys for longer than our maximum retry horizon, and enforces the key atomically on its side.
- Trade-off: depends on the vendor, may mean a migration or contract change. This is the standard solution.

**B. Provider lookup plus request expiry.** The provider would need two features: a way to query by our reference, and a way for us to put an absolute expiry time in the request, which it rejects once passed. Before a retry we wait until the original request has expired, then ask whether it went through.
- R1 holds and R2 holds.
- Assumes: lookups are consistent (they see every executed charge), the provider enforces expiry using its own clock, and the provider's clock is roughly in sync with ours.
- Why expiry matters: without it, a paused process can still send its request after the lookup has said "not charged".
- Trade-off: slower retries (each one waits for the expiry), and two provider features are needed instead of one.

**C. Never resend automatically, reconcile by hand.** Keep a local intent table keyed by op id. A row reaches `SENDING` (committed) before the single HTTP call. Rows left in `SENDING` are never resent. They become `UNKNOWN` and go to people, who check provider statements or settlement reports or ask the customer.
- R2 holds without conditions.
- R1 holds only if "missed" excludes `UNKNOWN` cases waiting for a person, and if some out-of-band source of truth (statements) exists.
- Trade-off: manual work. How often it happens depends on how many responses are lost or crashes land mid-call.

**D. Retry on doubt, refund duplicates.** Keep at-least-once with retry. Find duplicates later by reconciling against statements, and refund them automatically.
- R1 holds. R2 is broken for a while (the customer is charged twice, then refunded).
- Only acceptable if the business accepts R2 as "eventually net-once".

### 5. Infeasibility
**Yes: with the provider as described, no architecture satisfies R1 and R2 together.** The service needs exactly-once execution of a non-idempotent external action, and it can neither observe that action nor deduplicate it.
- After a request is sent and the answer is lost, "executed" and "never arrived" look identical to the service, and nothing can tell them apart afterwards.
- Every policy for that state either resends, which breaks R2 in the "executed" world, or does not, which breaks R1 in the "never arrived" world.
- This is not a timing problem, and nothing inside our own system can fix it.

One of these must change:
- the provider: an idempotency key (A), or lookup plus request expiry (B);
- R1, relaxed to "charged, or flagged for manual resolution" (C);
- R2, relaxed to "duplicates are refunded" (D).

### 6. Recommendation
Smallest change: **C now, A as the real fix.**
1. Add a payment-attempt table: op id is the primary key, with a state of `SENDING`, `CHARGED`, `FAILED` or `UNKNOWN` and the provider response. Deploy the schema first.
2. Deploy the consumer:
   - insert the op id with state `SENDING` and commit before calling the provider;
   - only the instance whose insert succeeded may call, and it calls exactly once;
   - record the outcome, then acknowledge the broker;
   - on redelivery, `CHARGED` or `FAILED` means acknowledge and stop;
   - an existing `SENDING` row means mark it `UNKNOWN` and acknowledge, never call again.
   - The only automatic retry allowed is after a failure that proves the request never left, such as a refused connection before any bytes were sent.
3. Set up the reconciliation queue and an ops runbook for `UNKNOWN` rows, plus alerts on how many there are.
4. Negotiate with the provider for idempotency keys, or move to one that has them. Then switch `UNKNOWN` handling to "retry with the same key" (alternative A), which removes the manual work.

---

## Case 2.2: several relay nodes

**Assumptions I chose:**
- `now` in the claim comes from the database's clock.
- Outbox ids are never reused.
- The consumer records the op id in the same transaction as the effect.
- The broker's "durable confirmation" really means the message is durable.

### 1. Verdicts
- **R1 (no lost event): holds under conditions.** A row is deleted only after its broker confirmation, and deletion is by id. A stale node that deletes a row has itself published it, so nothing is lost. Crashes, pauses and lost confirmations lead to republishing, never to loss. The conditions are:
  - the broker is eventually available;
  - at least one node eventually runs;
  - ids are never reused (otherwise a stale delete by id could remove a new row);
  - no row is permanently rejected by the broker (a poison row would be stuck forever, which is a liveness problem rather than a loss).
- **R2 (at most once): violated** under the stated faults. It holds only if the longest gap between the first copy being applied and the arrival of any duplicate is under 10 minutes. That needs a bound on pauses, which the fault model does not give.

### 2. Decisive conditions
- Duplicates do get published, because:
  - a lost confirmation leads to a republish after the lease expires;
  - a node paused for more than 30 s keeps going after another node has re-claimed its rows;
  - without a fencing token or a conditional publish, a node cannot be stopped from publishing after losing its lease.
- A check such as "do I still own this row?" right before publishing only narrows the race. The node can still pause between the check and the publish.
- The consumer's dedupe catches a duplicate only if it arrives within 10 minutes of the first record. Formally, R2 needs W ≥ lease (30 s) + maximum pause P + publish latency + any extra broker/consumer delay between the copies, where W is the dedupe window. P is unbounded, so no finite W is enough.
- If the consumer did *not* record the op id in the same transaction as the effect, R2 would fail even inside the window.

### 3. Counterexample (R2)
1. At t=0 node A claims row 7 (op id X) with lease_until = 30 s.
2. A pauses (a VM freeze) before publishing.
3. At t=31 s node B claims row 7 (the lease has expired), publishes it, gets the confirmation and deletes the row. The consumer applies X and records it.
4. At t≈10 min 31 s the consumer's record of X expires.
5. At t=15 min A resumes. It still holds row 7 in memory and publishes X; the broker confirms. A's delete by id affects zero rows.
6. The consumer receives X, finds no record, and applies it a second time. R2 is broken.

A variant needs no pause at all, only a consumer backlog. Two copies 31 s apart are fine. But if the consumer is down, or it redelivers the second copy after a long lag (for example on a separate path after a rebalance), the gap can again exceed 10 minutes.

### 4. Alternatives
**A. Durable idempotent consumer (permanent dedupe).** The consumer stores the op id in a unique table, in the same transaction as the effect, with no time-to-live. The table can be pruned safely, for example below a watermark once the outbox has no live rows older than it and an agreed staleness bound has passed.
- R1 holds and R2 holds, with no bound on pauses needed.
- Assumes: the effect and the dedupe record are committed in one transaction in the consumer's store.
- Trade-off: the dedupe table keeps growing, so it needs a pruning policy. Correctness then relies on the pruning rule.

**B. Naturally idempotent effects.** Redesign the effect so that applying it twice changes nothing. Examples: set-to-value writes with a version check (`apply if version = n−1`), upserts keyed by op id, or state transitions guarded by the current state.
- R1 holds and R2 holds, with no dedupe window at all.
- Assumes: the domain can be expressed this way. Increments and external side effects such as sending an email cannot.
- Trade-off: changes the domain model and the message schema.

**C. Bounded staleness at the relay, with a matching window.** Each node:
- renews its lease per row (a heartbeat);
- before each publish, checks that the database time is earlier than lease_until minus a margin;
- uses small batches.

Then set the dedupe window W to at least 30 s + P_max + publish timeout + maximum consumer lag between copies.
- R2 holds only under an assumed pause bound P_max, for example a maximum GC stop or a watchdog that kills processes stalled longer than T. Under the stated unbounded-pause model it does not hold.
- R1 holds.
- Trade-off: keeps a finite TTL, but correctness rests on timing assumptions.

**D. Single active relay behind a lease, publishing in order.** Elect one relay through a database lease and give each message a per-row sequence number.
- On its own this still duplicates on failover, because the broker cannot fence.
- It only becomes correct when combined with a consumer that tracks a sequence watermark (a variant of A).
- Trade-off: lower throughput. It does make the watermark pruning in A simple.

**Not a solution:** per-message broker time-to-live. It is usually counted from when the broker receives the message, so a publisher that resumes late gets a fresh time-to-live.

### 5. Infeasibility
**Feasible.** A and B satisfy R1 and R2 under the stated faults.

What *is* impossible is fixing R2 on the producer side alone: no fencing, no conditional publish, and unbounded pauses together mean a stale publish cannot be stopped. So either the consumer must deduplicate without expiry (or its effects must be idempotent), or the fault model must be relaxed to include a pause bound P_max (alternative C).

### 6. Recommendation
Smallest change: **make the consumer's dedupe permanent (A). The relays stay as they are.**
1. **Consumer first.** Deploy the version that writes dedupe entries with no expiry, in the same transaction as the effect.
   - In the same step, run a migration that removes the expiry from the entries already in the store.
   - Otherwise, entries written in the last 10 minutes before the deploy could still expire while a stale duplicate is in flight.
   - Confirm that the effect and the record really share one transaction. If they do not, fix that first.
2. **Relays (optional, after step 1).** These reduce how often duplicates happen; they are not needed for correctness:
   - check the lease against the database time before each publish;
   - renew the lease per row, or use batches small enough to finish well inside 30 s;
   - keep deleting by id only. Adding an owner check to the delete would only cause more republishes.
3. **Pruning last.** Add a watermark-based pruning job once you have measured outbox age and staleness, with the bound written down as an explicit operational assumption.

None of this changes the outbox schema or the broker, and the order (consumer first) keeps every intermediate state safe.

---

## Summary
- **2.1:** R1 holds under conditions and R2 is violated. Satisfying both is **impossible** with this provider. Recommended now: a local intent table, never resending an attempt in doubt, and manual reconciliation of unknown cases. The real fix is a provider with idempotency keys.
- **2.2:** R1 holds under conditions. R2 is violated, because unbounded pauses defeat the 10-minute window. Recommended: make the consumer's dedupe permanent and transactional, deploying the consumer first. Relay changes are optional and only reduce how often duplicates happen.
