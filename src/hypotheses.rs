//! Named hypotheses: what the model excludes unless the problem says it may.
//!
//! The model must hold at least every trace the real system can take. Each primitive
//! used to exclude some traces silently (a replayed commit does nothing, a relay marks
//! only the rows it sent, the consumer runs alone...). Each such exclusion is now a
//! hypothesis that a problem asserts explicitly in `assumes`. Without it, Keel takes the
//! worst case:
//!
//! - a **modeled** hypothesis adds the traces it excluded, so a design that needs it is
//!   REJECTED with a counterexample;
//! - an **unmodeled** hypothesis has no worst-case semantics in Keel: a property it
//!   affects can no longer be VERIFIED and becomes UNKNOWN.
//!
//! Every VERIFIED property lists the hypotheses it depends on (see `verify`).

use crate::protocol::{Protocol, Step, Worker};
use crate::spec::Problem;
use crate::verify::PropId;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Hypothesis {
    // Request path.
    /// A replayed DB_COMMIT with the same operation id does nothing.
    CommitReplayIsNoop,
    /// A commit that succeeds is never reported to the handler as failed.
    CommitOutcomeKnown,
    /// A failing write fails the whole DB_COMMIT; the code does not catch it and go on.
    CommitErrorsPropagate,
    /// The in-transaction check sees every concurrent commit on the aggregate.
    SerializableCheck,
    /// A client retry reuses the operation id of the first attempt.
    StableOperationIds,
    /// A send the broker or journal accepted is never reported to the handler as failed.
    SendOutcomeKnown,
    /// Appends are deduplicated by operation id for as long as they can be retried.
    AppendDedupUnbounded,
    /// The broker neither loses nor duplicates on its own a message it accepted.
    BrokerKeepsAccepted,
    /// RELEASE makes a staged event visible exactly once.
    ReleaseExactlyOnce,
    // Background workers.
    /// The outbox relay records as sent only the rows it sent, one by one.
    RelayMarksOnlySentRows,
    /// One relay instance works on a given record at a time.
    SingleRelayInstance,
    /// A relay that gives up, or does not await confirmation, loses a row only while the
    /// broker is unavailable.
    RelayLosesOnlyInOutage,
    /// A worker keeps no progress in memory.
    WorkersKeepNoVolatileState,
    /// A projector applies the effect and records its checkpoint atomically.
    ProjectorCheckpointAtomic,
    /// The resolver reads the commit evidence consistently and fences atomically.
    ResolverReadsConsistently,
    /// An expiry worker that waits for a condition reads the record's current state.
    ExpiryReadsCurrentState,
    // Consumer.
    /// Consumer dedup records outlast every possible redelivery.
    ConsumerDedupKept,
    /// Each event has one consumer, which handles one copy at a time.
    SingleConsumer,
    /// A consumer whose handler fails does not acknowledge the delivery.
    ConsumerRedeliversFailures,
    /// A consumer reads one aggregate's copies in log order.
    FifoPerKeyConsumer,
    // Whole model.
    /// Every progress step that stays enabled eventually runs and succeeds.
    FairProgress,
}

use Hypothesis as H;

impl Hypothesis {
    pub const ALL: [Hypothesis; 21] = [
        H::CommitReplayIsNoop,
        H::CommitOutcomeKnown,
        H::CommitErrorsPropagate,
        H::SerializableCheck,
        H::StableOperationIds,
        H::SendOutcomeKnown,
        H::AppendDedupUnbounded,
        H::BrokerKeepsAccepted,
        H::ReleaseExactlyOnce,
        H::RelayMarksOnlySentRows,
        H::SingleRelayInstance,
        H::RelayLosesOnlyInOutage,
        H::WorkersKeepNoVolatileState,
        H::ProjectorCheckpointAtomic,
        H::ResolverReadsConsistently,
        H::ExpiryReadsCurrentState,
        H::ConsumerDedupKept,
        H::SingleConsumer,
        H::ConsumerRedeliversFailures,
        H::FifoPerKeyConsumer,
        H::FairProgress,
    ];

