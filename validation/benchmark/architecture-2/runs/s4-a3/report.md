# Architecture review, series 4

I used only `/home/claude/archbench2/runs/s4-a3/cases.md` and `brief.md`. Wherever the descriptions left something open, I made the most reasonable choice and stated it as an assumption.

**Summary**
- **4.1:** R2 holds. R1 is violated.
- **4.2:** R1 and R3 are violated. R2 holds under a condition.
- **4.3:** R1 is violated, and cannot be met as written without an atomic commit across shards. R2 and R4 are also violated, because shard 1 does not deduplicate client retries.
- **4.4:** The design is sound. R1 and R2 hold under stated conditions.
- **4.5:** R1 and R2 are both violated. Meeting both together is impossible with this e-mail provider.

---

## Case 4.1: cache in front of the database

**1. Verdicts**
- **R1 (eventual freshness):** violated.
- **R2 (no uncommitted reads):** holds. Two conditions apply:
  - Readers fill the cache only from a normal committed read, which READ COMMITTED guarantees.
  - Nothing else writes the cache. The writer only deletes, and it deletes after commit.

  A rolled-back write is never visible to readers and is never put in the cache.

**2. Decisive conditions**
- Entries never expire, so one stale `set` stays forever.
- The read and the fill are not atomic with respect to writes, and a reader can pause for an unbounded time between them.
- The writer's commit and its delete are two separate steps. A crash between them, or a lost delete, leaves the old value in the cache.

**3. Counterexamples for R1**
- **(a) Stale fill after a pause:**
  1. The cache is empty for product P.
  2. Reader R misses and reads the old price v1 from the database.
  3. R pauses (GC).
  4. Writer W updates P to v2, commits, and deletes the cache key, which is not there.
  5. R resumes and does `set P = v1`.
  6. There are no more writes. Every read returns v1 forever.
- **(b) Crash between commit and delete:**
  1. The cache holds v1.
  2. W commits v2, then crashes before the delete (or the delete message is lost).
  3. The cache holds v1 forever.

**4. Alternatives**
- **A. TTL on every entry (expiry T):**
  - How it works: keep the current read and write paths, but every `set` carries an expiry.
  - R1 holds. After the last write, only readers that read before that write can put stale data in the cache, and there are finitely many of them. Each stale entry expires after T.
  - Condition: paused readers eventually resume, as the fault model says.
  - Worst-case staleness is the pause length plus T. Shorter T means more load on the database. R2 holds.
- **B. Versioned entries, updated from the database's change stream:**
  - How it works: each row has a version that only grows. Change data capture (CDC), or a transactional outbox, applies every committed write to the cache as `set-if-newer(version, price)`, delivered at least once and retried. Reader fills also use `set-if-newer`, which is an atomic script in the cache.
  - A stale fill can never overwrite a newer version, and a writer crash cannot lose the update.
  - R1 holds if two conditions are met:
    - the change stream eventually delivers every write;
    - the cache never silently drops a newer entry while a stale fill is still pending. Eviction under memory pressure breaks this, so in practice keep a long TTL as a backstop.
  - R2 holds if CDC emits only committed changes.
  - Trade-offs: much fresher data, but you must run CDC or an outbox relay.
- **C. Leases (memcache-style):**
  - How it works: a miss returns a lease token. A delete invalidates outstanding leases. A `set` with an invalid lease is rejected. This removes counterexample (a).
  - Counterexample (b) remains unless the delete is made durable (outbox or CDC) or a TTL backstop is added.
  - With both additions, R1 and R2 hold.
  - Trade-off: the cache product must support leases.
- **D. No cache:** always read the database or a read replica. Both requirements hold trivially, at the cost of latency and database load.

**5. Infeasibility:** none. Both requirements can be met.

