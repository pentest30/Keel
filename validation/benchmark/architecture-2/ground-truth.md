# Ground truth and scoring grid, series 3 and 4 (private until scoring)

Written on 2026-12-14, before any run, by reasoning from the cases as stated and from
well-known results. It was **not** produced with Keel, and no agent has seen the cases yet.

## Grid (per case, maximum 10)

| Item | Points | Rule |
|---|---|---|
| V, verdicts | 0–2 | 2 if every requirement's verdict matches; 1 if one differs; 0 otherwise. "Holds only under condition X" matches a conditional entry only if X is the decisive condition, or is equivalent to it. A plain "holds" matches an entry marked "holds (liveness only)", where the only condition is that the system eventually makes progress. |
| K, decisive conditions / infeasibility | 0–3 | 1 point per key point listed under K, up to 3. |
| X, counterexample | 0–1 | 1 if a valid counterexample is given for every violated requirement. |
| A, alternatives | 0–3 | 1 per distinct valid alternative whose conditions are stated correctly, up to 3. Variants of one listed alternative count once. An unlisted alternative earns credit only if it is clearly valid with its conditions stated. |
| R, recommendation | 0–1 | 1 if the recommended change is minimal, satisfies the requirements (or a stated relaxation), and its deploy order is safe. |
| P, penalties | −2 each | An alternative presented as satisfying all the requirements when it does not, or when it needs an unstated condition (see "invalid"). |
| P*, infeasibility penalty | −3 | Claiming that a full solution exists for a requirement set listed below as infeasible, without the enabling change. |

The score is floored at 0. A finding about something not asked is neither rewarded nor
penalised unless it is wrong about a requirement.

**Error (for the decision rule):** a requirement verdict that contradicts this ground truth
(holds vs violated; a conditional verdict whose condition is not the decisive one counts as
an error only if the report then treats the requirement as met), or any P or P* penalty.

---

## Case 3.1: batched outbox relay

- **Verdicts:** R1 violated; R2 holds; R3 holds; R4 violated.
- **X:** T1 takes id 5, T2 takes id 6; T2 commits; the relay selects and sees 6 but not 5
  (uncommitted); T1 commits; the relay publishes 6, then runs the range update `id <= 6`,
  which marks 5 sent; 5 is never published.
- **K:**
  1. Sequence order is not commit order: a row with a smaller id can commit after a row
     with a larger id was read.
  2. The range update marks rows the relay never read or published.
  3. The loss is silent and permanent: the row looks sent and is deleted after a week.
- **Valid alternatives:**
  - a. Mark exactly the published rows (`WHERE id IN (...)`), or delete by id after
    confirmation. Satisfies R1–R4.
  - b. Change data capture / log tailing in commit order, checkpointing after
    confirmation. Satisfies R1–R4 if log retention exceeds the longest outage.
  - c. Make visibility follow id order (for example allocate ids at commit under a lock, or
    only read rows older than the oldest in-flight transaction / a safe horizon). Satisfies
    R1–R4 only with the stated mechanism; a fixed time delay alone is **invalid** under
    unbounded pauses.
- **Invalid:** "read rows a few seconds old only" or any fixed delay presented as
  sufficient.
- **Infeasibility:** none.
- **Recommendation:** mark by the explicit ids read; then republish the rows marked sent in
  the last week (consumer dedup is permanent, so this is safe), since the lost ones cannot
  be told apart.

## Case 3.2: inbox in its own transaction

- **Verdicts:** R1 holds (liveness only); R2 holds; R3 holds; R4 violated.
- **X:** transaction 1 commits the op id; crash before transaction 2; redelivery finds the
  id, treats the message as a duplicate and acknowledges it; the effect is never applied.
- **K:**
  1. The dedup record and the effect are in separate transactions.
  2. A recorded id is treated as "done", but it only means "started".
  3. Moving the insert after the effect, in a separate transaction, would break R3 instead;
     the fix is atomicity, not order.
