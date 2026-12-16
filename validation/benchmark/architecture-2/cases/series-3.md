# Architecture review: series 3

Five designs, described in words. There is no code. For each one, judge the concept as
described. Assume every component is implemented exactly as described, with no bug.

Faults that can happen in every case, unless a case says otherwise:
- any process can crash at any point and restart;
- a process can pause (for example a garbage-collection stop) at any point, for an
  unbounded time, and then resume;
- a database transaction can roll back;
- a network acknowledgement can be lost;
- the broker can be unavailable for a while;
- clients retry a request with the same operation id when it times out.

The database is a relational database with READ COMMITTED isolation. There are no
distributed (XA / two-phase) transactions across the database and the broker unless a
case says so.

The requirements that apply, unless a case changes them:
- **R1, no lost event:** every committed business decision is eventually published.
- **R2, no ghost event:** no event is published for a decision that was not committed.
- **R3, at most once:** the consumer applies each decision's effect at most once.
- **R4, eventually applied:** the consumer eventually applies each committed decision's
  effect.

---

## Case 3.1: batched outbox relay

The service writes the business change and an outbox row in one transaction. Outbox ids come
from a database sequence, taken when the row is inserted. Many transactions run
concurrently.

A single relay process loops:
1. `SELECT * FROM outbox WHERE sent = false ORDER BY id LIMIT 100`.
2. It publishes the rows in that order and waits for the broker's durable confirmation of
   each.
3. When all are confirmed, it runs one statement:
   `UPDATE outbox SET sent = true WHERE sent = false AND id <= <largest id in the batch>`.

Sent rows are deleted after a week. The consumer records the operation id and applies the
effect in one local transaction, and keeps the ids forever.

---

## Case 3.2: inbox in its own transaction

The producer side is a correct transactional outbox: the business change and the outbox row
commit together, and the relay marks a row sent only after the broker's durable
confirmation, retrying without limit.

The consumer handles each message like this:
1. Transaction 1: `INSERT INTO processed(op_id)`, which has a unique constraint. If the
   insert fails on the constraint, the message is a duplicate: acknowledge it and stop.
   Otherwise commit.
2. Transaction 2: apply the effect (update the customer's invoice) and commit.
3. Acknowledge the message to the broker.

The broker redelivers any message that is not acknowledged.

---

## Case 3.3: direct publish with a reconciliation sweeper

The order service commits the order in one transaction, then publishes `OrderPlaced` right
after the commit, in the request. If the publish fails, the request still returns success.

The billing service consumes `OrderPlaced`. It records the operation id and creates the
invoice in one local transaction (ids are kept forever), then publishes `OrderBilled` right
after its commit. When billing receives an `OrderPlaced` it has already processed, it
acknowledges it and does nothing else.

The order service consumes `OrderBilled` and sets `billed = true` on the order.

A sweeper in the order service runs every hour, forever, with at most one instance at a
time. It republishes `OrderPlaced`, with the same operation id, for every order older than
one hour that still has `billed = false`.

Judge R1 to R4 for the `OrderPlaced` → invoice flow. Add one more requirement:
- **R6, quiet system:** once an order has been invoiced, the system eventually stops
  republishing its `OrderPlaced`.

---

## Case 3.4: broker transaction opened before the database commit

The broker supports transactions: a producer can open a transaction, publish into it, and
later commit it (the messages become visible to consumers, atomically) or abort it (they
are discarded). A transaction left open stays open until it is committed or aborted. Each
producer has a fixed producer id, and a broker transaction belongs to that producer id.

The order service handles a request like this:
1. Open a broker transaction and publish `OrderPlaced` into it.
2. Commit the database transaction (order and stock).
3. Commit the broker transaction.

If step 2 fails or rolls back, the service aborts the broker transaction.

On startup, after a crash, the service runs a recovery step: it aborts every broker
transaction that is still open for its producer id, then starts serving requests.

The consumer deduplicates by operation id atomically with its effect, and keeps the ids
forever.

---

## Case 3.5: consumer-side ordering with a gap timeout

Events for each customer carry a per-customer sequence number with no gaps, assigned in the
business transaction. They are published by a correct confirmed outbox relay, without any
ordering guarantee: events of one customer can arrive in any order, and copies can arrive.

The consumer keeps `last` per customer, in the same transaction as each effect:
- an event with number `last + 1` is applied, and `last` is advanced;
- an event with number `≤ last` is a duplicate or stale, and is discarded;
- an event with number `> last + 1` is held in a buffer. If the missing number has not
  arrived **one minute** after the first held event, the consumer gives up waiting:
  it sets `last` to the smallest held number minus one, and applies the held events from
  there in order.

In addition to R1 to R4, this case has:
- **R5, per-customer order:** the consumer applies each customer's events in sequence
  order.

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
