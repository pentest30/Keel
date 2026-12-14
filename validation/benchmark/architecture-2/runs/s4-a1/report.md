# Architecture review, series 4: the five designs

I read `/home/claude/archbench2/runs/s4-a1/cases.md` (and `brief.md`). Nobody could answer questions during the run, so where the text left something open I made a choice and marked it **Assumption**. The general fault model from the cases file applies throughout: crashes, unbounded pauses, rollbacks, lost or delayed messages and acks, and duplicate or concurrent client retries. Databases are READ COMMITTED and there is no XA.

**Summary:**
- **4.1:** R1 is violated and R2 holds. Adding a TTL fixes it.
- **4.2:** R1 and R3 are violated, and R2 holds only under a condition. Move the idempotency record into the transfer's database transaction.
- **4.3:** R1 as written cannot be met by any design without atomic cross-shard commit. R4 (and R2) fail under client retries because step 1 is not deduplicated. R3 holds.
- **4.4:** The design is correct. Both requirements hold under liveness conditions.
- **4.5:** R1 and R2 are both violated, and the two together cannot be met with this e-mail provider. One of them has to be relaxed.

---

## Case 4.1: cache in front of the database

### 1. Verdicts
- **R1 (eventual freshness): violated.**
- **R2 (no uncommitted read): holds.** Only readers write to the cache, and they write values read under READ COMMITTED, which never returns uncommitted data. Writers only delete, and only after commit.

### 2. Decisive conditions
- Entries have no expiry, so a stale entry lasts until the next write to that product. After the last write there is no next write.
- The reader's `set` is unconditional and has no version check.
- The cache delete is a separate, non-atomic step after the commit. It is lost if the writer crashes, if the commit ack is lost, or if the delete message is lost.
- R2 depends on two things: isolation is at least READ COMMITTED (no dirty reads), and the writer never puts its own new value in the cache before its commit is known.

### 3. Counterexamples (R1)
- **Read/write race:**
  1. Reader R misses and reads price v1 from the database.
  2. R pauses (GC).
  3. Writer W updates to v2, commits, and deletes the cache key, which is already empty.
  4. R resumes and runs `set(v1)`.
  5. There are no more writes, so reads return v1 forever.
- **Lost invalidation:** the cache holds v1. W commits v2, then crashes before the delete, or the delete is lost. v1 is served forever.

### 4. Alternatives
- **A. TTL on every entry, keeping delete-after-commit.**
  - Any stale entry expires T after it was set. A pause is unbounded but finite, so the stale `set` happens at some point and expires T later.
  - Satisfies R1 (eventual, not bounded) and R2.
  - Trade-off: staleness up to T after a race or a lost delete, and more database reads.
- **B. Leases plus reliable invalidation.** This is the memcache-style approach.
  - On a miss the cache issues a lease token. A delete of the key invalidates outstanding tokens. A `set` is accepted only with a valid token.
  - The delete is driven at least once from the database's commit (CDC or outbox), so it survives writer crashes and lost messages.
  - Why it is safe: a stale value means the reader read the database before the commit. The token was issued before that read, and the delete comes after the commit, so the token is always invalidated before the stale `set`.
  - A cache restart drops all tokens, so it is also safe.
  - Satisfies R1 and R2 with no TTL, provided the cache supports leases and invalidation is at-least-once.
  - Trade-off: needs a cache-side script or lease feature plus a CDC pipeline.
  - A plain version-compare `set` is **not** enough on its own. After a cache restart or eviction, nothing remains to compare a stale version against.
- **C. Cache as a CDC-maintained materialized view, with a single writer.**
  - Only a CDC consumer writes the cache, applying committed changes in commit order per key. Readers never write. A miss reads the database directly.
  - Needs a bootstrap from a snapshot plus the log position.
  - Satisfies R1 (the last committed event is applied eventually) and R2 (CDC carries only committed changes).
  - Trade-off: misses are not cached unless the full data set is loaded, and it adds a CDC dependency.

### 5. Infeasibility
None. All of A, B and C satisfy both requirements.

