# Architecture review, series 4: report

I read `cases.md` and `brief.md` in `/home/claude/archbench2/runs/s4-a2`. I used no other source and wrote no file. Where the cases leave something open, I made a reasonable choice and say so.

**Summary**
- **4.1 Cache:** freshness (R1) is violated and never recovers, because entries have no expiry. Adding a TTL is the smallest fix.
- **4.2 Idempotency keys:** at-most-once (R1) and same answer (R3) are violated. The key must be stored in the database transaction that moves the money.
- **4.3 Cross-shard transfer:** conservation at every instant (R1) cannot be met as stated without an atomic commit across shards. There is also a real bug: retries are not deduplicated on shard 1.
- **4.4 Stream offsets:** the design is essentially correct. It needs two things written into the spec: what to do after a failed compare-and-set, and how to handle gaps in log offsets.
- **4.5 Daily report:** both requirements are violated today. Together they cannot be met with this e-mail provider, so one of them has to be relaxed.

---

## Case 4.1: cache in front of the database

**1. Verdicts**
- **R1, eventual freshness: violated.**
- **R2, no read of uncommitted data: holds.** The cache is only filled from database reads, and under READ COMMITTED those reads see only committed data. Writers never put values into the cache. This assumes nothing else writes to the cache.

**2. Decisive conditions**
- Entries never expire, so a stale entry stays forever.
- The reader's "read DB, then `set`" is not atomic with the writer's "commit, then delete".
- A pause can last any length of time.
- The process can crash between the commit and the delete, and the delete message can be lost.
- `set` is unconditional: no version check and no lease.

**3. Counterexamples for R1**
- **(a) Race:**
  1. Cache is empty.
  2. Reader R misses and reads price v1 from the database.
  3. R pauses (GC).
  4. Writer W commits v2 and deletes the key, which is not there anyway.
  5. R resumes and runs `set(v1)`.
  6. There are no more writes, so v1 is served forever.
- **(b) Crash:**
  1. The cache holds v1.
  2. W commits v2 and crashes before the delete (or the delete is lost).
  3. v1 is served forever.

**4. Alternatives**
- **A. TTL on every `set`** (for example 5 to 15 minutes).
  - R1 holds. Staleness ends at most one TTL after the last stale `set`. A paused reader can still delay that `set` by any amount, but it eventually resumes or dies.
  - R2 holds.
  - Cost: staleness up to the TTL, and more database reads.
- **B. Versioned cache fed by change data capture (CDC) or an outbox.**
  - A version number increases in the same transaction as the price.
  - Every cache write is "set only if the version is higher". This covers reader fills too, and is done atomically, for example with a script.
  - Writers do not delete. A CDC or outbox consumer writes the new version, or a versioned tombstone, and retries until it succeeds.
  - R1 holds if CDC delivery is reliable and the version comparison is atomic. R2 holds.
  - Cost: CDC infrastructure and a cache that supports compare-and-set or scripts.
- **C. Leases** (in the style of memcache).
  - On a miss the cache hands out a lease token. A delete invalidates outstanding leases, and a `set` with an invalid lease is rejected. This closes race (a).
  - Crash (b) still needs a durable invalidation (outbox or CDC) or a TTL.
  - All requirements hold only together with one of those.
- **D. Cache as a projection.** Only a CDC consumer, reading the database log in order, writes the cache. Readers never fill it; on a miss they read the database.
  - R1 and R2 hold. Cost: CDC infrastructure and a higher database load on misses.

**5. Infeasibility:** none. All the requirements can be satisfied.

**6. Recommendation**
- **Smallest change:** alternative A, a TTL on every fill.
- **Deployment order:**
  1. Deploy the readers that `set` with a TTL.
  2. Then deal with the entries that already exist without expiry and may already be stale. Either set an expiry on them in a one-off pass, or change the key namespace or version prefix so the old entries are no longer read.
- Move to B later if the TTL window is too long for the business.

---

## Case 4.2: idempotency keys stored after the work

**1. Verdicts**
- **R1, at most once: violated.**
- **R2, executed: holds only under a liveness condition.** Some attempt must complete (database commit) within the client's 24-hour retry window, and the debit must not be refused permanently. A refusal also counts as "executed" if its response is what is returned.
- **R3, same answer: violated.**

**2. Decisive conditions**
- The key-value store is separate from the database, and there is no atomic commit across the two.
- There is a window between commit and storing the key in which a crash or a lost write can happen.
- Duplicate requests can run concurrently, and the check-then-act on the key is not atomic.
- The key-value store may not be durable (it can evict or lose the key before 24 hours).
- Network delay is not bounded. A request delayed past the 24-hour expiry would run again.

**3. Counterexamples**
- **R1, crash:**
  1. Attempt 1 commits the transfer.
  2. The process crashes, or the key-value write is lost, before step 3.
  3. The client times out and retries.
  4. The key is missing, so the transfer runs a second time.
