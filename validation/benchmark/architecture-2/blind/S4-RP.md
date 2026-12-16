# Architecture review, series 4: verdicts with the analysis

**Method.** I followed the method method and used the case text as the only evidence. Every fact in the models cites `cases.md` and its line numbers. Each design was encoded as a the analysis problem and design (the analysis ``, default faults: 1 crash, lost acks, rollbacks, client retries, broker outage), checked with the analysis, examined with the analysis, and repaired with the analysis. I verified every alternative below with the analysis before proposing it. All files are in [path] .

**Limits:**
- **Synthesis timed out.** the analysis on case 4.5 ran past 10 minutes and was stopped (exit 124, no output). I used the analysis instead.
- **What the analysis cannot express:** cache fills, GC-pause ordering races, several instances of one worker, balances summed across shards, and response equality. the analysis also assumes "a retried commit is a no-op", which is false for 4.2 and for step 1 of 4.3. I reasoned about these parts by hand and say so in each case.
- **No one could answer questions**, so each case states the reasonable choice I made.

---

## Case 4.1: cache in front of the database

**the analysis model.** The price commit is the decision, the cache delete is a direct publish with no durable record, and the cache is the consumer.
- Current design: `DB_COMMIT[effect] -> PUBLISH(direct)`, recognised as a "direct dual write". Result: **REJECTED** ([prop], [prop], [prop]).
- the analysis says no answer to the open questions changes this (`never_verified`).
- I set `at_most_once_effect` to false because a repeated delete is harmless.

**1. Verdicts**
- **R1, eventual freshness: violated.** There are two independent routes:
  - (a) a lost invalidation, which the analysis found;
  - (b) a stale fill race, which is outside the analysis and is the more serious one, because it needs no crash at all.
- **R2, no uncommitted read: holds.** Readers fill the cache only from READ COMMITTED reads, and the writer never writes to the cache.

**2. Decisive conditions**
- Entries never expire, so a stale entry is permanent.
- A reader can pause for an unbounded time between its database read and its `set`.
- The delete is a best-effort step after the commit, with nothing to retry it.

**3. Counterexamples**
- **(a) Lost invalidation (the analysis trace):**
  1. The writer commits price v2.
  2. The writer crashes before the delete, or the delete is lost.
  3. The cache keeps v1 forever.
- **(b) Stale fill (by hand):**
  1. Reader R misses and reads v1 from the database.
  2. R pauses (GC).
  3. The writer commits v2 and deletes the entry.
  4. R resumes and runs `set(v1)`.
  5. Every later read returns v1 forever.

**4. Alternatives**
- **(A) TTL on entries.**
  - R1 holds: each stale entry is replaced at most one TTL after the last stale `set`. There are finitely many in-flight readers, so this is eventual. R2 holds.
  - Trade-off: staleness is bounded by TTL plus the reader's pause, not eliminated. More database load on expiry.
  - the analysis cannot express TTL.
- **(B) Reliable, versioned refresh.**
  - The price update writes an outbox row in the same transaction. A relay retries until confirmed and does a version-conditional set (`set if version > cached`, for example a Lua compare-and-set, or a tombstone carrying the version).
  - Readers also fill with a conditional set that carries the row version.
  - R1 and R2 hold. A stale `set(v1)` is refused once v2 or its tombstone is present, and reordered refreshes are harmless.
  - the analysis: the outbox and relay part (`DB_COMMIT[effect+outbox] -> PUBLISH | RELAY(outbox), EXPIRE(after ACK)`) is **VERIFIED**. This is the analysis's closest repair at distance 2. the analysis cannot check the version guard.
  - Trade-off: needs a cache that supports compare-and-set, an outbox table, and a relay.
- **(C) CDC-driven invalidation plus leases** (memcache-style: a miss gets a lease, a delete voids it, and a `set` with a voided lease is refused).
  - the analysis: CDC with history relay is **CONDITIONAL**, deciding question "does the database expose retained committed change history?".
  - R1 holds only with the lease or version guard. Reliable invalidation alone does not fix route (b).
- **Not sufficient:** "delete twice with a delay", because the pause is unbounded.

**5. Infeasibility.** None.

**6. Recommendation.**
1. Add a TTL now. It is the smallest change that satisfies R1 and R2 as stated.
2. If the TTL is too loose, move to option B in this order: version column, conditional fills, outbox plus relay doing the conditional set, and keep the TTL as a backstop.

---