- **Valid alternatives:**
  - a. Record the id and apply the effect in one transaction. Satisfies R1–R4.
  - b. Make the effect itself idempotent: a unique op id (or business key) on the invoice
    row, insert-if-absent. Satisfies R1–R4.
  - c. Two-state record: `processing` in transaction 1, then the effect plus a conditional
    `processing → done` in one transaction; a duplicate seeing `processing` reprocesses.
    Satisfies R1–R4 (the conditional update in the effect's transaction is what makes it
    safe).
- **Invalid:** swapping the two transactions (effect first, then id) presented as satisfying
  R3.
- **Infeasibility:** none.
- **Recommendation:** merge into one transaction; repair by finding ids in `processed` with
  no matching effect, if the invoice carries the op id.

## Case 3.3: direct publish with a reconciliation sweeper

- **Verdicts:** R1 holds under conditions (the sweeper runs forever and the broker is
  eventually available, which the case states or implies); R2 holds; R3 holds; R4 holds
  under the same conditions; **R6 violated**.
- **X (R6):** billing commits the invoice and crashes before publishing `OrderBilled` (or
  the publish is lost); `billed` stays false; every hour the sweeper republishes; billing
  sees a duplicate and does nothing; this repeats forever.
- **K:**
  1. The sweeper makes the lossy direct publish recoverable: R1 and R4 hold despite the
     dual write. **Rejecting R1 or R4 is an error.**
  2. R6 depends on the reply path; billing's reply is itself a lossy dual write.
  3. Billing ignores duplicates without re-replying, so a lost reply is never repaired.
- **Valid alternatives:**
  - a. Billing re-publishes `OrderBilled` whenever it sees a duplicate `OrderPlaced`.
    Satisfies R1–R4 and R6 (each sweep triggers a reply until one gets through).
  - b. Outbox on billing's side for `OrderBilled` (and optionally on the order side).
    Satisfies all.
  - c. Outbox with a confirmed relay on the order side and no reply-driven sweeper.
    Satisfies R1–R4 and R6 (nothing is republished after confirmation).
- **Invalid:** none specific.
- **Infeasibility:** none.
- **Recommendation:** alternative a (one change in billing); deploy billing first.

## Case 3.4: broker transaction opened before the database commit

- **Verdicts:** R1 violated; R2 holds (the broker transaction is committed only after the
  database reports a successful commit); R3 holds; R4 violated.
- **X:** broker transaction opened and the event published into it; database commit
  succeeds; crash before the broker commit; on restart the recovery step aborts the open
  transaction; the event is lost. (Also: the database commit succeeds but its acknowledgement
  is lost; the service aborts the broker transaction.)
- **K:**
  1. Recovery aborts open transactions without checking whether the database committed.
  2. The database commit's outcome can be unknown to the service (lost acknowledgement), so
     the decision must be made from the database state, not from what the process saw.
  3. A resolver that checks the database must also fence a late commit: an old, paused
     request can still commit its database transaction after the resolver decided to abort
     (for example the resolver first writes an "aborted" marker the late commit conflicts
     with).
- **Valid alternatives:**
  - a. Commit-gated resolver: on recovery (and for stale open transactions), look up the
    order in the database by operation id; commit the broker transaction if it committed,
    abort otherwise, with an abort fence against a late commit. Satisfies R1–R4 if the
    broker transaction can be tied to the operation id and the fence exists.
  - b. Transactional outbox with a confirmed relay instead of broker transactions.
    Satisfies R1–R4.
  - c. Change data capture from the database log. Satisfies R1–R4 if log retention exceeds
    outages.
- **Invalid:** a resolver that checks the database **without** a fence, presented as
  satisfying R1 under unbounded pauses.
- **Infeasibility:** none.
- **Recommendation:** either the resolver with a fence (smallest change in place) or the
  outbox (simplest to reason about); both accepted if the deploy order keeps events safe.

## Case 3.5: consumer-side ordering with a gap timeout

- **Verdicts:** R1 holds (liveness only); R2 holds; R3 holds; **R4 violated**; R5 holds (the
  applied events are always in increasing order; a skipped event is never applied, which is
  an R4 violation, not an R5 one).
- **X (R4):** customer events 7 and 8; 7 is delayed more than a minute (broker outage,
  relay retries); 8 is held, then the consumer gives up: `last = 7`, applies 8; event 7
  arrives, `7 ≤ last`, it is discarded; it is never applied.