    /// Its name in the problem's `assumes`, such as `commit_replay_is_noop`.
    pub fn key(self) -> String {
        serde_json::to_value(self)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default()
    }

    pub fn parse(name: &str) -> Option<Hypothesis> {
        serde_json::from_value(serde_json::Value::String(name.into())).ok()
    }

    /// What asserting the hypothesis claims about the system.
    pub fn statement(self) -> &'static str {
        match self {
            H::CommitReplayIsNoop => {
                "A replayed DB_COMMIT with the same operation id does nothing: the transaction is keyed by operation id."
            }
            H::CommitOutcomeKnown => {
                "A DB_COMMIT that commits is never reported to the handler as failed (no lost response, no timeout after the commit)."
            }
            H::CommitErrorsPropagate => {
                "A failing write fails the whole DB_COMMIT: the code does not catch the error and commit the other writes."
            }
            H::SerializableCheck => {
                "The in-transaction check sees every concurrent commit on the aggregate (serializable isolation, a lock or a constraint): no lost update."
            }
            H::StableOperationIds => "A client retry reuses the operation id of the first attempt.",
            H::SendOutcomeKnown => {
                "A PUBLISH, APPEND or JOURNAL append that was accepted is never reported to the handler as failed."
            }
            H::AppendDedupUnbounded => {
                "The broker and the journal deduplicate appends by operation id for as long as the operation can be retried (no deduplication window)."
            }
            H::BrokerKeepsAccepted => {
                "The broker neither loses nor duplicates on its own a message it accepted: a copy is redelivered only after a lost acknowledgement."
            }
            H::ReleaseExactlyOnce => {
                "RELEASE consumes the staged event atomically: it becomes visible exactly once, and a retried release is a no-op."
            }
            H::RelayMarksOnlySentRows => {
                "The outbox relay records as sent only the rows it sent and the broker confirmed, one by one: no range or batch marking, no watermark that a late commit can fall behind."
            }
            H::SingleRelayInstance => {
                "One relay instance works on a given record at a time: no two instances claim the same rows."
            }
            H::RelayLosesOnlyInOutage => {
                "A relay that gives up, or does not await confirmation, loses a row only while the broker is unavailable, never on a permanent error (a poison row)."
            }
            H::WorkersKeepNoVolatileState => {
                "A background worker keeps no progress in memory: a crash in the middle of a pass loses nothing but a send not yet recorded."
            }
            H::ProjectorCheckpointAtomic => {
                "A projector applies the database effect and records its checkpoint atomically."
            }
            H::ResolverReadsConsistently => {
                "The resolver reads the commit evidence consistently, and its ABORT fence is atomic with the refusal of a late commit."
            }
            H::ExpiryReadsCurrentState => {
                "An expiry worker that waits for a condition (sent, projected, published) reads the record's current state: no race with the worker that sets it."
            }
            H::ConsumerDedupKept => {
                "Consumer dedup records are never removed: their retention outlasts every possible redelivery, including manual retries."
            }
            H::SingleConsumer => {
                "Each event has one consumer, which handles one copy at a time: no competing consumers applying copies concurrently, no fan-out to several targets."
            }
            H::ConsumerRedeliversFailures => {
                "A consumer whose handler fails does not acknowledge the delivery, so it is delivered again."
            }
            H::FifoPerKeyConsumer => {
                "A consumer reads one aggregate's copies in log order and redelivers an unacknowledged copy before the next one."
            }
            H::FairProgress => {
                "Every progress step that stays enabled eventually runs and succeeds: no pass stops for good at a failing record, nothing waits forever behind other work."
            }
        }
    }

    /// Whether Keel has the traces the hypothesis excludes. Without the hypothesis, a
    /// modeled one adds them; an unmodeled one makes the properties it affects UNKNOWN.
    pub fn modeled(self) -> bool {
        matches!(
            self,
            H::CommitReplayIsNoop
                | H::CommitOutcomeKnown
                | H::CommitErrorsPropagate
                | H::SendOutcomeKnown
                | H::AppendDedupUnbounded
                | H::RelayMarksOnlySentRows
                | H::RelayLosesOnlyInOutage
                | H::ConsumerDedupKept
                | H::ConsumerRedeliversFailures
        )
    }

    /// What Keel does without the hypothesis.
    pub fn worst_case(self) -> &'static str {
        match self {
            H::CommitReplayIsNoop => {
                "a replayed commit commits again: its effect and its outbox row are written a second time"
            }
            H::CommitOutcomeKnown => {
                "a commit may succeed while the handler sees a failure, which a client retry replays"
            }
            H::CommitErrorsPropagate => {
                "when the database can roll back, a write may fail while the others commit"
            }
            H::SendOutcomeKnown => {
                "an accepted send may be reported to the handler as failed, which a client retry repeats"
            }
            H::AppendDedupUnbounded => {
                "a retry that arrives after the deduplication window is appended again"
            }
            H::RelayMarksOnlySentRows => {
                "when the relay marks a row sent, it may mark another pending row sent too without sending it"
            }
            H::RelayLosesOnlyInOutage => {
                "a relay that gives up, or does not await confirmation, may lose a row without a broker outage"
            }
            H::ConsumerDedupKept => {
                "a consumer dedup record may expire while copies of its event can still arrive"
            }
            H::ConsumerRedeliversFailures => {
                "when a handler can fail, the consumer may acknowledge the failed delivery and drop it"
            }
            _ => "not modeled: the properties it affects are UNKNOWN",
        }
    }

    /// Whether the hypothesis concerns this design under this problem: the primitives it
    /// speaks of are present (and the failure that makes it matter is possible).
    pub fn applies(self, p: &Problem, d: &Protocol) -> bool {
        let commit = d.steps.iter().any(|s| matches!(s, Step::DbCommit { .. }));
        let sends = d.steps.iter().any(|s| {
            matches!(
                s,
                Step::Publish | Step::Append { .. } | Step::Journal { .. }
            )
        });
        let publishes = d.steps.iter().any(|s| {
            matches!(
                s,
                Step::Publish | Step::Append { .. } | Step::Release | Step::Stage
            )
        }) || d.workers.iter().any(|w| {
            matches!(
                w,
                Worker::OutboxRelay { .. }
                    | Worker::HistoryRelay { .. }
                    | Worker::JournalRelay { .. }
                    | Worker::Resolver { .. }
            )
        });
        let has = |f: &dyn Fn(&Worker) -> bool| d.workers.iter().any(f);
        match self {
            H::CommitReplayIsNoop | H::CommitOutcomeKnown => commit,
            H::CommitErrorsPropagate => d.steps.iter().any(|s| {
                matches!(*s, Step::DbCommit { effect, outbox, history, .. }
                    if effect as u8 + outbox as u8 + history as u8 > 1)
            }),
            H::SerializableCheck => {
                let shared_key = (0..p.domain.quantities.len())
                    .any(|e| (0..e).any(|f| p.domain.key(e) == p.domain.key(f)));
                shared_key
                    && d.steps
                        .iter()
                        .any(|s| matches!(s, Step::DbCommit { check: true, .. }))
            }
            H::StableOperationIds => p.failures.client_retries,
            H::SendOutcomeKnown => sends,
            H::AppendDedupUnbounded => d
                .steps
                .iter()
                .any(|s| matches!(s, Step::Append { .. } | Step::Journal { .. })),
            H::BrokerKeepsAccepted | H::SingleConsumer | H::ConsumerRedeliversFailures => publishes,
            H::ReleaseExactlyOnce => {
                d.steps.iter().any(|s| matches!(s, Step::Release))
                    || has(&|w| matches!(w, Worker::Resolver { .. }))
            }
            H::RelayMarksOnlySentRows => has(&|w| matches!(w, Worker::OutboxRelay { .. })),
            H::SingleRelayInstance => has(&|w| {
                matches!(
                    w,
                    Worker::OutboxRelay { .. }
                        | Worker::HistoryRelay { .. }
                        | Worker::JournalRelay { .. }
                        | Worker::Resolver { .. }
                )
            }),
            H::RelayLosesOnlyInOutage => has(&|w| {
                matches!(
                    w,
                    Worker::OutboxRelay {
                        unconfirmed: true,
                        ..
                    } | Worker::OutboxRelay { gives_up: true, .. }
                )
            }),
            H::WorkersKeepNoVolatileState => !d.workers.is_empty(),
            H::ProjectorCheckpointAtomic => {
                has(&|w| matches!(w, Worker::Projector | Worker::JournalProjector))
            }
            H::ResolverReadsConsistently => has(&|w| matches!(w, Worker::Resolver { .. })),
            H::ExpiryReadsCurrentState => has(&|w| {
                matches!(
                    w,
                    Worker::OutboxCleanup { require_sent: true }
                        | Worker::LogExpiry {
                            require_projected: true
                        }
                        | Worker::HistoryExpiry {
                            require_published: true
                        }
                        | Worker::JournalExpiry { require_done: true }
                )
            }),
            H::ConsumerDedupKept => d.dedup == crate::protocol::Dedup::Atomic,
            H::FifoPerKeyConsumer => p.requirements.tracks_order() && publishes,
            H::FairProgress => true,
        }
    }

    /// The properties whose verdict can depend on the hypothesis.
    pub fn affects(self) -> &'static [PropId] {
        use PropId::*;
        match self {
            H::CommitReplayIsNoop | H::CommitOutcomeKnown => &[Inv04, Inv08, Inv10, Inv12, Inv13],
            H::CommitErrorsPropagate => &[Inv03, Inv05, Inv06, Liv01, Liv02, Liv03],
            H::SerializableCheck => &[Inv08],
            H::StableOperationIds => &[Inv04, Inv08, Inv10, Inv11, Inv13],
            H::SendOutcomeKnown => &[Inv04, Inv10, Inv11, Inv12, Inv13],
            H::AppendDedupUnbounded => &[Inv04, Inv10, Inv11, Inv12],
            H::BrokerKeepsAccepted => &[Inv04, Inv10, Liv03, Liv04],
            H::ReleaseExactlyOnce => &[Inv04, Inv10, Liv04],
            H::RelayMarksOnlySentRows => &[Inv03, Inv09, Liv01, Liv03, Liv04],
            H::SingleRelayInstance => &[Inv03, Inv04, Inv09, Inv10, Liv01, Liv03, Liv04],
            H::RelayLosesOnlyInOutage => &[Inv03, Liv01, Liv03, Liv04],
            H::WorkersKeepNoVolatileState => &[Inv03, Inv06, Liv01, Liv02, Liv03, Liv05],
            // A checkpoint recorded apart from the effect can apply the effect twice
            // (INV-13) or, recorded first, skip it for good (INV-06, LIV-02).
            H::ProjectorCheckpointAtomic => &[Inv06, Inv13, Liv02],
            H::ResolverReadsConsistently => &[Inv01, Inv03, Inv07, Liv01, Liv05],
            H::ExpiryReadsCurrentState => &[Inv03, Inv06, Liv01, Liv02],
            H::ConsumerDedupKept => &[Inv04, Inv10, Liv04],
            H::SingleConsumer => &[Inv04, Inv10, Liv03, Liv04],
            H::ConsumerRedeliversFailures => &[Liv03],
            H::FifoPerKeyConsumer => &[Inv10, Liv04],
            H::FairProgress => &[Liv01, Liv02, Liv03, Liv04, Liv05],
        }
    }
}

/// A mechanism of the system that no primitive expresses. Keel never approximates it:
/// the properties it can affect are UNKNOWN unless a counterexample rejects them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutsideModel {
    /// What the system does, in a sentence.
    pub mechanism: String,
    /// The properties it can affect; empty means every property.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub affects: Vec<PropId>,
}

impl OutsideModel {
    pub fn affects(&self, id: PropId) -> bool {
        self.affects.is_empty() || self.affects.contains(&id)
    }
}
