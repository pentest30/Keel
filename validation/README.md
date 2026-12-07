# Validation against real implementations

Keel's verdicts are checked against behaviour that the vendors of real messaging and
event-sourcing systems document themselves. `cases.json` holds each case:

- the documentation passage or source-code comment, quoted verbatim, with its URL and
  section (retrieved 2026-12-06 and 2026-12-07; source pinned to a commit)
- an encoding of the steps the vendor describes, as a Keel protocol
- the verdict the vendor's text implies, and the verdict Keel reaches

`tests/validation.rs` re-verifies every case. It also checks that each agreement label
follows from the two verdicts, and that every disagreement is explained.

## Results

| Case | System | Documented behaviour | Keel | Agreement |
|---|---|---|---|---|
| nsb-zombie-record | NServiceBus | commit, then publish: the event is lost on failure | REJECTED, INV-03 | agrees |
| nsb-ghost-message | NServiceBus | publish, then commit: event for a change that never happened | REJECTED, INV-01 | agrees |
| nsb-outbox | NServiceBus | outbox + receiver dedup by MessageId is consistent | VERIFIED | agrees |
| nsb-receiver-without-dedup | NServiceBus | duplicates are processed more than once without dedup | REJECTED, INV-04 | agrees |
| nsb-dedup-retention | NServiceBus | after dedup retention lapses, a retry is reprocessed | REJECTED, INV-04 | agrees after a model extension |
| spring-kafka-db-first-sync | Spring for Apache Kafka | DB commits, then Kafka; a failed Kafka commit needs compensation | REJECTED, LIV-01 | agrees |
| debezium-duplicates | Debezium | after a connector crash, duplicates reach consumers | REJECTED, INV-04 | agrees |
| debezium-order-after-replay | Debezium | per-topic order kept; the end result is the same despite duplicates | REJECTED, INV-10 | differs (different property) |
| debezium-convergence-after-replay | Debezium | the same claim, checked as convergence (LIV-04) | VERIFIED | agrees after a model extension |
| kurrent-optimistic-concurrency | KurrentDB | the expected revision detects concurrent modification | REJECTED, INV-08 (without it) | agrees |
| kurrent-weak-idempotency | KurrentDB | without an expected revision, only recently written events are checked | REJECTED, INV-11 | agrees after a model extension |
| kurrent-strong-idempotency | KurrentDB | with an expected revision, a retry is recognized at its position | VERIFIED | agrees after a model extension |

Seven cases agree as Keel stood. Four agree after model extensions made for them. One
still differs, because the vendor and Keel state different properties of the same
behaviour.

## What validation changed

- **Dedup retention.** NServiceBus deletes dedup records after a retention period, and a
  retry that arrives later is reprocessed. Keel had kept dedup records forever, so it
  could not express this. The new failure `failures.dedup_expiry` lets a dedup record
  expire while redeliveries are possible. Keel's counterexample is the vendor's
  scenario: lost ACK, record expires, redelivery applies the effect again. Keel has no
  clock, so it cannot express the vendor's mitigation (retention longer than the
  longest retry). The flag is off by default.
- **Assumptions made explicit.** Every report for a design with atomic dedup now says
  "Consumer dedup records are never removed". Every report with a broker or journal
  append now says deduplication by operation id has "no deduplication window". Both
  were silent before.
- **Replay from a recorded position.** Debezium replays everything after its last
  recorded position. Keel's relays re-sent only the unacknowledged record. Relays now
  have a `positional` variant, and the new property LIV-04 asks that the newest event of
  each aggregate is applied last. Keel confirms Debezium's convergence claim. It also
  shows a single-record re-send does not converge without dedup.
- **Append deduplication window.** KurrentDB's client docs say a duplicate event id is
  dropped when appended "in quick succession". The new failure
  `failures.append_dedup_window` lets an append's response be lost and the client retry
  after the window. INV-11 asks for at most one authoritative record per decision, and
  INV-12 that no client is told "rejected" for a recorded decision.

## The disagreement

**Debezium order after replay (differs).** Debezium says the *end result* is the same
after duplicates. INV-10 forbids applying an older event after a newer one *at any
time*, which a consumer with side effects, or one read concurrently, would observe.
Both statements hold: Keel confirms the first as LIV-04 and rejects the design under
the second. The case stays labelled "differs" because the two documents state different
properties of the same behaviour.

## A wrong encoding caught by reading the source

The first version of the dedup-window model treated a late retry *with* an expected
version as rejected, since the stream had moved past that version. That would have
predicted a client told "rejected" for a recorded decision. Reading KurrentDB's commit
check (`IndexWriter.CheckCommit`, pinned commit) showed two modes:

- "weak idempotency checks" for appends without an expected version, which "check
  recently written events only"
- "strong idempotency checks" when "the request specifies specific event numbers"; the
  server finds the same event id at that position and reports the retry as idempotent

The model was corrected before the cases were recorded. The documentation alone would
not have caught this; the source did.

## Limits of this validation

- **Partly circular.** Keel's catalog of negative controls was written with these
  well-known failures in mind. The agreements show that encodings of the vendors'
  *described steps* reproduce the vendors' *described failures*, with matching
  counterexamples. They do not show that Keel finds failures no one has written down.
  The disagreement and the gap are the more informative results.
- **Mostly documentation, not code.** Most cases encode what the documentation says
  the system does. Only the KurrentDB idempotency cases were checked against source
  code, and that check changed the model.
- **Encodings are judgement calls.** For example, Spring's open Kafka transaction is
  encoded as STAGE and its commit as RELEASE. Each case states its encoding so it can
  be disputed.