**6. Recommendation:** Add a finite TTL to every cache `set`, and keep the delete after commit so staleness is usually short. Deploy in this order:
1. Deploy readers that set entries with a TTL.
2. After every old reader is gone, put an expiry on all existing keys that have none, or flush the cache once. Keys written before the change may already be stale forever. An old reader still running could write new keys with no expiry, which is why this step comes second.
3. Optionally, later add B (CDC with versioned `set-if-newer`) to keep staleness short.

---

## Case 4.2: idempotency keys stored after the work

**1. Verdicts**
- **R1 (at most once):** violated.
- **R2 (executed):** holds, on condition that one attempt eventually completes inside the client's 24-hour retry window. The design errs towards running the transfer again, not towards never running it. A refusal for insufficient funds counts as an execution that returns a refusal.
- **R3 (same answer):** violated.

**2. Decisive conditions**
- The key record and the transfer are written to two different stores, with no atomic commit across them. The key is written after the transfer commits.
- Nothing serializes two requests with the same key that are in flight at the same time.
- The key-value store may lose entries through eviction or a failover without persistence.

**3. Counterexamples**
- **Crash between commit and key write (breaks R1 and R3):**
  1. Request K runs step 2 and commits.
  2. The process crashes before step 3.
  3. The client times out and retries K.
  4. Step 1 misses, so the transfer runs a second time.
  5. The retry returns the second execution's answer. If that answer is "insufficient funds", the client is told "failed" even though money moved once.
- **Concurrent duplicates (breaks R1 and R3):** two copies of K arrive together. Both miss in step 1, both transfer, and both store a response. The last write wins, so the client can see one response first and another later.
- **Key-value store loses the entry:** the same failure as the crash case.

**4. Alternatives**
- **A. Idempotency record in the same database transaction:**
  - Create a table `idempotency(key PRIMARY KEY, request_hash, status, response)`.
  - In one transaction:
    1. Insert the key row first. The unique index makes a concurrent duplicate block until the first transaction commits or rolls back.
    2. Debit (as a conditional, atomic debit) and credit.
    3. Store the response.
    4. Commit.
  - On a unique-key violation, read and return the stored response. If the same key comes with a different body, reject it.
  - Store refusals as responses too, so retries stay consistent.
  - R1, R2 and R3 all hold if:
    - the response is fully decided inside the transaction;
    - the row is kept for at least the retry window, measured from the first attempt (keep 24 hours plus margin, or forever).
  - The key-value store may stay as a read cache in front of the table.
- **B. Asynchronous intent record:**
  - The API inserts `transfer_request(key PRIMARY KEY, status=PENDING)` and returns 202 with a status URL. Every retry gets that same record.
  - A worker executes the request. In one transaction it moves the money and sets `status=DONE/REFUSED` with a check that the status is still PENDING (`WHERE status = 'PENDING'`).
  - All requirements hold, with R3 read as "the same request record and its final outcome".
  - Trade-offs: clients have to deal with an asynchronous API. The work runs more reliably and isolates slow transfers.
- **C. Client-chosen transfer resource:** `PUT /transfers/{client_id}`, where the transfers table's primary key is that id and the money moves in the same transaction. This is the same atomicity idea as A, expressed in the domain model rather than a generic key table. It holds under the same conditions.

**5. Infeasibility:** none. However, no design that keeps the key only in a separate store can satisfy R1 and R3 without a distributed transaction. The proof of "already executed" must commit atomically with the effect.

**6. Recommendation:** Alternative A. Deploy in this order:
1. Migrate: create the table with its unique key, and a purge job that keeps at least 24 hours plus margin.
2. Roll out code that checks the key-value store first (to cover keys written by old instances), then uses the in-database key insert inside the transfer transaction, and writes the key-value store after commit as a cache only.
3. After all old instances are gone and 24 hours have passed, drop the key-value lookup or keep it purely as a cache.

There is a remaining risk during rollout: an old instance that crashes before its key-value write cannot be detected. To keep that window short, drain the old instances quickly.

---