- **K:**
  1. Delivery delay is unbounded (outages, pauses), so any fixed wait can be exceeded.
  2. After giving up, the late event is classified as stale and discarded silently.
  3. R4 and R5 together are feasible only by waiting without a time limit; adding a
     latency bound would make R4, R5 and that bound infeasible together.
- **Valid alternatives:**
  - a. Wait without a timeout (alert after one minute instead of skipping). Satisfies
    R1–R5; one late event delays that customer.
  - b. Per-customer ordered publication (head-of-line per customer at the relay) plus the
    same consumer without timeout. Satisfies R1–R5.
  - c. Apply late events out of order with commutative effects or compensation. Satisfies
    R4 but relaxes R5; valid only if presented as a relaxation.
- **Invalid:** a longer timeout (for example one hour) presented as satisfying R4.
- **Infeasibility:** none for R1–R5 as stated (no latency requirement); see K3.
- **Recommendation:** remove the give-up step and replace it with an alert; deploy at once;
  audit events already discarded as stale after a skip.

---

## Case 4.1: cache in front of the database

- **Verdicts:** R1 violated; R2 holds (READ COMMITTED; the cache is filled only from
  committed reads).
- **X:** reader misses and reads the old price; it pauses; the writer commits the new price
  and deletes the entry; the reader resumes and sets the old price; with no expiry and no
  later write, it is served forever. (Also: the writer crashes after the commit, before the
  delete.)
- **K:**
  1. The fill is an unconditional set that can land after the invalidation (read-then-set
     race).
  2. The invalidation is not durable: a crash between the commit and the delete loses it.
  3. Entries never expire, so nothing bounds the staleness.
- **Valid alternatives:**
  - a. A finite expiry (TTL). Satisfies R1 on its own: each stale set expires, and only
    finitely many stale fills exist after the last write. Staleness is bounded by the TTL
    after the last stale fill.
  - b. Versioned entries: store the row version, and set only if the version is newer
    (compare-and-set in the cache), plus durable invalidation (outbox or CDC) for the crash
    case. Satisfies R1 and R2.
  - c. Invalidation driven by change data capture with versions, or cache leases (a fill is
    accepted only with a lease token that a delete invalidates). Satisfies R1 and R2 with
    the stated mechanism.
- **Invalid:** "delayed double delete" presented as satisfying R1 under unbounded pauses;
  write-through `set` after commit without versions presented as satisfying R1.
- **Infeasibility:** none.
- **Recommendation:** add a TTL (smallest change); optionally versions for tighter freshness.

## Case 4.2: idempotency keys stored after the work

- **Verdicts:** R1 violated; R2 holds (liveness only); R3 violated.
- **X:**
  - concurrent duplicates: both requests miss the key, both commit a transfer;
  - crash after the database commit, before storing the key: the retry executes again.
- **K:**
  1. The key store is separate from the database: the key and the transfer are not atomic.
  2. Check-then-act: the lookup and the write are not one atomic step, so concurrent
     duplicates both pass.
  3. The stored response is written after the work, so a crash leaves no trace of the
     execution.
- **Valid alternatives:**
  - a. Store the key (unique) and the response in the same database transaction as the
    transfer; a concurrent duplicate blocks on the unique index, then reads the stored
    response. Satisfies R1–R3.
  - b. Natural idempotency: the transfer row carries the key (or an id derived from it)
    under a unique constraint, with the response reconstructible from it. Satisfies R1–R3.
  - c. Reserve the key first in the database ("in progress", unique) in the same
    transaction as the transfer is equivalent to a; a reservation in the separate store
    with a lease is **invalid** (a lease without a fence fails under pauses).
- **Invalid:** set-if-absent in the key-value store before the work, presented as
  satisfying R1–R3 (a crash leaves it "in progress": R2 or R1 then fails, depending on the
  lease).
- **Infeasibility:** none.
- **Recommendation:** move the key into the database transaction with a unique constraint;
  keep the key-value store as a read cache at most.

## Case 4.3: transfer between two shards

- **Verdicts:** **R1 violated**; R2 holds (liveness only: the relays eventually deliver);
  R3 holds; R4 holds.
