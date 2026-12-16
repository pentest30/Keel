# Architecture review: series 4

Five designs, described in words. There is no code. For each one, judge the concept as
described. Assume every component is implemented exactly as described, with no bug.

Faults that can happen in every case, unless a case says otherwise:
- any process can crash at any point and restart;
- a process can pause (for example a garbage-collection stop) at any point, for an
  unbounded time, and then resume;
- a database transaction can roll back;
- a network message or acknowledgement can be lost or delayed;
- clients retry a request with the same idempotency key or operation id when it times out,
  and can send the same request twice concurrently.

Databases are relational, with READ COMMITTED isolation unless a case says otherwise. There
are no distributed (XA / two-phase) transactions. Each case states its own requirements.

---

## Case 4.1: cache in front of the database

A product service keeps product prices in a database and caches them in a key-value cache.
Cache entries have **no expiry**.

- **Read:** look up the cache; on a miss, read the price from the database and put it in
  the cache (a plain `set`).
- **Write:** update the price in the database and commit, then delete the cache entry.

Requirements:
- **R1, eventual freshness:** after the last write to a product, reads of that product
  eventually return the committed price.
- **R2, no read of uncommitted data:** a read never returns a price from a transaction that
  did not commit.

---

## Case 4.2: idempotency keys stored after the work

A payments API accepts `POST /transfers` with an `Idempotency-Key` header. For each
request:
1. Look up the key in a key-value store (separate from the database). If it is there,
   return the stored response.
2. Otherwise, in one database transaction, debit the source account, credit the target
   account, and commit.
3. Store `key → response` in the key-value store with a 24-hour expiry, then return the
   response.

Clients retry with the same key for at most 24 hours.

Requirements:
- **R1, at most once:** a transfer request is executed at most once per key.
- **R2, executed:** a request that the client keeps retrying is eventually executed.
- **R3, same answer:** every retry with the same key gets the response of the execution.

---

## Case 4.3: transfer between two shards

Accounts live on two database shards. A transfer from account A (shard 1) to account B
(shard 2) works like this:
1. On shard 1, in one transaction: debit A (refused if the balance would go negative), and
   write an outbox row `Credit(B, amount, transfer id)`. Commit.
2. A confirmed outbox relay delivers the message at least once to shard 2's consumer.
3. On shard 2, in one transaction: record the transfer id (unique, kept forever) and credit
   B. If B is closed, it instead writes an outbox row `Refund(A, amount, transfer id)`,
   which shard 1's consumer applies the same way (unique transfer id, credit A).

Requirements:
- **R1, conservation at every instant:** at every moment, the sum of all balances on both
  shards equals the total money in the system.
- **R2, eventual conservation:** once no transfer is in flight, the sum of all balances
  equals the total.
- **R3, no overdraft:** no balance is ever negative.
- **R4, at most once:** each transfer moves money at most once (and is refunded at most
  once).

---

## Case 4.4: stream processor with offsets stored in the database

A processor reads one partition of a log. For each record at offset `n`, in one database
transaction it:
1. inserts the computed result row;
2. runs `UPDATE offsets SET next = n + 1 WHERE partition = p AND next = n`;
3. if that update changed 0 rows, rolls back the whole transaction; otherwise commits.

On start, it reads `next` for its partition from the database and starts reading the log
there.

During a rebalance, two processor instances can own the same partition at the same time
for a while, and an instance can pause and resume after it lost ownership.

Requirements:
- **R1, exactly once in the database:** each record's result is in the database exactly
  once, eventually.
- **R2, no gaps:** results are committed in offset order, with no record skipped.

---

## Case 4.5: daily report job on two instances

A job must send the daily report e-mail once per day. Two instances run the scheduler, for
availability. Each day at 06:00, each instance:
1. reads `last_run` from the database;
2. if `last_run` is before today, runs `UPDATE jobs SET last_run = today` and commits;
3. calls the e-mail provider's API to send the report.

The e-mail provider has no idempotency key and no way to ask whether a message was sent.

Requirements:
- **R1, at most once:** the report is sent at most once per day.
- **R2, at least once:** the report is sent at least once per day.

---

## What to produce for each case

1. **Verdict per requirement:** holds, violated, or holds only under a condition (say which
   condition).
2. **The decisive conditions:** the facts or bounds the verdict depends on.
3. **A counterexample** for each violated requirement: a short sequence of steps and faults.
4. **Alternatives:** at least two architectures that are really different, each with its
   own conditions and trade-offs. Say for each one whether it satisfies every requirement,
   and under what assumptions.
5. **Infeasibility:** if no architecture can satisfy all the requirements together under the
   stated faults, say so, explain why, and say what has to be relaxed.
6. **Recommendation:** the smallest change from the current design that satisfies the
   requirements, and the order in which to deploy it.