- **R1, concurrency:** two concurrent requests with the same key both miss in step 1, and both commit a transfer.
- **R3:**
  1. In either scenario above, attempt 1's response (transfer id T1) is lost.
  2. The retry runs again and returns T2.
  3. With concurrent requests, both store a response and the last writer wins. The first client was given T1, but retries get T2.

**4. Alternatives**
- **A. Idempotency row in the same database transaction.**
  - Table `idem(key PK, request_hash, response)`.
  - In one transaction: insert the key row (unique), debit (conditionally), credit, store the response, commit.
  - A concurrent duplicate blocks on the unique key. Once the first commits, it gets a unique violation and returns the stored response. If the first rolls back, the duplicate goes ahead.
  - If the same key arrives with a different payload, reply 422.
  - Business refusals are stored as responses too.
  - Satisfies R1, R2 and R3, assuming the key is retained for at least the retry window plus the maximum message delay. If delay is unbounded, keep keys forever, or reject requests whose signed client timestamp is older than the retention period.
  - The key-value store can stay as a read cache, filled only after commit.
- **B. Asynchronous command inbox.**
  - `POST` only inserts `(key PK, request)` into an inbox table and returns `202 + operation id`. The insert is idempotent through the primary key.
  - A worker runs each inbox row once. In one transaction it applies the transfer and marks the row done with its response.
  - The client polls `GET /transfers/{key}`.
  - Satisfies R1, R2 and R3 under the same retention assumption and assuming the worker makes progress.
  - Trade-off: the API changes to an asynchronous model. In return it absorbs spikes and decouples clients from execution.
- **C. Key-value reservation first.** Run `SETNX key=PENDING` with a lease, then the database work, then store the response.
  - Does not satisfy the requirements. A crash after commit leaves the key PENDING. When the lease expires, the request either runs again (R1 fails) or must stay blocked forever (R2 fails).
  - It works only if the database can be asked "did key K execute?", which means storing the key in the database, as in A.

**5. Infeasibility**
- Feasible overall, using A or B.
- What cannot work is any design where the deduplication authority is a store separate from the money, without an atomic commit across them. After a crash between the two writes, the outcome is ambiguous: one must either run again (breaking R1) or refuse forever (breaking R2).

**6. Recommendation:** alternative A. Deployment order:
1. Migration: create the `idem` table.
2. Deploy code that inserts the key in the transfer transaction.
   - During the rollout, also keep the old key-value lookup and write.
   - Reason: keys from before the migration exist only in the key-value store, and old instances do not write the database row.
3. When all instances run the new code and 24 hours (plus the maximum delay) have passed, either turn the key-value store into a pure cache or remove it.
4. Add a cleanup job that deletes keys only after their retention period.

---

## Case 4.3: transfer between two shards

**1. Verdicts**
- **R1, conservation at every instant: violated.** Infeasible as stated; see point 5.
- **R2, eventual conservation: holds only under conditions.**
  - The relay and both consumers eventually deliver and apply every message.
  - Deduplication records are kept forever.
  - A refund must never be refused. If A is closed, the money is credited anyway or goes to a suspense account.
  - Client retries must be deduplicated on shard 1. Without that, R2 can fail; see the counterexample.
- **R3, no overdraft: holds only under a condition.** The "refuse if negative" check must be atomic with the debit: `UPDATE … SET bal = bal - x WHERE id = A AND bal >= x`, or `SELECT … FOR UPDATE`, or a `CHECK` constraint. A read-then-update under READ COMMITTED lets two concurrent debits both pass the check. Credits and refunds only add money.
- **R4, at most once: violated for client retries.** Credits and refunds are deduplicated by transfer id, but the debit in step 1 is not.

**2. Decisive conditions**
- There is no atomic commit across the shards.
- Step 1 has no deduplication on the client's operation id.
- The debit check is or is not atomic.
- Deduplication keys must not collide: refunds on shard 1 must be keyed by (Refund, transfer id). If they shared a table with the transfer ids shard 1 originated, the refund would be rejected as a duplicate.
- Liveness of the relay and the consumers.

**3. Counterexamples**
- **R1:**
  1. Shard 1 commits the debit of A by 10.
  2. Before shard 2 credits B, the sum of balances is the total minus 10.
  3. The relay can be delayed or paused for any length of time, so the gap can last arbitrarily long.
- **R4:**
  1. The client's request commits step 1.
  2. The acknowledgement is lost.
  3. The client retries with the same operation id, and A is debited again.
- **R2 follows from that:**
  - If the transfer id is the operation id, shard 2 credits once and drops the second Credit as a duplicate. The 10 debited a second time disappears permanently.
  - If each attempt gets a fresh id, B is credited twice. Conservation holds, but the client's single transfer ran twice.