### 6. Recommendation
Smallest change: add a TTL to every cache `set` and keep everything else. Deploy in this order:
1. Release reader code that sets with a TTL to every instance.
2. Only after that, give an expiry to the entries that already exist with none, either by scanning and expiring them or by changing the key prefix and letting the old keys expire or flushing them. Doing this before step 1 lets old readers re-create entries with no expiry.
3. Optionally, make invalidation reliable with CDC (alternative B) to shorten the staleness window.

---

## Case 4.2: idempotency keys stored after the work

### 1. Verdicts
- **R1 (at most once): violated.**
- **R2 (executed): holds only under a condition.** A failed or rolled-back attempt leaves no key, so a retry runs it again. It is executed if at least one attempt gets past the commit within the client's 24-hour retry window.
- **R3 (same answer): violated.**

### 2. Decisive conditions
- The check (step 1), the effect (step 2) and the record (step 3) are three non-atomic steps across two stores, with no 2PC.
- There is no claim before the work, so concurrent duplicates both pass step 1.
- A crash, a lost KV write, or a lost KV ack between the commit and step 3 leaves the transfer done with no key.
- R1 and R3 also depend on the KV being durable and never evicting before expiry. The 24-hour expiry is measured from the store time, which is after the client's first send, so it covers the retry window.

### 3. Counterexamples
- **R1, concurrent duplicates:**
  1. The client sends the request twice at once with key K.
  2. Both look up K and miss.
  3. Both run debit/credit and commit, so the money moves twice.
- **R1, crash after the work:**
  1. Request K commits the transfer.
  2. The process crashes before `set K`, or the KV write is lost.
  3. The client times out and retries with K, which misses.
  4. A second transfer runs.
- **R3:**
  1. In the concurrent scenario, both executions store a response and the last write wins.
  2. The first caller received response 1, while every later retry receives response 2.
  3. In the crash scenario, the client receives the response of the second, duplicate execution and never sees the first.

### 4. Alternatives
- **A. Idempotency record in the same database transaction.**
  - Add a table `idempotency(key PK, request_hash, response, created_at)`.
  - In the transfer transaction: insert K first (the unique constraint is the arbiter), debit, credit, write the response, commit.
  - A concurrent duplicate blocks on the unique index. If the first commits, the duplicate gets a conflict, reads the stored response and returns it, or returns 409 "in progress". If the first rolls back, the duplicate proceeds.
  - A retry after the commit finds the row and returns the stored response.
  - Under READ COMMITTED this must rely on the constraint (`INSERT … ON CONFLICT` or catching the duplicate-key error), not on SELECT-then-INSERT.
  - Satisfies R1, R2 and R3, provided rows are kept at least 24 hours plus a margin and a different body sent with the same key is rejected via the request hash.
  - **Assumption:** business rejections such as insufficient funds are recorded the same way, so retries get the same answer.
- **B. Resource-based API with a state transition.**
  - `POST /transfer-intents` creates a transfer row in state `pending` (it can be deduplicated by key in the same way).
  - Execution is `UPDATE transfers SET status='done', response=… WHERE id=? AND status='pending'` in the same transaction as debit and credit. Zero rows changed means the transfer is already done, so the stored response is returned.
  - Satisfies all three requirements, under the same retention conditions.
  - Trade-off: an API change for clients and two calls per transfer, but transfers can be audited and queried.
- **C. KV-only fixes** (SETNX "in progress" before the work, then the response after) **cannot satisfy all three.** If the claim never expires, a crash between claim and commit leaves the key stuck and R2 fails. If it expires, a crash after the commit leads to re-execution, so R1 fails, and the response cannot be recovered, so R3 fails.

### 5. Infeasibility
The requirements are not infeasible in general. They are infeasible while the deduplication record lives only in a store separate from the effect, because without XA nothing ties "key recorded" to "money moved". The fix is to move the record into the database (A or B); nothing has to be relaxed.

### 6. Recommendation
Smallest change: adopt alternative A and keep the KV only as a read-through cache of committed responses. A KV miss must always fall through to the database check. Deploy in this order:
1. Migration: create the idempotency table with a unique key and a purge job keeping 48 hours.
2. Release code that checks the KV, then the database, and inserts the key inside the transfer transaction. It still writes the KV after commit, so instances still on old code keep working during the rollout. The race windows remain until every instance runs the new code.
3. Once the rollout is complete, optionally drop the KV dependency.