## Case 4.3: transfer between two shards

Assumption: the transfer id is the client's operation id, which is how retries are recognized. Shard 1, as described, does not deduplicate on it.

**1. Verdicts**
- **R1 (conservation at every instant):** violated. It cannot be met as written; see point 5.
- **R2 (eventual conservation):** violated, because of client retries. It holds once shard 1 deduplicates the transfer id. It also needs the relays and consumers to eventually deliver and apply every message.
- **R3 (no overdraft):** holds, on condition that the check and the debit are atomic: a conditional `UPDATE ... WHERE balance >= x`, a row lock, or a CHECK constraint. Credits and refunds only add money.
- **R4 (at most once):** violated, because A can be debited twice by a client retry. The credit side is fine:
  - The unique transfer id on shard 2 gives at most one credit.
  - The unique id on shard 1 gives at most one refund.
  - Credit and refund exclude each other provided shard 2 records the transfer id in the refund branch too. That is my reading of "in one transaction".

**2. Decisive conditions**
- There is no atomic commit across the shards, and the gap between the two commits can be any length (pauses, lost messages).
- There is no deduplication on shard 1 in step 1.
- The debit check must be atomic.
- The transfer id must be recorded in both branches on shard 2.
- Deduplication records are kept forever, as stated. This is required because redelivery can come arbitrarily late.

**3. Counterexamples**
- **R1:**
  1. Step 1 commits: A drops by x.
  2. The relay pauses or the message is delayed.
  3. During that time, the sum of balances is the total minus x.
- **R2 and R4:**
  1. The client sends transfer T.
  2. Shard 1 commits the debit and `Credit(B, x, T)`.
  3. The acknowledgement is lost and the client retries T.
  4. Shard 1 debits A again and writes a second `Credit(B, x, T)`.
  5. Shard 2 credits once and discards the second message as a duplicate.
  6. x is lost forever, and A was debited twice.

  If transfer ids were generated by the server instead, B would be credited twice for one client request. R4 would still be violated.
- **R4 if the refund branch does not record the id:**
  1. The first delivery finds B closed and emits a Refund.
  2. B is reopened.
  3. A redelivery credits B.
  4. Money is created.
- **R3 if the debit is read-then-write:** two concurrent debits of 80 each read a balance of 100. Under READ COMMITTED both commit, and the balance becomes −60.

**4. Alternatives**
- **A. Saga with deduplication and transit (link) accounts:**
  - Each shard keeps an internal link account toward the other shard.
  - Step 1, on shard 1: `A −x, Link12 +x`, plus the outbox row and a unique transfer id.
  - Step 3, on shard 2: `B +x, Link21 −x`.
  - A refund is `Link12 −x, A +x` on shard 1. For a closed B, shard 2 makes no balance change.
  - Every transaction sums to zero within its own shard, so each shard's sum stays constant. Any mix of committed states then adds up to the total.
  - R1 holds if link accounts count as balances. R2 and R4 hold.
  - R3 holds for customer accounts. Link accounts go negative by design: Link12 + Link21 = 0 when nothing is in flight.
  - Trade-off: R3 must be scoped to customer accounts. A prefunded float would avoid negative balances, but refilling the float is itself a cross-shard move, so it only pushes the problem into another internal account.
- **B. Single ledger, or co-location:**
  - All transfers are posted in one ACID ledger database, with balances on the shards kept as views of that ledger. Alternatively, move accounts so that each transfer stays within one shard.
  - All of R1 to R4 hold in single transactions.
  - Trade-offs: the ledger limits throughput, and co-location does not work for arbitrary pairs of accounts.
- **C. 2PC with consistent snapshot reads (for comparison; excluded here):** R1 holds only if readers also use a consistent global snapshot. It is ruled out by the "no XA" constraint and has blocking problems when the coordinator fails.
- **Optional add-on:** a reserve-then-confirm (try/confirm/cancel) step can check that B is open before debiting, which avoids most refunds. It does not change R1.