- **R3 with a non-atomic check:**
  1. A has 100.
  2. Two concurrent transfers of 80 both read 100.
  3. Both commit, leaving -60.

**4. Alternatives**
- **A. The current saga, fixed.**
  - On shard 1, insert `transfers(transfer id PK = client op id)` in the debit transaction.
  - Use an atomic conditional debit.
  - Key the deduplication tables by (type, transfer id).
  - Relax R1 to R1′: the sum of balances plus the amount in transit equals the total. In transit means Credit outbox rows whose id is not recorded on shard 2, plus Refund rows not recorded on shard 1. A reconciliation job computes it.
  - R1′, R2, R3 and R4 hold under the relay and consumer liveness conditions.
  - Trade-off: transfers are eventually consistent, and money visibly sits "in transit".
- **B. Per-shard zero-sum ledger with a pre-funded float.**
  - Each shard has a non-negative internal float account counted as a balance.
  - Shard 1 debits A and credits Clearing1, all on shard 1.
  - Shard 2 debits Float2 and credits B. If Float2 is too low, it refuses and sends a Refund.
  - Shard 1 can move Clearing1 into Float1 locally.
  - Every transaction is zero-sum within one shard, so each shard's total, and therefore the global total, is constant at every instant. That gives R1 literally. R3 holds for every account, and R4 holds with deduplication.
  - Trade-off: each shard's total is fixed forever. Net cross-shard inflow is limited by the float, and transfers above it are refunded. Liquidity has to be managed. Whether float accounts count as "balances" must be agreed with the business.
- **C. Single ledger or co-location.**
  - Record all transfers as double-entry rows in one ledger database, or place accounts that trade together on the same shard. Every transfer is then one local transaction.
  - R1 to R4 all hold.
  - Trade-off: limited scalability and a hot spot. Co-location is not possible for arbitrary pairs of accounts.
- **(Two-phase commit is excluded by the case.)**

**5. Infeasibility**
- R1 cannot be met together with unrestricted cross-shard transfers when there is no atomic cross-shard commit. Any change that takes money from one shard and adds it to the other needs two separate commits, and a reader can observe the state between them.
- Possible relaxations:
  - (a) Count in-transit money (R1′, alternative A).
  - (b) Accept bounded net flow and the float accounting of alternative B.
  - (c) Give up sharding for transfers (alternative C).
  - (d) Allow an atomic commit protocol.

**6. Recommendation:** alternative A. Deployment order:
1. Make the debit conditional and add `CHECK (balance >= 0)` as a backstop.
2. Create the `transfers` deduplication table on shard 1 and make sure the deduplication tables use (type, transfer id) keys. Then deploy step 1 with the duplicate check, returning the original result on a duplicate.
3. Make refunds infallible: credit even a closed account, or use a suspense account.
4. Build the in-transit reconciliation report and an alert on transfers in transit for too long. Formally redefine R1 as R1′ with the business.

If the business insists on literal R1, use alternative B instead.

---

## Case 4.4: stream processor with offsets stored in the database

**1. Verdicts**
- **R2, no gaps: holds.**
  - A commit for record n requires `next = n`, and moves it to exactly n+1 in the same transaction as the result.
  - So results commit in strictly increasing, consecutive order.
  - Zombie instances and concurrent owners lose the compare-and-set. Under READ COMMITTED, the blocked `UPDATE` re-checks the `WHERE` clause after the other transaction commits and finds 0 rows. It then rolls back its result insert.
- **R1, exactly once: holds only under conditions.**
  - The at-most-once part always holds.
  - The "eventually" part needs:
    - (a) After a 0-row update or any rollback, the instance re-reads `next` and seeks there, or exits and restarts. The design only reads `next` on start, so this is unspecified.
    - (b) Log offsets are contiguous. Compacted topics or transaction markers leave gaps.
    - (c) The offsets row is initialised for every partition.
    - (d) The database has a lock or idle-in-transaction timeout. Otherwise a process paused while holding the row lock blocks the other owner indefinitely.

**2. Decisive conditions:** the four conditions above, and that the result row and the offset are in the same transaction in the same database. They are.

**3. Counterexamples (R1 liveness only; no duplicates and no gaps)**
- **Missing re-seek:**
  1. The instance's transaction for n rolls back for a transient reason.
  2. The instance moves on to n+1. `WHERE next = n+1` finds `next = n`, so it changes 0 rows.
  3. Every later record also fails.
  4. Record n never gets its result until a restart. If this is the only owner, that may be never.
- **Offset gap:**
  1. Offset 41 does not exist in the log.
  2. After 40 commits, `next = 41`.
  3. Record 42 runs `WHERE next = 42`, which changes 0 rows, forever.