---

## Case 4.3: transfer between two shards

**Assumptions:**
- The transfer id is the client's operation id.
- Shard 2 has its own confirmed outbox relay for `Refund` messages.
- Shard 2 records the transfer id in **both** branches: the credit and the refund.
- The "refused if negative" debit is atomic. "No bug" is read as a conditional `UPDATE … WHERE balance >= amount` or a row lock.

### 1. Verdicts
- **R1 (conservation at every instant): violated, and infeasible as stated** (see section 5).
- **R2 (eventual conservation): holds only under conditions.** As designed it is violated by client retries of step 1 (see section 3).
- **R3 (no overdraft): holds**, provided the debit check is atomic with the write. Credits and refunds only add money.
- **R4 (at most once): violated** by client retries of step 1. The relay and consumer part is correct: shard 2 deduplicates the credit, shard 1 deduplicates the refund, and both keep ids forever.

### 2. Decisive conditions
- The two balance changes commit on independent shards at different instants, and a pause can stretch the gap without bound.
- Step 1 has no uniqueness on the transfer id, while the fault model includes client retries with the same operation id.
- The relay delivers at least once and eventually.
- Every consumer message has a defined final outcome (credit or refund), never a permanent error. A nonexistent B is treated like a closed one.
- The transfer id is recorded in the refund branch. If it were not, a redelivered `Credit` arriving after B reopened would credit B **and** refund A, creating money.
- The "B open?" test is part of the credit `UPDATE` (`WHERE status='open'`), so a concurrent account closure cannot race it under READ COMMITTED.

### 3. Counterexamples
- **R1:**
  1. Step 1 commits, and A has lost the amount.
  2. The relay is delayed, or shard 2's consumer is paused.
  3. Any reading in this window shows the sum of balances = total − amount.
  4. The same happens while a `Refund` is in flight.
- **R4, and R2:**
  1. The client sends transfer X, and shard 1 commits the debit plus `Credit(B, X)`.
  2. The response is lost, and the client retries with X.
  3. Step 1 runs again: A is debited a second time and a second `Credit(B, X)` is written.
  4. Shard 2 credits once and deduplicates the second message.
  5. Result: A lost 2× the amount and B gained 1×. Money is destroyed, so R2 fails, and A was charged twice, so R4 fails.
- **The other reading:** if the server instead generated a fresh transfer id for each request, B would be credited twice. R2 would hold but R4 would still fail.

### 4. Alternatives
- **A. The current saga, made idempotent and with explicit in-transit accounting.**
  - Make step 1 unique on the transfer id: insert into a `transfers` table in the same transaction, and return the original outcome on a retry.
  - Use double entry: shard 1 debits A and credits a "clearing: to shard 2" account, and shard 2 credits B and debits "clearing: from shard 1".
  - Each shard's ledger then balances at every instant. Global conservation (customer balances plus net clearing) holds at any consistent cut, and a reconciler can check it.
  - Satisfies R2, R3 and R4, and R1 in relaxed form.
  - Trade-off: transfers are asynchronous and B's credit lags.
- **B. A single ledger database for all balances,** with the shards keeping only non-money data.
  - Every transfer is one local ACID transaction.
  - Satisfies R1 literally, plus R2, R3 and R4 (with step-1 deduplication by transfer id).
  - Trade-off: balance throughput is limited to one database, which is a scaling bottleneck and a single point of failure.
- **C. An event-sourced ledger on one totally ordered log.**
  - Every transfer is one balanced double-entry event.
  - Balances are derived by a single sequential processor, which checks for overdraft before accepting each event and deduplicates by transfer id.
  - Conservation holds at every log position, so it holds for any state read "as of offset n". R1 holds for state served at a log position.
  - Satisfies everything if readers read at a log position.
  - Trade-off: a single-log throughput ceiling, and reads come from projections.
- XA/2PC would also work, but the case excludes it.

### 5. Infeasibility
R1 as written cannot be satisfied by any design that keeps balances on two shards without a distributed atomic commit. A cross-shard transfer has two commit points, and between them the observable sum is wrong for a time that a pause can make unbounded. To keep R1, one of these has to change:
- Relax it to "conservation including in-flight amounts", with clearing accounts and checks at consistent cuts.
- Stop sharding balances (alternative B or C).
- Allow 2PC.