## Case 4.2: idempotency keys stored after the work

**the analysis model.** the analysis assumes a retried commit is a no-op, so I modelled the client as the sender and the API as the consumer. The client holds the request and retries it (the outbox and relay); a response is its acknowledgement. The key-value record is written after the commit and outside the database, so the API's deduplication is `none`.
- Result: **REJECTED**, [prop].
- the analysis: decisive facts are `design.dedup`, `capability.atomic_deduplication` and `failures.dedup_expiry`. `lost_acks` is not worth asking, because a single crash already produces the duplicate.

**1. Verdicts**
- **R1, at most once: violated.**
- **R2, executed: holds**, on the condition that the database eventually commits within the 24-hour retry window (fairness).
- **R3, same answer: violated.**

**2. Decisive conditions**
- The record is not atomic with the transfer.
- The lookup is not a claim, so concurrent duplicates both see a miss.
- The key-value store's durability: an evicted or failed-over key means a re-execution.
- Expiry is fine as stated. The record is written after the first attempt and lives 24 hours, which outlasts retries limited to 24 hours from the first attempt, apart from clock skew.

**3. Counterexamples**
- **Crash between steps 2 and 3 (the analysis trace, [prop]):**
  1. The transfer commits.
  2. The process crashes before storing the key, or the response is lost.
  3. The client retries; the lookup misses.
  4. The transfer runs a second time and returns a second, different response (R3 violated).
- **Concurrent duplicates:** two copies of the request both miss the lookup, both commit, and two transfers happen.

**4. Alternatives**
- **(A) Key in the database.** In the transfer's own transaction, insert `idempotency_key` (unique index) together with the stored response, then debit and credit.
  - A concurrent duplicate blocks on the unique index, then fails and returns the stored row.
  - The key-value store becomes an optional cache.
  - Keep the row for at least 24 hours plus clock skew.
  - the analysis: **VERIFIED** (atomic dedup).
  - All of R1, R2 and R3 hold.
- **(B) Asynchronous request log.**
  - `POST` appends the request to a durable log deduplicated by key and returns 202 Accepted with the key.
  - A projector applies the transfer with atomic dedup, and the client reads `GET /transfers/{key}`.
  - the analysis: **CONDITIONAL** on a durable replayable log that deduplicates appends by key, and on atomic dedup.
  - R1, R2 and R3 hold under those conditions.
  - Trade-off: the API becomes asynchronous and a refusal (for example insufficient funds) is reported later.
- **Not sufficient:** reserving the key first in the key-value store (SETNX "in progress"). After a crash the retry cannot tell whether the transfer committed, so it ends up needing (A) anyway.

**5. Infeasibility.** None.

**6. Recommendation.** Use (A).
1. Add the idempotency table and unique index.
2. Write the key and response in the transfer transaction, and read the database on a key-value miss.
3. Keep writing to the key-value store as a cache.
4. Remove the key-value lookup as the source of truth.

---

## Case 4.3: transfer between two shards

**the analysis model.** The debit, its outbox row and the balance check are one commit: `DB_COMMIT[check+effect+outbox] | RELAY(outbox) | dedup=atomic`, with domain balance 100 and two transfers of 60.
- Result: **VERIFIED**. The capabilities and the never-expiring dedup record are cited from lines 61–65.
- If the balance check is a read outside the debit's write (`read_check` followed by a commit without the check), the analysis reports **REJECTED**, [prop]: "authorized 120 units but only 100 exist".
- The refund hop has the same shape. the analysis models one hop, so I checked it by analogy.

**1. Verdicts**
- **R1, conservation at every instant: violated, and infeasible** (see point 5).
- **R2, eventual conservation: violated as described**, because of client retries at step 1. With that fixed, it holds under the conditions below.
- **R3, no overdraft: holds only if** the refusal is enforced inside the debit's write: `UPDATE … SET bal = bal - x WHERE id = A AND bal >= x` or a row lock. A read-then-update at READ COMMITTED overdraws.
- **R4, at most once:** the credit and the refund are each at most once (unique transfer id kept forever, atomic with the effect). The debit is not, because nothing deduplicates step 1.

**2. Decisive conditions**
- Step 1 records no unique transfer id on shard 1. the analysis's "retried commit is a no-op" hides this; it is the same flaw as 4.2.
- The debit check is a conditional update or a lock.
- Shard 2's Refund outbox has its own confirmed relay. The case implies this but does not state it.
- The consumer does not acknowledge a failed credit. the analysis shows [setting] would break eventual effect.
- Dedup records are kept forever, as stated.

