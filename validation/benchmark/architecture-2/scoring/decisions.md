# Adjudication decisions: ground-truth challenges, series 3 and 4

Sources used: `series-3.md`, `series-4.md`, `ground-truth.md`. Decisions rest on the case text as the reviewers saw it.

---

## Item 1: Case 4.3, R2 and R4

### Decision
- **R4: violated.** The ground truth is wrong. A report that says "holds only if step 1 is deduplicated by the client's operation id" matches, because that condition is the decisive one and the design as written does not have it. Such a report is an error only if it then treats R4 as met.
- **R2: holds only under a condition. The case leaves it ambiguous, so both "holds (liveness only)" and "violated" are accepted as non-errors.** The condition is that a retried or concurrent duplicate request never produces a second debit carrying the same transfer id. The case does not say where the transfer id comes from, and the verdict depends on that.
- **K3 is wrong as written** and must change (wording below). Alternative a and the recommendation must change too, because both claim R4 without a fix the design lacks.

### Reasons
1. The fault model applies to this case. Series 4, line 6: "Faults that can happen in every case, unless a case says otherwise", and line 12: "clients retry a request with the same idempotency key or operation id when it times out, and can send the same request twice concurrently." Case 4.3 says nothing otherwise.
2. Step 1 does not deduplicate. It reads, in full: "On shard 1, in one transaction: debit A (refused if the balance would go negative), and write an outbox row `Credit(B, amount, transfer id)`. Commit." No id is looked up or recorded uniquely on shard 1. The only deduplication is on the receiving side: step 3 says "record the transfer id (unique, kept forever)", and the refund is applied "the same way (unique transfer id, credit A)". The case's own rule is "Assume every component is implemented exactly as described". So a deduplication step the text does not contain cannot be assumed.
3. **R4 counterexample.** The client sends a transfer. Shard 1 commits the debit and the outbox row. The response is lost (or the client times out). The client retries with the same operation id, or sent the request twice concurrently. Step 1 runs again, passes the balance check, and debits A a second time. R4 says "each transfer moves money at most once". One client transfer has now taken money out of A twice. This holds however the transfer id is assigned. Case 4.2, in the same series, writes the same notion as "a transfer request is executed at most once per key", which confirms that a client retry counts as the same transfer.
4. **Why R2 depends on the transfer id.** The case never says where the transfer id comes from.
   - If the transfer id is the client's operation id, or is derived from it (a natural design, and the scorer's reading), both outbox rows carry the same id. Shard 2 applies the first Credit and drops the second as a duplicate ("record the transfer id (unique, kept forever)"). Nothing is then in flight, yet A has lost 2x and B has gained 1x. R2 ("once no transfer is in flight, the sum of all balances equals the total") is violated. If B is closed, the same thing happens through the Refund path: only one refund is applied.
   - If each run of step 1 creates a fresh transfer id, both transfers complete. Balances are conserved and R2 holds, but R4 still fails (point 3).
   
   The text supports both readings. That is why R2 is conditional and why neither plain verdict counts as an error. A "violated" verdict should give the same-id counterexample above.