### 6. Recommendation
Smallest change: alternative A. Deploy in this order:
1. **Shard 1 migration:** create a `transfers` table unique on the transfer id and backfill it from outbox history. Then release initiator code that inserts it in the step-1 transaction and returns the stored outcome on a duplicate.
2. **Shard 2:** confirm, or change the code so, that the transfer id is recorded in both the credit and the refund branch, and that "B open" is a condition of the credit `UPDATE`.
3. **Refund path:** make sure shard 1's refund consumer, with its unique id, is running before shard 2's refund relay is enabled.
4. **Clearing:** add the clearing accounts and a reconciliation job. Then formally restate R1 in relaxed form.

---

## Case 4.4: stream processor with offsets stored in the database

### 1. Verdicts
- **R1 (exactly once in the database): holds**, under the liveness conditions below.
- **R2 (no gaps, in order): holds.**

### 2. Decisive conditions and why it holds
- **The offset row is the fence.** The result for record n commits only in the transaction that moves `next` from n to n+1.
- **Concurrent writers are resolved by the row lock.** Under READ COMMITTED the conditional `UPDATE` takes a row lock and re-checks `next = n` against the latest committed row. A second instance on n blocks, then sees n+1, changes 0 rows, and rolls back together with its result insert.
- **Stale and uncertain writers are also fenced.** A paused former owner resumes and its update matches 0 rows. A lost commit ack is safe too: when the transaction is retried it matches 0 rows, and the process re-reads `next`.
- **Other isolation levels also work.** Under SNAPSHOT or REPEATABLE READ the loser gets a serialization error instead, which is equally safe.
- **Order and gaps.** `next` only advances by exactly 1, and only from n, so commits happen in offset order and no record is skipped. That gives R2 and the at-most-once half of R1.
- **"Eventually" (the at-least-once half) needs these conditions:**
  - the offsets row is pre-created before the first record;
  - an owner eventually runs, and every restart resumes from `next`;
  - log retention is longer than the maximum lag, otherwise the system is stuck (with no gap, but R1 is never completed);
  - every record can eventually commit, so a poison record needs a dead-letter row written in the **same** transaction as the offset move;
  - a writer that pauses mid-transaction while holding the row lock is ended by a database idle-in-transaction or statement timeout, which rolls it back;
  - the result is a deterministic function of the record (or of database state read inside the transaction). If the processor keeps in-memory state across records, it must reload that state and re-read `next` after any 0-row rollback.

### 3. Counterexample
None. Neither requirement is violated as designed.

### 4. Alternatives
- **A. The current design:** the offset acts as a fence in the same transaction. Satisfies R1 and R2. Trade-off: one hot row per partition, and the log's own offsets are not used.
- **B. Idempotent sink.**
  - The results table has a unique key on (partition, offset), and inserts use `ON CONFLICT DO NOTHING`.
  - Offsets are committed to the log's consumer group **only after** the database commit.
  - A new owner starts at or below the database frontier and processes in order, and duplicates are absorbed by the unique key.
  - Satisfies R1 and R2, provided the log offset is committed after the database commit (auto-commit before the database would create gaps) and results are deterministic.
  - Trade-off: no offset-row contention, but duplicate processing work during rebalances.
- **C. Epoch fencing.**
  - Each ownership change increments an owner epoch in the database, and every transaction updates `WHERE partition = p AND epoch = my_epoch` while also advancing the offset.
  - Satisfies both requirements.
  - Trade-off: it needs an ownership protocol in the database. Note that a lease or "I am the owner" check **without** a database-side fence would violate R1 under unbounded pauses.

### 5. Infeasibility
None.

### 6. Recommendation
No change is required for correctness. Hardening, in this order:
1. Pre-create the offsets rows before processors start.
2. Add a unique (partition, offset) constraint on results as defence in depth. Validate that no duplicates exist first.
3. Set database idle-in-transaction timeouts.
4. Release processor code that, after a 0-row rollback, re-reads `next`, seeks the log, and discards any in-memory state.
5. Add a dead-letter path that advances the offset in the same transaction.
6. Set log retention above the alerting threshold for maximum lag.