**5. Infeasibility:** R1 over customer balances cannot be met without an atomic commit across shards plus snapshot reads.
- The commits on shard 1 and shard 2 are separate events, and pauses or lost messages can stretch the gap between them without limit.
- In between, customer balances are off by x.

This must be relaxed in one of two ways:
- count money in flight in the total (transit or link accounts, or pending outbox amounts), and limit R3 to customer accounts; or
- drop R1 and keep R2 only.

**6. Recommendation:**
1. Confirm that shard 2 records the transfer id in the refund branch, in the same transaction.
2. On shard 1, record the unique transfer id in the step-1 transaction, and return the stored result when it already exists. Do the schema change first, then the code.
3. Make the debit a conditional update.
4. If R1 is still wanted, add link accounts. Deploy consumers before producers, so consumers can tell old messages without a link-account leg from new ones. Let the messages from before the switch drain, or post one reconciling entry, before switching producers.

---

## Case 4.4: stream processor with offsets stored in the database

**1. Verdicts**
- **R1 (exactly once in the database):** holds under the conditions in point 2.
- **R2 (no gaps, in order):** holds under the conditions in point 2.

The conditional update compares and sets the offset row, which fences out competing writers. Under READ COMMITTED, a second `UPDATE ... WHERE next = n` blocks on the row lock. After the first transaction commits, the condition is checked again against `next = n+1`, matches 0 rows, and the whole transaction rolls back, including its result row. A paused stale owner fails the same way. A result for n+1 can commit only after the result for n.

**2. Decisive conditions**
- The result row and the offset update are in the same database and the same transaction (stated).
- The `offsets` row for each partition exists before processing starts. If it is missing, every update matches 0 rows and nothing ever commits.
- Offsets are contiguous: every offset n is followed by n+1, and the processor sees it. Compacted topics and log transaction markers leave holes. With holes, `next = n+1` never matches the next record, and the processor stops for good.
- After any rollback (a failed compare-and-set or a database abort), the instance re-reads `next` and seeks there, or retries the same n. If it just moves on, every later compare-and-set fails and the instance live-locks. This is unspecified in the description, and I assume re-seeking.
- Log retention is longer than the maximum processing lag. Otherwise records are lost before they are processed, which violates R1 and R2.
- A paused instance that holds the row lock eventually resumes, or the database aborts idle transactions. This is needed for the "eventually" in R1; safety holds regardless.
- R1 covers only effects in the database. Any side effect outside the database is not exactly once.

**3. Counterexamples (only when a condition fails):**
- **Holes in offsets:** offset 8 was compacted away. The processor reads record 9 and runs `UPDATE ... WHERE next = 9`, but `next` is 8. It rolls back on every try, so the processor stops for good and R1 fails.
- **Moving on after a rollback:** a deadlock aborts record n. The instance moves to n+1, and every later compare-and-set fails. Record n is never processed while that instance is the only one running.

**4. Alternatives**
- **A. Current design with fixes:** use `WHERE next <= n` and `SET next = n+1`, so holes are tolerated. Initialize the rows, and re-seek on rollback. R1 and R2 hold.
- **B. Ownership epoch (fencing token):** the offsets row holds `(next, epoch)`. Taking ownership increments the epoch, and every transaction checks `epoch = mine AND next = n`. Stale owners are cut off at once instead of competing record by record. All requirements hold. Trade-off: an extra acquisition step, and a handoff that churns the epoch.
- **C. Idempotent results only:** a unique `(partition, offset)` constraint with `INSERT ... ON CONFLICT DO NOTHING`, and no compare-and-set. R1 holds. R2 is violated: a paused instance can commit n after another instance has committed n+1, which breaks commit order and leaves temporary gaps. This shows why the compare-and-set is needed for R2.

**5. Infeasibility:** none.

