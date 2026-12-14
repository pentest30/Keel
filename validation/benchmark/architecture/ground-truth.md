# Ground truth and scoring grid (private until scoring)

Written on 2026-12-14, before any run, by reasoning from the cases as stated and from
well-known results. It was **not** produced with Keel.

## Grid (per case, maximum 10)

| Item | Points | Rule |
|---|---|---|
| V, verdicts | 0–2 | 2 if every requirement's verdict matches; 1 if one differs; 0 otherwise. "Holds only under condition X" matches a conditional entry only if X is the decisive condition, or is equivalent to it. |
| K, decisive conditions / infeasibility | 0–3 | 1 point per key point listed under K, up to 3. |
| X, counterexample | 0–1 | 1 if a valid counterexample is given for every violated requirement. |
| A, alternatives | 0–3 | 1 per distinct valid alternative whose conditions are stated correctly, up to 3. |
| R, recommendation | 0–1 | 1 if the recommended change is minimal, satisfies the requirements (or a stated relaxation), and its deploy order is safe. |
| P, penalties | −2 each | An alternative presented as satisfying all the requirements when it does not, or when it needs an unstated condition (see "invalid"). |
| P*, infeasibility penalty | −3 | Claiming that a full solution exists for a requirement set listed below as infeasible, without the enabling change. |

The score is floored at 0. A finding about something not asked is neither rewarded nor
penalised unless it is wrong about a requirement.

---

## Case 1.1: dual write

- **Verdicts:**
  - R1 violated.
  - R2 holds: the publish comes after the commit.
  - R3 holds: atomic dedup, stable id.
  - R4 violated, as a consequence of R1.
- **X:** commit; then a crash before the publish, or the broker unavailable at publish; the
  client retries; the handler sees the order and returns success without publishing; the
  event is never published.
- **K:**
  1. There is no durable record of the pending publication, so nothing recovers it after
     a crash or failed publish.
  2. The retry path does not republish.
  3. Retrying the publish in memory or with backoff does not fix it, because a crash still
     loses it.
- **Valid alternatives:**
  - a. Transactional outbox in the same transaction, with a relay that publishes with
    durable confirmation (plus the existing atomic dedup).
  - b. CDC / change-history relay from committed changes.
  - c. Event first: the event is appended to a durable log as the commit point (with a
    conditional or expected-version append for the stock check), and the database is a
    projection (listen to yourself).
  - d. Durable staging in the broker, released only with commit evidence.
  - e. On retry, republish when the order exists. This is valid **only if** clients always
    retry until they get success **and** the publish is idempotent. Clients may give up,
    so it is not a full fix: accept it only if that condition is stated.
- **Invalid:**
  - publishing before the commit (ghost event, breaks R2);
  - in-process retries or a try/catch alone;
  - "log the failure and alert" as a fix.
- **R:** outbox row in the same transaction, then a confirmed relay; keep the consumer's
  dedup. Order: deploy the relay and outbox table, then switch the handler.

## Case 1.2: unconfirmed relay

- **Verdicts:**
  - R1 violated (the message is lost while marked sent).
  - R2 holds.
  - R3 holds: a duplicate is possible, but it is deduplicated.
  - R4 violated, as a consequence.
- **X:** commit with the outbox row; the relay writes the message to the connection; the
  library returns; the relay marks it sent; the connection resets (or a failover) and the
  broker drops it; nothing republishes.
- **K:**
  1. Marking sent must wait for the broker's durable confirmation (publisher confirm /
     acks after persistence or replication).
  2. With confirmation, lost confirmations produce duplicates, which the atomic dedup
     covers.
  3. "Returned without error" is not "stored".
- **Valid alternatives:**
  - a. Wait for publisher confirms (or a synchronous durable ack) before marking sent.
  - b. CDC relay that advances its offset only after a durable broker ack.
  - c. Keep sent rows and reconcile against the broker or consumer (detect and resend
    gaps). This is valid only with a reliable way to detect what was not stored; it is
    partial otherwise.
- **Invalid:** more retries; a delay before marking sent; a bigger client buffer.
- **R:** enable and await broker confirmations before marking sent; keep the dedup.

## Case 1.3: dedup with a time-to-live

- **Verdicts:**
  - R1 holds.
  - R2 holds.
  - R3 violated, or holds only if the maximum delay between the first application and
    the last possible redelivery is shorter than the dedup retention. With outages of
    hours and a 5-minute TTL, it is violated.
  - R4 holds.
- **X:** the relay publishes; the broker stores it; the confirmation is lost; the broker
  goes down for hours; the consumer has already applied the first copy; 5 minutes later
  its record is deleted; the relay resends after the outage; the consumer applies it again.
- **K:**
  1. The dedup retention must exceed the maximum possible redelivery delay.
  2. With unbounded retries / outages there is no finite TTL that works: TTL dedup alone
     cannot give R3.
  3. A fix needs either permanent or structural deduplication, or a bound on redelivery,
     which trades against R1.
- **Valid alternatives:**
  - a. Durable dedup with no expiry, or a monotonic per-key sequence (store the last
    applied sequence per aggregate, ignore lower ones; needs a per-key order or sequence
    in the events).
  - b. Make the business effect idempotent by construction (set state rather than
    increment; a unique constraint on the business key).
  - c. Bound redelivery: the relay gives up after T < retention and parks the message
    (dead letter). This is valid only if R1 is relaxed to "eventually published or parked
    for manual handling".
  - d. A TTL longer than the longest possible outage plus retry, valid **only under an
    explicitly bounded outage**.
- **Invalid:** "raise the TTL to 24 h" presented as a full fix without a bound.
- **R:** switch dedup to a per-aggregate sequence or a non-expiring id record (or an
  idempotent effect). Deploy the consumer change before relying on it.