**4. Alternatives**
- **A. Current compare-and-set design, specified.**
  - On a 0-row update or any rollback, re-read `next` and seek there.
  - Chain on the log's actual order instead of assuming contiguity: `SET last = n WHERE last = prev_offset_seen`.
  - Add a unique constraint on `(partition, offset)` in the results table as a backstop.
  - Set session and lock timeouts.
  - R1 and R2 hold.
  - Cost: work is duplicated, and then discarded, during rebalances.
- **B. Epoch fencing.**
  - Ownership is an epoch number in the database, incremented on each acquisition.
  - Every transaction checks `owner_epoch = mine` and writes the offset. A unique `(partition, offset)` constraint on results remains.
  - R1 and R2 hold.
  - Zombies are rejected immediately, but the database must be part of the rebalance protocol.
- **C. Idempotent sink with broker-held offsets.**
  - Upsert results keyed by `(partition, offset)`. Commit offsets to the broker after the database commit (at least once).
  - R1 holds because of the upsert.
  - R2 holds only with strictly sequential processing per instance and offsets committed after processing. While two owners overlap, their commits interleave, but duplicates are no-ops. A broker commit made before processing would skip records.
  - Trade-off: two sources of truth.
- **D. Broker transactions** (for example exactly-once to an output topic), then a sink as in C.
  - Satisfies the requirements only for the hop inside the broker. The database sink still needs A or C.

**5. Infeasibility:** none.

**6. Recommendation:** smallest change.
1. Add the unique `(partition, offset)` constraint to results. Check for existing duplicates first. It is harmless to deploy before anything else.
2. Deploy the re-seek-on-failure rule and the chained compare-and-set (handles gaps).
3. Set lock and idle-in-transaction timeouts.

---

## Case 4.5: daily report job on two instances

**1. Verdicts**
- **R1, at most once: violated.**
- **R2, at least once: violated.**

**2. Decisive conditions**
- The `UPDATE` is unconditional, so read-then-write races between instances.
- The claim, the send and the record of the send cannot be made atomic.
- The provider has no idempotency key and no status query. A lost response or a crash after the call leaves the outcome unknown.
- The job only fires at 06:00, with no catch-up run.

**3. Counterexamples**
- **R1:**
  1. Both instances read `last_run` = yesterday.
  2. Both run `UPDATE … = today` and commit.
  3. Both send.
  - Variant: A reads and pauses; B updates and sends; A resumes, updates and sends.
- **R2:**
  1. A claims (commits `today`).
  2. A crashes before calling the provider, or the request is lost.
  3. B reads `today` and skips. Nothing is sent.
  - Also: both instances are down at 06:00 and nothing retries later.

**4. Alternatives**
- **A. At most once.**
  - Conditional claim: `UPDATE jobs SET last_run = today, status = 'claimed' WHERE last_run < today`. Send only if 1 row changed, and never retry automatically. On a 2xx response, set `status = 'sent'`.
  - Run the check every 15 minutes from 06:00 so a later run catches up if both instances were down.
  - Alert when a job is `claimed` without `sent` after N minutes, so a person can check the mailbox and resend.
  - R1 holds. R2 fails if the instance crashes or the call is lost between claim and send.
- **B. At least once.**
  - A day row with a lease. The lease holder sends, then marks `sent`. If the lease expires without `sent`, the other instance sends again.
  - R2 holds if some instance stays alive and the provider eventually accepts.
  - R1 fails if the holder crashes or pauses, or the response is lost, between the send and the mark. Fencing tokens do not help because the provider does not check them.
- **C. Change the boundary.**
  - Use a provider, or an in-house relay that is the only sender downstream, that accepts an idempotency key (for example `report-YYYY-MM-DD`) or can be asked whether a message was sent. Combine it with B's retries.
  - R1 and R2 both hold, provided the provider's deduplication window is longer than the retry period.

**5. Infeasibility**
- Yes. With an external side effect that can be neither deduplicated nor queried, and crashes or lost acknowledgements possible during the call, no protocol can tell "sent" from "not sent".
- So every design must either risk a duplicate (retry) or risk a miss (no retry).
- To meet both, relax R1 or R2, or change the provider (alternative C).

**6. Recommendation** (my choice, since nobody could be asked)
- **Chosen design:** alternative A. The conditional `WHERE last_run < today` plus a row-count check is a one-line change. It removes the common failure, a double send from two instances, and keeps R1 strict. The remaining miss window is rare and the alert makes it visible.
- **If a missed report is worse than a duplicate:** use B instead.
- **Plan long-term for C.**
- **Deployment order:**
  1. Add the `status` and `claimed_at` columns.
  2. Deploy the conditional claim to both instances between two 06:00 runs. During the rollout an old instance with the unconditional update could still double-send, so do not straddle 06:00.
  3. Add the catch-up schedule.
  4. Add the alert on claimed-but-not-sent.

---

## Memory
I used nothing from memory. I have nothing new to suggest saving.