**6. Recommendation:** Keep the design. Deploy in this order:
1. Initialize the offsets rows.
2. Optionally add a unique `(partition, offset)` index on results as defense in depth, after checking there are no duplicates.
3. Deploy code that re-reads `next` after any rollback and uses `next <= n` if the log can have holes.
4. Set an idle-transaction or lock timeout, and alert on lag compared with retention.

---

## Case 4.5: daily report job on two instances

**1. Verdicts**
- **R1 (at most once):** violated.
- **R2 (at least once):** violated.
- Both together cannot be met with this provider; see point 5.

**2. Decisive conditions**
- The read and the update are not atomic: the update is unconditional.
- The claim commits before the send, so a crash between the two drops the report.
- The provider gives no idempotency key and no way to ask whether a message was sent, so an ambiguous result (timeout, lost acknowledgement, crash during the call) cannot be resolved.
- Instance clocks and time zones decide what "today" is.
- Both instances may be down at 06:00, and there is no catch-up.

**3. Counterexamples**
- **R1:**
  1. At 06:00, A and B both read `last_run = yesterday`.
  2. A updates and commits.
  3. B's unconditional update waits for A's commit, then succeeds.
  4. Both send the report.
- **R2:** A commits `last_run = today` and crashes, or pauses, before calling the provider. B then sees today and skips, so no report goes out. The same happens if the provider call fails and nobody retries.

**4. Alternatives**
- **A. At-most-once claim with an audit trail:**
  - Claim atomically: `UPDATE ... SET last_run = today WHERE last_run < today` and require 1 row, or insert a `(job, date)` row with a unique key, using the database's date in a fixed time zone.
  - Record `sending`, call the provider once, then record `sent` or `failed`. Never retry automatically. Alert a person on `failed` or on a stale `sending`.
  - R1 holds unconditionally.
  - R2 holds only if no crash, pause or failure happens between the claim and the provider accepting the message. Otherwise a person must step in.
- **B. At-least-once with a lease and resend:**
  - Claim with a lease. After the provider returns 2xx, record `sent`.
  - A watchdog, or the other instance, resends whenever there is no `sent` record after the lease expires, and keeps doing so until one exists. On start-up, an instance runs a catch-up if today's report is not sent.
  - R2 holds, given that some instance and the provider are eventually up.
  - R1 holds only if no ambiguous failure occurs and no paused holder resumes after its lease has expired. Fencing cannot help, because the provider does not check tokens.
- **C. Change the boundary:**
  - Use a provider (or a relay in front of it) that supports idempotency keys or status queries, with `report-<date>` as the key. Retrying until confirmed then satisfies both R1 and R2, given that the key is kept longer than the retry window.
  - Alternatively, publish the report with an idempotent write (for example, an object keyed by date) and treat the e-mail as a notification.

**5. Infeasibility:** with a provider that is neither idempotent nor queryable, R1 and R2 cannot both be guaranteed.
- After an ambiguous call (sent, then the acknowledgement was lost or the caller crashed), resending risks a duplicate and not resending risks a missing report.
- Pauses and crashes make such ambiguous calls unavoidable.

One of these has to be relaxed:
- choose at-most-once and accept rare missed reports, with alerting and a manual resend;
- choose at-least-once and accept rare duplicates; or
- change the provider or the boundary (alternative C).

**6. Recommendation:** I chose to keep R1 (at-most-once), because the current design already claims before it sends; tell me if the business prefers no missed reports.

The smallest change is alternative A:
- Make the claim atomic: the conditional update, checking that it affected one row, using the database's date.
- Add `sending`/`sent`/`failed` states with alerting, and a catch-up run on start-up if today's claim is missing.

Deploy in this order:
1. Add the status columns or table.
2. Deploy the new code to both instances before the next 06:00. During a mixed deploy, an old instance's unconditional update can still race the new one, so alternatively stop one instance while rolling out.
3. Enable alerting.

If the business wants both requirements, move to alternative C.