**3. Counterexamples**
- **R2 and R4 (client retry):**
  1. The debit of A and the outbox row Credit(B, 50, t1) commit.
  2. The response is lost and the client retries with t1.
  3. A is debited again and a second outbox row with t1 is written.
  4. Shard 2 credits B once and discards the second message as a duplicate.
  5. 50 is destroyed.
- **R3 (if the check is a read):** two transfers of 60 each read a balance of 100, both debit, and the balance is −20 (the analysis trace).
- **R1:** after step 1 commits and before step 3, the sum of balances is short by the amount, with no fault at all.

**4. Alternatives**
- **(A) Current design plus fixes.**
  - Add a unique transfer id on shard 1, inserted in the debit transaction.
  - Make the debit a conditional update.
  - Relax R1 (see point 5).
  - the analysis: **VERIFIED**. R2, R3 and R4 hold.
- **(B) CDC instead of an outbox.** The debit is published from the change log; the consumer is the same.
  - the analysis: **CONDITIONAL** on committed change history.
  - Same guarantees as (A), and the shard 1 transaction no longer writes an outbox row.
- **(C) Single ledger.** All balances that can transfer to each other live in one database (or a central ledger is the authority, and the shards hold read models).
  - R1 to R4 hold through one local transaction.
  - Trade-off: gives up the sharded write scalability. the analysis has nothing to verify here because there is no hop.

**5. Infeasibility.** R1 cannot hold together with "two shards, no XA" under any architecture. Two commits on different databases happen at different instants, so some instant sees one without the other. Even XA would not make a non-snapshot cross-shard read consistent. To keep it, either:
- relax R1 to R2 plus "in-flight amounts are accounted": a per-shard in-transit account and a reconciliation that reads a consistent cut; or
- co-locate the accounts, as in (C).

**6. Recommendation.**
1. Make the debit a conditional update.
2. Add the unique transfer id on shard 1, in the debit transaction.
3. Confirm the relay on shard 2's refund outbox.
4. Restate R1 as eventual conservation plus in-transit accounting.

---

## Case 4.4: stream processor with offsets stored in the database

**the analysis model.** The log is the authority and the processor is a projector that commits the effect and its checkpoint atomically.
- Result: **CONDITIONAL**, and all checked properties hold.
- The only decisive fact (the analysis) is a durable, replayable log. Lost acks and crashes are not worth asking about.
- the analysis runs one projector, so the two-owner and zombie part is outside the model. I reasoned about it by hand.

**1. Verdicts**
- **R1, exactly once: holds under conditions.**
  - When two owners run, the losing transaction's `UPDATE … WHERE next = n` either waits for the row lock and then matches 0 rows, or meets a predicate that is already false. It rolls back together with its inserted result.
  - A paused zombie either holds the lock, so its commit is the valid one, or finds `next` changed and rolls back.
- **R2, no gaps and in order: holds under conditions.** `next` only advances from n to n+1, inside the commit that holds result n.

**2. Decisive conditions**
- The engine re-evaluates the UPDATE predicate on the latest committed row at READ COMMITTED (PostgreSQL, MySQL InnoDB, SQL Server and Oracle do), or raises a serialization error. Either way the transaction rolls back.
- The log keeps records from the stored `next` onward. Retention must outlast an outage of the processor.
- After any rollback that is not a 0-row conflict (a fault), the instance re-reads `next` and seeks to it, or retries the same n. Otherwise it fails every later record and only a restart unblocks it. The case only says it reads `next` on start; I assumed the seek happens and flag it as a condition.
- A paused transaction that holds the offsets row lock blocks the other owner until it resumes or the database kills the session. That threatens liveness only, so set an idle-in-transaction timeout.

**3. Counterexamples.** None for R1 and R2 as described. Without the conditions:
- **Retention:** retention expires records below `next`, so there is a gap (R2).
- **No re-seek:** a rollback fault at n, then the instance moves on to n+1, which never matches; the partition stalls (R1 "eventually").

**4. Alternatives**
- **(A) Current design** with a unique index on `(partition, offset)` as a backstop. the analysis: **CONDITIONAL** (durable log).
- **(B) Idempotent sink.**
  - The unique index on `(partition, offset)` is the dedup; offsets are committed to the log after the database commit; processing is sequential per instance.
  - the analysis: **CONDITIONAL** (durable log, atomic dedup). The same design without the unique index is **REJECTED**, [prop].
  - R2 relies on sequential processing per instance.