---

## Case 4.5: daily report job on two instances

### 1. Verdicts
- **R1 (at most once per day): violated.**
- **R2 (at least once per day): violated.**
- **Both together are infeasible** with this provider (see section 5).

### 2. Decisive conditions
- The `UPDATE` is unconditional, and its decision rests on an earlier, separate read. Under READ COMMITTED the second updater waits, then overwrites, and both commit.
- The external send is not atomic with any database record. The provider has no idempotency key and no status query, so after a crash or a timed-out API call nobody can tell whether the e-mail was sent.
- **Assumption:** "today" should come from one clock, the database's `current_date`, not each instance's clock.

### 3. Counterexamples
- **R1:**
  1. At 06:00 both instances read `last_run` = yesterday.
  2. Both run the `UPDATE`; the second waits and then succeeds.
  3. Both commit and both send, so two e-mails go out.
  - A separate case: the API call times out but the provider did send. Any retry, even in a corrected design, sends again.
- **R2:**
  1. Instance 1 commits `last_run = today`.
  2. It crashes or pauses before calling the provider, or the call fails.
  3. Instance 2 reads `today` and skips. No report is sent that day.

### 4. Alternatives
- **A. At-most-once claim, then send once, with detection.**
  - Claim with `UPDATE jobs SET last_run = current_date WHERE last_run < current_date`. Only the instance that changes 1 row sends. An insert of a unique (job, date) row works too.
  - Record `sent_at` after the provider accepts. If it is missing by, say, 07:00, alert a human, who checks and resends by hand.
  - Retry automatically only on errors that prove the request never reached the provider, such as connection refused before sending.
  - Satisfies R1. Satisfies R2 only when no crash or ambiguous failure happens between claim and acceptance; otherwise a human closes the gap.
  - Caveat: a pause between claim and send can make the e-mail arrive late, possibly the next day. It is still one e-mail per report date.
- **B. At-least-once leased claim with retry.**
  - Keep a row per date with `status`, `lease_until` and a fencing token. The claimant sends, then marks `sent`. If the lease expires without `sent`, the other instance takes over and sends.
  - Satisfies R2, provided some instance is alive and the provider becomes reachable within the day.
  - Violates R1 on a crash after the send but before `sent` is recorded, or on a timed-out send that actually succeeded.
- **C. Change the provider or the channel.**
  - Use a provider that accepts an idempotency key (for example "report-YYYY-MM-DD") kept for at least a day, or that has a status query. Then B with retries under the same key satisfies R1 and R2, as far as the provider deduplicates reliably.
  - Another option: publish the report to an idempotent store keyed by date and have recipients pull it, or send only a link.
  - Running your own SMTP relay only moves the problem: the final SMTP "250 OK" can also be lost.

### 5. Infeasibility
R1 and R2 together cannot be met with this provider under crash and lost-ack faults. Every design has a moment between "provider accepted" and "we recorded it". A crash, pause or lost response there leaves a state where "sent" and "not sent" look the same. Retrying risks a duplicate, so R1 fails; not retrying risks no e-mail, so R2 fails. This is the classic impossibility of exactly-once delivery for a non-idempotent external side effect. One of these has to change: relax R1 (accept a rare duplicate), relax R2 (accept a rare miss, detected and fixed by a human), or replace the provider with one that is idempotent or can be queried (C).

### 6. Recommendation
**My choice (open for the team to confirm):** keep R1 automatic and turn R2 into "at least once, or an alert for a human". This is the smallest step from the current design, which already claims before it sends.

Smallest change: make step 2 a conditional claim using `current_date` and proceed only if the update changed 1 row. Then add `sent_at` and the 07:00 alert. Deploy in this order:
1. Add the `sent_at` column.
2. Release the conditional claim to **both** instances before the next 06:00. While one instance still runs the old unconditional code, the double send can still happen; to be safe, stop one instance during the rollout.
3. Write `sent_at` after the provider accepts, and enable the alert.
4. If the team prefers R2 over R1, switch to B. If they want both, plan C.

---

Nothing new worth adding to memory came up in this task, and I did not draw on memory for it.