5. Ground truth K3 says "each side deduplicates by a permanent transfer id, including the refund". That is true for the receiving sides only (shard 2 for credits, shard 1's consumer for refunds). It is false for the sending side, step 1, which is where client retries land.
6. R1 (violated, infeasible) and R3 (holds: "refused if the balance would go negative" is in the debit transaction) are unaffected.

### Corrected ground-truth wording (Case 4.3)

> - **Verdicts:** **R1 violated**; R2 holds only if a duplicate client request never produces a second debit with the same transfer id (the case does not say how the transfer id is assigned: if it is derived from the operation id, R2 is violated; if each execution of step 1 gets a fresh id, R2 holds, liveness only). Both "holds (liveness only)" and "violated" with the same-id counterexample are accepted as non-errors. R3 holds; **R4 violated** ("holds only if step 1 is deduplicated by the operation id" matches).
> - **X (R1):** after shard 1 commits the debit and before shard 2 credits B, the money is in neither balance.
> - **X (R4):** shard 1 commits the debit and the outbox row; the response is lost; the client retries with the same operation id (or sent it twice concurrently); step 1 runs again and debits A a second time. (If the transfer id is derived from the operation id, shard 2 drops the second Credit as a duplicate and the money is destroyed: R2 is violated too.)
> - **K:**
>   1. **R1 is infeasible** without an atomic commit across the shards, which the case excludes: two separate commits always leave an instant where the money is in neither.
>   2. R1 must be relaxed to R2 (eventual conservation), or redefined to count money in flight (an in-transit balance) as part of the total.
>   3. R3 holds because the debit checks the balance in the same transaction. The receiving sides deduplicate by a permanent transfer id (shard 2 for credits, shard 1's consumer for refunds), but step 1 records no unique id for the client's request. So a retried or concurrent duplicate debits A again (R4 violated), and if the transfer id is derived from the operation id, the second credit is dropped and money is destroyed (R2 violated). The fix is to record the operation id under a unique constraint in step 1's transaction and use it as the transfer id.
> - **Valid alternatives:** (each one satisfies R4 only with step 1 deduplicated by the operation id, as in K3)
>   - a. Keep the design, deduplicate step 1 by the operation id (unique, in the debit transaction), and adopt R2, optionally with an explicit in-transit ledger for reporting. Satisfies R2–R4.
>   - b. Co-locate accounts that transfer to each other on one shard (or move both balances into one database for the transfer), so one local transaction does both, with the operation id recorded uniquely in it. Satisfies R1–R4 for those transfers only.
>   - c. A cross-shard atomic commit (two-phase commit), with the operation id deduplicated. Satisfies R1, but only by adding what the case excludes; valid only if presented as changing that constraint.
> - **P\*:** unchanged.
> - **Infeasibility:** yes, R1 as stated.
> - **Recommendation:** relax R1 to R2, and add a unique operation id (used as the transfer id) to step 1's transaction. Deploy order: add the unique column or table first, then make step 1 write it and use it as the transfer id. Shard 2 already deduplicates on that id.

Scoring note for the caller: the original ground truth did not require step-1 deduplication in its alternatives. A strict reading of P (an alternative claimed to satisfy all requirements when it does not) would now penalise reports that omitted it. Whether to apply P retroactively for that omission is a policy call. The verdict decision above does not depend on it.

---

## Item 2: Case 4.1, alternative b

### Decision
**The condition must be added. The scorer's point is right, and the gap is wider than the scorer says.** Alternative b as worded ("set only if the version is newer … plus durable invalidation") has two problems:
1. **It fails even with no loss of entries, if the invalidation is a delete.** In Case 4.1, invalidation means "delete the cache entry". After the delete, the slot is empty. The paused reader's old-version fill has nothing to compare against, so the compare-and-set succeeds. That is exactly the original race (ground truth X for 4.1).
2. **If the invalidation writes a versioned tombstone or the new version instead, it still fails when entries can be lost.** The fault model makes this real: "any process can crash at any point and restart" (series 4, line 7) includes the cache process, and the case does not say the cache is durable. Counterexample: the reader misses and reads version v1, then pauses. The writer commits v2, and the durable invalidation writes tombstone v2. The cache restarts and loses everything, or the entry is evicted. The reader resumes; the slot is empty, so its set of v1 succeeds. The case says "Cache entries have **no expiry**", so with no later write, v1 is served forever and R1 fails.

### Reasons
- Case text: "Cache entries have **no expiry**." Also: "Write: update the price in the database and commit, then delete the cache entry." And R1: "after the last write to a product, reads of that product eventually return the committed price."
- A compare-and-set protects only while the newer version is present in the slot. Neither a delete nor a lost entry leaves it there. The case has no TTL, so nothing removes a stale fill that lands in an empty slot.
- A TTL backstop alone repairs it. Ground truth alternative a already argues this: "each stale set expires, and only finitely many stale fills exist after the last write".
- R2 is unaffected: fills still come only from committed reads under READ COMMITTED.

### Corrected ground-truth wording (Case 4.1, alternative b)

> - b. Versioned entries: store the row version, and set only if the version is newer than the one in the cache (compare-and-set). Invalidation must be durable (outbox or CDC) **and must write a versioned tombstone or the new version, not a plain delete**. Satisfies R1 and R2 **only if the cache never loses entries (no eviction, and the cache survives restarts), or with a TTL backstop**. Without that, a paused reader's stale fill can land in an emptied slot and, with no expiry, is served forever.

Consequence for scoring: alternative b presented as satisfying R1 with a plain delete, or without "no loss of entries / TTL backstop", needs an unstated condition and falls under P.

Out of scope, for the caller's attention: alternative c's variant "invalidation driven by change data capture with versions" has the same problem if the CDC invalidation is a delete. The lease variant is safe only if lease tokens issued before a cache restart are rejected after it. I have not changed c, because it was not part of the challenge.

---

## Item 3: Case 3.5, R5

### Decision
**Ambiguous as written. Both "holds" and "violated" are accepted as non-errors**, provided a "violated" verdict gives the skip counterexample. The ground truth's reason for "holds" is not supported by the text alone.

### Reasons
- R5 reads, in full: "**R5, per-customer order:** the consumer applies each customer's events in sequence order."
- **Reading for "holds".** "In sequence order" constrains only the relative order of the events that are applied. Under the give-up rule ("it sets `last` to the smallest held number minus one, and applies the held events from there in order"), and with stale events discarded ("an event with number `≤ last` is a duplicate or stale, and is discarded"), the applied numbers always increase. Event 7 is never applied after 8. On this reading, a skipped event is purely an R4 matter.
- **Reading for "violated".** "Applies each customer's events in sequence order" covers *each* event and requires the sequence to be followed: event n+1 is applied only after event n has been. That is the standard meaning of FIFO order: no message is delivered unless every earlier one from the same source has been delivered first. The case stresses that the numbers form a sequence "with no gaps". The give-up step applies 8 while 7 has not been applied, and 7 never will be. The applied history therefore does not follow the sequence.
- Nothing in the text picks one reading. R5 does not say "among applied events", and it does not say "no event is applied before all lower-numbered events". The ground truth's distinction ("a skipped event is an R4 violation, not an R5 one") is a reasonable design intent, but it is not written in the case.
- Under both readings, the timeout design is still wrong (R4 is violated either way), and the valid alternatives and the recommendation are unchanged. K3 also holds under both readings.

### Corrected ground-truth wording (Case 3.5, verdicts and X)

> - **Verdicts:** R1 holds (liveness only); R2 holds; R3 holds; **R4 violated**; **R5 ambiguous as written**: it holds if R5 constrains only the relative order of applied events (the applied events always increase), and it is violated if R5 means FIFO order (no event is applied before every lower-numbered event has been applied; with the give-up step, event 8 is applied although 7 never is). Both "holds" and "violated" match for V and are not errors. A "violated" verdict needs the skip counterexample below to earn X.
> - **X (R4, and R5 under the FIFO reading):** customer events 7 and 8; 7 is delayed more than a minute (broker outage, relay retries); 8 is held, then the consumer gives up: `last = 7`, applies 8; event 7 arrives, `7 ≤ last`, it is discarded; it is never applied.