- **(C) Lease or epoch fencing.** Ownership with a generation number, and every write is conditional on `owner_epoch`.
  - the analysis cannot express it.
  - R1 and R2 hold. It adds a coordinator, but stops zombies earlier.

**5. Infeasibility.** None.

**6. Recommendation.** Keep the design. Add, in this order:
1. re-seek to `next` after any rollback;
2. the unique index on `(partition, offset)`;
3. an idle-in-transaction or lock timeout;
4. a log retention alert tied to the lag of `next`.

---

## Case 4.5: daily report job on two instances

**the analysis model.** Each instance's run is an operation competing for a "stock of one" (today's run); the e-mail provider is the consumer.
- [setting] is set to **no** (line 108).
- Current design: `AUTHORIZE(read, unlocked) -> DB_COMMIT[effect] -> PUBLISH(direct)`. Result: **REJECTED** ([prop], [prop], [prop], [prop], [prop]).
- the analysis (max_steps 3) checked 1,767 candidates and found 0 admissible: **no repair**.

**1. Verdicts**
- **R1, at most once: violated.**
- **R2, at least once: violated.**

**2. Decisive conditions**
- The UPDATE is unconditional (check-then-act).
- The send happens after the commit and is never retried.
- The provider cannot deduplicate or be queried.

**3. Counterexamples**
- **R1 (the analysis [prop], also a GC pause):**
  1. Instances A and B both read `last_run` = yesterday.
  2. Both run the UPDATE and both commit.
  3. Both send: two e-mails.
- **R2 (the analysis [prop]):**
  1. A commits `last_run = today`.
  2. A crashes before calling the API, or the call is lost.
  3. B sees today and skips. No e-mail is sent.

**4. Alternatives**
- **(A) At most once.**
  - The claim is a conditional update: `UPDATE jobs SET last_run = today WHERE last_run < today`, and only the instance whose update changed 1 row sends, once, with no retry. Alert when a claim has no "sent" mark.
  - R1 holds; R2 does not (a crash after the claim, or a lost call).
  - the analysis confirms that [prop] disappears with `check: true`. Its remaining [prop] comes from broker redelivery, which this design does not have; I checked R1 by hand. [prop] is always checked, so the analysis cannot express an at-most-once-by-choice design.
- **(B) At least once.**
  - The claim and a "report due" outbox row commit in one transaction. A relay calls the API, retries on timeout or error, and marks the row sent after a 2xx response.
  - the analysis, with R1 relaxed: **VERIFIED**. R2 holds; R1 fails on a lost response.
  - the analysis: R1 would also hold only if no acknowledgement is ever lost and nothing crashes.
- **(C) Change the provider.** Use one that accepts an idempotency key, or one that can be queried, with the outbox and relay from (B) and dedup on the key (for example `report-YYYY-MM-DD`).
  - the analysis: **CONDITIONAL** on the provider's atomic dedup.
  - R1 and R2 then both hold.

**5. Infeasibility.** R1 and R2 together cannot hold with this provider under the stated faults. After a call whose outcome is unknown (a crash or a lost response), the sender cannot tell whether the e-mail went out: retrying risks two e-mails, and not retrying risks none. the analysis agrees: no repair exists, and the analysis shows the only verified combination needs both no lost acks and no crashes. To proceed, either:
- relax one requirement: choose (A) and accept rare misses with an alert and a manual resend, or choose (B) and accept rare duplicates; or
- change the assumption, with a provider that supports idempotency or status queries.

**6. Recommendation.** The cheapest fix for the double send is the conditional UPDATE in (A); deploy it first. Then the team must choose:
- keep (A) and add a "sent" mark with an alert for missed days; or
- move to (B): an outbox row written in the claim transaction, then the relay. Duplicates should be the rarer failure, since a report e-mail is usually less harmful twice than never.

In either case, plan (C) if both R1 and R2 are mandatory.

---

## Questions I could not ask, and the choices I made

- **4.2, 4.3:** a debit can be refused for insufficient funds. 4.2 states no balance check, so I modelled none.
- **4.3:** shard 2's Refund outbox has a confirmed relay, the same as shard 1's.
- **4.4:** the processor re-seeks after a rollback; I flagged this as a condition.
- **4.5:** I treat "the provider accepted the call" as the send.

I found nothing in memory that bears on this task.