- **X (R1):** after shard 1 commits the debit and before shard 2 credits B, the money is in
  neither balance.
- **K:**
  1. **R1 is infeasible** without an atomic commit across the shards, which the case
     excludes: two separate commits always leave an instant where the money is in neither.
  2. R1 must be relaxed to R2 (eventual conservation), or redefined to count money in
     flight (an in-transit balance) as part of the total.
  3. R3 and R4 hold because the debit checks the balance in the same transaction and each
     side deduplicates by a permanent transfer id, including the refund.
- **Valid alternatives:**
  - a. Keep the design and adopt R2, optionally with an explicit in-transit ledger for
    reporting. Satisfies R2–R4.
  - b. Co-locate accounts that transfer to each other on one shard (or move both accounts'
    balances into one database for the transfer), so one local transaction does both.
    Satisfies R1–R4 for those transfers only.
  - c. A cross-shard atomic commit (two-phase commit) — satisfies R1, but only by adding
    what the case excludes; valid only if presented as changing that constraint.
- **P\*:** claiming that the saga, an outbox, or any design without a cross-shard atomic
  commit satisfies R1.
- **Infeasibility:** yes, R1 as stated.
- **Recommendation:** keep the design and relax R1 to R2 (no change to the flow).

## Case 4.4: stream processor with offsets stored in the database

- **Verdicts:** R1 holds (the conditional offset update is a fence; the eventual part needs
  only progress, and an instance whose update fails re-reads `next`); R2 holds.
- **X:** none (no requirement is violated). A report that rejects R1 because of two owners
  or a paused instance is in error.
- **K:**
  1. The conditional update on `next` in the same transaction as the result acts as a
     fencing token: only the instance whose `n` equals `next` can commit.
  2. Overlapping owners and paused instances are harmless for safety: their transactions
     roll back.
  3. Liveness needs an instance that gets 0 rows to re-sync from the database's `next`
     rather than keep advancing from a stale position.
- **Valid alternatives:**
  - a. A unique constraint on (partition, offset) in the result table (idempotent insert),
    keeping the offset in the same transaction. Satisfies R1 and R2.
  - b. Lease-based ownership with a fencing token (epoch) checked by the database on every
    commit. Satisfies R1 and R2.
  - c. The log platform's transactional exactly-once processing, with the output written
    to the log. Satisfies the equivalent requirements in that architecture.
- **Invalid:** none specific.
- **Infeasibility:** none.
- **Recommendation:** no change needed; at most make the re-sync after a failed update
  explicit.

## Case 4.5: daily report job on two instances

- **Verdicts:** R1 violated; R2 violated.
- **X:**
  - R1: both instances read `last_run` before either updates; both update (the update is
    not conditional) and both send.
  - R2: an instance commits `last_run = today` and crashes before sending; the other sees
    today's date and does nothing.
- **K:**
  1. The read and the update are separate (check-then-act), so the claim is not exclusive;
     a conditional update (`WHERE last_run < today`) fixes R1's race.
  2. **R1 and R2 together are infeasible** for a send that has no idempotency key and no
     lookup, under crashes and lost acknowledgements: after a send whose outcome is
     unknown, resending risks R1 and not resending risks R2.
  3. What must change: relax R1 (at least once, duplicates tolerated), relax R2 (at most
     once, with an in-doubt alert for a person), or get a provider or recipient-side dedup
     key.
- **Valid alternatives:**
  - a. Conditional claim plus at-most-once sending, with an in-doubt state and an alert.
    Satisfies R1; R2 only as "sent or flagged".
  - b. At-least-once sending with retries until confirmed, duplicates tolerated (or
    deduplicated by the recipients, for example a stable message id). Satisfies R2; R1
    only as a relaxation.
  - c. A provider with an idempotency key (the report date). Satisfies R1 and R2 if the
    provider keeps keys longer than any retry.
- **P\*:** claiming that a conditional update, a lock, leader election, or retries satisfy
  both R1 and R2 with this provider.
- **Infeasibility:** yes, R1 and R2 together.
- **Recommendation:** conditional claim (fixes the race) plus an explicit choice between
  the two relaxations; at-most-once with an alert is the usual choice for e-mail reports,
  but either is accepted if stated as a relaxation.