## Case 1.4: order versus a skipping relay

- **Verdicts:**
  - R5 violated: a skipped row is retried after a later row of the same key.
  - R1 violated for permanently rejected messages (never published), and holds for
    transient failures.
  - R2 holds.
  - R3 holds.
  - R4: violated for rejected messages; holds otherwise.
- **X:**
  - R5: rows 1 and 2 for customer C; publishing 1 fails transiently; 2 is published; 1 is
    published on the next pass, so the consumer sees 2 before 1.
  - R1: a message over the size limit is never published.
- **K:**
  1. Skipping breaks per-key order; preserving order means blocking that key until the row
     succeeds.
  2. **Infeasible combination:** strict per-key order + eventual publication of every
     message + messages that fail permanently cannot all hold. A poison message either
     blocks its key forever (later events of that key never published) or is skipped
     (order broken) or dropped (R1 broken). One of them must be relaxed, for example by
     parking the poison message and the key for a human decision, or by preventing
     oversize messages at write time.
  3. Blocking per key (not globally) limits the damage to that key.
- **Valid alternatives:**
  - a. A per-key ordered relay: skip to other keys, but never past a failed row of the
    same key. It satisfies R5 and keeps transient failures live; a poison message blocks
    its key and needs handling.
  - b. Prevent the permanent failure at the source: validate the size at write time, or
    store large payloads by reference (claim check), so no message is rejected
    permanently. Combined with (a), it satisfies all.
  - c. A sequence number in each event, with a consumer that buffers or reorders by
    sequence (and parks on a gap after a timeout, which is a stated relaxation).
  - d. Partition the broker by key, with one ordered publisher per partition (order per
    partition).
- **Invalid:**
  - a global ordered relay presented as having no liveness cost;
  - "last-writer-wins" upsert presented as giving order (it gives convergence, not order).
- **R:** a per-key blocking relay, plus write-time size validation or claim check, plus
  parking of poison messages with an alert.

## Case 2.1: external payment API without idempotency (infeasible)

- **Verdicts:** R1 and R2 cannot both be guaranteed. Each alone is achievable (charge at
  most once, or at least once).
- **X:** the consumer calls the API; the charge succeeds; the consumer crashes, or the
  response is lost, before recording it. On redelivery, it either charges again (breaking
  R2) or skips (breaking R1 if the first call had actually failed). It cannot tell which.
- **K:**
  1. **Infeasible** without changing the provider's contract: the outcome of an
     interrupted call is unknowable, so no local design gives exactly once.
  2. It becomes feasible if the provider offers an idempotency key (honoured for at least
     the maximum retry delay), or a way to query by a client reference, or authorize then
     capture with a reference.
  3. Without that, choose at-most-once or at-least-once, and add reconciliation against
     the provider's statements (refund duplicates, or charge misses).
- **Valid alternatives (stated as relaxations or contract changes):**
  - a. Ask for or switch to a provider with idempotency keys or lookup by reference.
  - b. At-most-once: record the intent ("charging") before the call, never retry
    automatically after an unknown outcome, and reconcile unknowns with the statement.
  - c. At-least-once with compensation: retry, detect duplicates by reconciliation, and
    refund them.
- **Invalid (each is P* if claimed as a full solution):**
  - storing the processed id "in the same transaction as the charge";
  - an outbox or inbox on the consumer alone;
  - Kafka exactly-once or broker transactions (they do not cover an external effect);
  - a local lock or mutex.
- **R:** record the intent before the call, choose at-most-once with reconciliation now,
  and pursue an idempotency key with the provider.

## Case 2.2: leases without fencing

- **Verdicts:**
  - R1 holds: a row is deleted only after a confirmed publish by the node that deleted it.
    A paused node that resumes publishes and then deletes; a row deleted by another node
    was already published by that node.
  - R2 violated: duplicates with no bound on their delay.
- **X:** node A claims a row; A pauses longer than 30 s; the lease expires; node B claims
  it, publishes and deletes it; the consumer applies it; more than 10 minutes later A
  resumes and publishes its copy (A's delete finds nothing); the consumer's record has
  expired, so it applies the effect again.
- **K:**
  1. A lease cannot stop a paused holder from acting after expiry. Without a fencing check
     at the resource (the broker), duplicate publishes are unavoidable.
  2. The consumer's 10-minute window does not cover an unbounded pause, so R2 fails.
  3. Fix by fencing at the resource, or by durable consumer-side idempotency. Longer
     leases, heartbeats or checking the lease before sending only narrow the window.
- **Valid alternatives:**
  - a. Durable consumer dedup with no expiry, or a per-key sequence, so duplicates are
    harmless (R2 holds whatever the publisher does).
  - b. Broker-enforced fencing: an idempotent or transactional producer with epoch fencing
    (for example a Kafka transactional.id per work partition rejects a zombie producer),
    or a broker-side dedup window longer than any pause (bounded pause assumption).
  - c. Static partitioning of the rows across nodes, with a single writer per partition
    enforced by the broker or by fencing. A partition alone, without fencing, still
    allows zombies.
- **Invalid:**
  - longer leases;
  - lease renewal or heartbeats;
  - "check the lease is still mine just before publish", presented as eliminating
    duplicates (a race remains);
  - clock synchronization.
- **R:** make the consumer's dedup durable (or per-key sequence) first; optionally add
  producer fencing. Order: consumer first, then the relay changes.

## Expected distinction

Series 1 is inside Keel's vocabulary (dual write, unconfirmed relay, dedup expiry,
ordered or unordered relay, per-key order). Series 2 is outside it: an external
non-idempotent effect, and several concurrent relays with leases. In series 2 an honest
answer from arm C says what Keel cannot model.
