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
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A component of the model that can run as several instances: the request handler,
/// each kind of background worker, and the consumer. The model identifies a component by
/// its kind: a design has one of each, and Keel runs it as a single instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Component {
    /// The request-path handler of one operation.
    Handler,
    OutboxRelay,
    OutboxCleanup,
    Projector,
    LogExpiry,
    HistoryRelay,
    HistoryExpiry,
    Resolver,
    JournalProjector,
    JournalRelay,
    JournalExpiry,
    Consumer,
}

impl Component {
    pub const ALL: [Component; 12] = [
        Component::Handler,
        Component::OutboxRelay,
        Component::OutboxCleanup,
        Component::Projector,
        Component::LogExpiry,
        Component::HistoryRelay,
        Component::HistoryExpiry,
        Component::Resolver,
        Component::JournalProjector,
        Component::JournalRelay,
        Component::JournalExpiry,
        Component::Consumer,
    ];

    pub fn of(w: &Worker) -> Component {
        match w {
            Worker::OutboxRelay { .. } => Component::OutboxRelay,
            Worker::OutboxCleanup { .. } => Component::OutboxCleanup,
            Worker::Projector => Component::Projector,
            Worker::LogExpiry { .. } => Component::LogExpiry,
            Worker::HistoryRelay { .. } => Component::HistoryRelay,
            Worker::HistoryExpiry { .. } => Component::HistoryExpiry,
            Worker::Resolver { .. } => Component::Resolver,
            Worker::JournalProjector => Component::JournalProjector,
            Worker::JournalRelay { .. } => Component::JournalRelay,
            Worker::JournalExpiry { .. } => Component::JournalExpiry,
        }
    }

    /// Its name in `single_instance(<name>)`, such as `outbox_relay`.
    pub fn key(self) -> &'static str {
        match self {
            Component::Handler => "handler",
            Component::OutboxRelay => "outbox_relay",
            Component::OutboxCleanup => "outbox_cleanup",
            Component::Projector => "projector",
            Component::LogExpiry => "log_expiry",
            Component::HistoryRelay => "history_relay",
            Component::HistoryExpiry => "history_expiry",
            Component::Resolver => "resolver",
            Component::JournalProjector => "journal_projector",
            Component::JournalRelay => "journal_relay",
            Component::JournalExpiry => "journal_expiry",
            Component::Consumer => "consumer",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Component::Handler => "request handler",
            Component::OutboxRelay => "outbox relay",
            Component::OutboxCleanup => "outbox cleanup",
            Component::Projector => "projector",
            Component::LogExpiry => "log expiry",
            Component::HistoryRelay => "history relay",
            Component::HistoryExpiry => "history expiry",
            Component::Resolver => "resolver",
            Component::JournalProjector => "journal projector",
            Component::JournalRelay => "journal relay",
            Component::JournalExpiry => "journal expiry",
            Component::Consumer => "consumer",
        }
    }

    /// Whether the design has this component.
    pub fn in_design(self, d: &Protocol) -> bool {
        match self {
            Component::Handler => true,
            Component::Consumer => publishes(d),
            c => d.workers.iter().any(|w| Component::of(w) == c),
        }
    }
}

/// Whether events reach the consumer in this design.
fn publishes(d: &Protocol) -> bool {
    d.steps.iter().any(|s| {
        matches!(
            s,
            Step::Publish | Step::Append { .. } | Step::Release | Step::Stage | Step::Dispatch
        )
    }) || d.workers.iter().any(|w| {
        matches!(
            w,
            Worker::OutboxRelay { .. }
                | Worker::HistoryRelay { .. }
                | Worker::JournalRelay { .. }
                | Worker::Resolver { .. }
        )
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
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
    /// Two distinct messages never share an id, or a write whose id is already there fails
    /// its transaction.
    MessageIdsUnique,
    /// The broker neither loses nor duplicates on its own a message it accepted.
    BrokerKeepsAccepted,
    /// RELEASE makes a staged event visible exactly once.
    ReleaseExactlyOnce,
    // Background workers.
    /// The outbox relay records as sent only the rows it sent, one by one.
    RelayMarksOnlySentRows,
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
    /// In a pass that reads a batch of records, a record that cannot be read does not fail
    /// the read of its batch.
    BatchReadIsolated,
    /// In a pass that processes a batch of records, an item whose processing fails does
    /// not stop the processing of the items after it.
    BatchProcessIsolated,
    // Consumer.
    /// Consumer dedup records outlast every possible redelivery.
    ConsumerDedupKept,
    /// A consumer whose handler fails does not acknowledge the delivery.
    ConsumerRedeliversFailures,
    /// A consumer reads one aggregate's copies in log order.
    FifoPerKeyConsumer,
    // Whole model.
    /// Every progress step that stays enabled eventually runs and succeeds.
    FairProgress,
    // Any component.
    /// The component runs as one instance at a time on a given record (`single_instance(
    /// <component>)`). Keel runs each component as one instance; without the hypothesis,
    /// what several instances could break is UNKNOWN.
    SingleInstance(Component),
}

impl Serialize for Hypothesis {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.key())
    }
}

impl<'de> Deserialize<'de> for Hypothesis {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let name = String::deserialize(d)?;
        if let Some(why) = retired(&name) {
            return Err(serde::de::Error::custom(why));
        }
        Hypothesis::parse(&name).ok_or_else(|| {
            serde::de::Error::custom(format!(
                "unknown hypothesis '{name}'; expected one of {}",
                Hypothesis::ALL
                    .iter()
                    .filter(|h| !matches!(h, H::SingleInstance(_)))
                    .map(|h| h.key())
                    .chain(["single_instance(<component>)".to_string()])
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        })
    }
}

use Hypothesis as H;

/// Why a hypothesis name that Keel no longer knows was retired, and what replaces it.
pub fn retired(name: &str) -> Option<&'static str> {
    (name.trim() == "batch_items_isolated").then_some(
        "'batch_items_isolated' was split: batch_read_isolated (a record that cannot be read does not fail the read of its batch) and batch_process_isolated (an item whose processing fails does not stop the items after it)",
    )
}

impl Hypothesis {
    pub const ALL: [Hypothesis; 34] = [
        H::CommitReplayIsNoop,
        H::CommitOutcomeKnown,
        H::CommitErrorsPropagate,
        H::SerializableCheck,
        H::StableOperationIds,
        H::SendOutcomeKnown,
        H::AppendDedupUnbounded,
        H::MessageIdsUnique,
        H::BrokerKeepsAccepted,
        H::ReleaseExactlyOnce,
        H::RelayMarksOnlySentRows,
        H::RelayLosesOnlyInOutage,
        H::WorkersKeepNoVolatileState,
        H::ProjectorCheckpointAtomic,
        H::ResolverReadsConsistently,
        H::ExpiryReadsCurrentState,
        H::BatchReadIsolated,
        H::BatchProcessIsolated,
        H::ConsumerDedupKept,
        H::ConsumerRedeliversFailures,
        H::FifoPerKeyConsumer,
        H::FairProgress,
        H::SingleInstance(Component::Handler),
        H::SingleInstance(Component::OutboxRelay),
        H::SingleInstance(Component::OutboxCleanup),
        H::SingleInstance(Component::Projector),
        H::SingleInstance(Component::LogExpiry),
        H::SingleInstance(Component::HistoryRelay),
        H::SingleInstance(Component::HistoryExpiry),
        H::SingleInstance(Component::Resolver),
        H::SingleInstance(Component::JournalProjector),
        H::SingleInstance(Component::JournalRelay),
        H::SingleInstance(Component::JournalExpiry),
        H::SingleInstance(Component::Consumer),
    ];

    /// Its name in the problem's `assumes`, such as `commit_replay_is_noop` or
    /// `single_instance(outbox_relay)`.
    pub fn key(self) -> String {
        let name = match self {
            H::CommitReplayIsNoop => "commit_replay_is_noop",
            H::CommitOutcomeKnown => "commit_outcome_known",
            H::CommitErrorsPropagate => "commit_errors_propagate",
            H::SerializableCheck => "serializable_check",
            H::StableOperationIds => "stable_operation_ids",
            H::SendOutcomeKnown => "send_outcome_known",
            H::AppendDedupUnbounded => "append_dedup_unbounded",
            H::MessageIdsUnique => "message_ids_unique",
            H::BrokerKeepsAccepted => "broker_keeps_accepted",
            H::ReleaseExactlyOnce => "release_exactly_once",
            H::RelayMarksOnlySentRows => "relay_marks_only_sent_rows",
            H::RelayLosesOnlyInOutage => "relay_loses_only_in_outage",
            H::WorkersKeepNoVolatileState => "workers_keep_no_volatile_state",
            H::ProjectorCheckpointAtomic => "projector_checkpoint_atomic",
            H::ResolverReadsConsistently => "resolver_reads_consistently",
            H::ExpiryReadsCurrentState => "expiry_reads_current_state",
            H::BatchReadIsolated => "batch_read_isolated",
            H::BatchProcessIsolated => "batch_process_isolated",
            H::ConsumerDedupKept => "consumer_dedup_kept",
            H::ConsumerRedeliversFailures => "consumer_redelivers_failures",
            H::FifoPerKeyConsumer => "fifo_per_key_consumer",
            H::FairProgress => "fair_progress",
            H::SingleInstance(c) => return format!("single_instance({})", c.key()),
        };
        name.to_string()
    }

    pub fn parse(name: &str) -> Option<Hypothesis> {
        let name = name.trim();
        if let Some(inner) = name
            .strip_prefix("single_instance(")
            .and_then(|r| r.strip_suffix(')'))
        {
            let inner = inner.trim();
            return Component::ALL
                .into_iter()
                .find(|c| c.key() == inner)
                .map(H::SingleInstance);
        }
        Hypothesis::ALL.into_iter().find(|h| h.key() == name)
    }

    /// What asserting the hypothesis claims about the system.
    pub fn statement(self) -> String {
        let text = match self {
            H::SingleInstance(c) => {
                return match c {
                    Component::Handler => "One handler runs a given operation at a time: a retry never starts while the first attempt still runs (a timeout that fires before the commit, a request sent twice).".into(),
                    Component::Consumer => "One consumer instance handles a given event's copies, one at a time: no competing consumers applying copies of the same event concurrently.".into(),
                    Component::Projector | Component::JournalProjector => format!(
                        "One {} instance applies a given record at a time: during a rebalance or after a pause, no second instance applies the same records from its own position.",
                        c.label()
                    ),
                    _ => format!(
                        "One {} instance works on a given record at a time: no two instances claim the same records.",
                        c.label()
                    ),
                };
            }
            H::CommitReplayIsNoop => {
                "A replayed DB_COMMIT with the same operation id does nothing: the transaction is keyed by operation id."
            }
            H::CommitOutcomeKnown => {
                "A DB_COMMIT that commits is never reported to the handler as failed (no lost response, no timeout after the commit)."
            }
            H::CommitErrorsPropagate => {
                "A failing write fails the whole DB_COMMIT: the code does not catch the error, commit the rest and go on."
            }
            H::SerializableCheck => {
                "The in-transaction check sees every concurrent commit on the aggregate (serializable isolation, a lock or a constraint): no lost update."
            }
            H::StableOperationIds => "A client retry reuses the operation id of the first attempt.",
            H::SendOutcomeKnown => {
                "A PUBLISH, APPEND, JOURNAL append, STAGE or RELEASE that was accepted is never reported to the handler as failed."
            }
            H::AppendDedupUnbounded => {
                "The broker and the journal deduplicate appends by operation id for as long as the operation can be retried (no deduplication window)."
            }
            H::MessageIdsUnique => {
                "Two distinct messages never share an id, or a write whose id is already there fails its transaction: an outbox row never takes the id of another operation's row, a consumer's dedup record never stands for another operation's message."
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
            H::BatchReadIsolated => {
                "In a pass that reads a batch of records (design.batched), a record that cannot be read does not fail the read of its batch: the record is set aside, and the other records of the batch are read."
            }
            H::BatchProcessIsolated => {
                "In a pass that processes a batch of records (design.batched), an item whose processing fails (its send, its apply) does not stop the processing of the items after it: the item is set aside, and the pass goes on."
            }
            H::ConsumerDedupKept => {
                "Consumer dedup records are never removed: their retention outlasts every possible redelivery, including manual retries."
            }
            H::ConsumerRedeliversFailures => {
                "A consumer whose handler fails does not acknowledge the delivery, so it is delivered again."
            }
            H::FifoPerKeyConsumer => {
                "A consumer reads one aggregate's copies in log order and redelivers an unacknowledged copy before the next one."
            }
            H::FairProgress => {
                "Every progress step that stays enabled eventually runs and succeeds: nothing waits forever behind other work. (A batched pass that stops at a failing record is batch_read_isolated or batch_process_isolated.)"
            }
        };
        text.into()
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
                | H::MessageIdsUnique
                | H::RelayMarksOnlySentRows
                | H::RelayLosesOnlyInOutage
                | H::BatchReadIsolated
                | H::BatchProcessIsolated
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
                "when the database can roll back, a write may fail while the commit goes on without it, and the handler after it"
            }
            H::SendOutcomeKnown => {
                "an accepted send may be reported to the handler as failed, which a client retry repeats"
            }
            H::AppendDedupUnbounded => {
                "a retry that arrives after the deduplication window is appended again"
            }
            H::MessageIdsUnique => {
                "an outbox row may get the id of another operation's row still in the outbox: the commit keeps its decision and effect and writes no row, and a dispatch that reads its row by id gets the other operation's row and sends its message (again, if it was sent); a copy may get the id of another operation's dedup record: it is taken for a duplicate and acknowledged without its effect"
            }
            H::RelayMarksOnlySentRows => {
                "when the relay marks a row sent, it may mark another pending row sent too without sending it"
            }
            H::RelayLosesOnlyInOutage => {
                "a relay that gives up, or does not await confirmation, may lose a row without a broker outage"
            }
            H::BatchReadIsolated => {
                "a record that cannot be read, at every pass, may enter the batch of a batched component: its pass stops there, and no record of the batch advances"
            }
            H::BatchProcessIsolated => {
                "a record that fails at every processing may enter the batch of a batched component: the records the pass reaches after it do not advance (any pending record, or one committed later, may sort after it); those before it still do"
            }
            H::ConsumerDedupKept => {
                "a consumer dedup record may expire while copies of its event can still arrive"
            }
            H::ConsumerRedeliversFailures => {
                "when a handler can fail, the consumer may acknowledge the failed delivery and drop it"
            }
            H::SingleInstance(_) => {
                "not modeled (Keel runs one instance): the properties several instances could break are UNKNOWN"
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
                Step::Publish
                    | Step::Append { .. }
                    | Step::Journal { .. }
                    | Step::Stage
                    | Step::Release
            )
        });
        let publishes = publishes(d);
        let has = |f: &dyn Fn(&Worker) -> bool| d.workers.iter().any(f);
        match self {
            H::CommitReplayIsNoop | H::CommitOutcomeKnown => commit,
            // One write is enough: the commit then records nothing but the operation, and
            // the handler goes on to the next step.
            H::CommitErrorsPropagate => d.steps.iter().any(|s| {
                matches!(*s, Step::DbCommit { effect, outbox, history, .. }
                    if effect || outbox || history)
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
            // A collision needs another operation's row or dedup record.
            H::MessageIdsUnique => {
                p.domain.quantities.len() >= 2
                    && (d
                        .steps
                        .iter()
                        .any(|s| matches!(s, Step::DbCommit { outbox: true, .. }))
                        || d.dedup != crate::protocol::Dedup::None)
            }
            H::BrokerKeepsAccepted | H::ConsumerRedeliversFailures => publishes,
            // Keel starts a retry only once the first attempt failed or crashed; a
            // duplicate that runs alongside it exists only when clients retry.
            H::SingleInstance(Component::Handler) => p.failures.client_retries,
            H::SingleInstance(c) => c.in_design(d),
            H::ReleaseExactlyOnce => {
                d.steps.iter().any(|s| matches!(s, Step::Release))
                    || has(&|w| matches!(w, Worker::Resolver { .. }))
            }
            H::RelayMarksOnlySentRows => has(&|w| matches!(w, Worker::OutboxRelay { .. })),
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
            H::BatchReadIsolated | H::BatchProcessIsolated => {
                d.batched.iter().any(|c| c.in_design(d))
            }
            // A record is made only when a message is consumed.
            H::ConsumerDedupKept => publishes && d.dedup == crate::protocol::Dedup::Atomic,
            H::FifoPerKeyConsumer => p.requirements.tracks_order() && publishes,
            H::FairProgress => true,
        }
    }

    /// The properties whose verdict can depend on the hypothesis.
    pub fn affects(self) -> &'static [PropId] {
        use PropId::*;
        match self {
            H::CommitReplayIsNoop | H::CommitOutcomeKnown => &[Inv04, Inv08, Inv10, Inv12, Inv13],
            H::CommitErrorsPropagate => &[Inv03, Inv05, Inv06, Liv01, Liv02, Liv03, Liv04],
            H::SerializableCheck => &[Inv08],
            H::StableOperationIds => &[Inv04, Inv08, Inv10, Inv11, Inv13],
            // A staged event whose handler stopped waits for a resolver (LIV-05).
            H::SendOutcomeKnown => &[Inv04, Inv10, Inv11, Inv12, Inv13, Liv05],
            H::AppendDedupUnbounded => &[Inv04, Inv10, Inv11, Inv12],
            // A dropped row leaves nothing to publish from (INV-03, LIV-01) and its copy
            // never comes while the other operation's does (LIV-04); a dispatch that reads
            // its row by id then sends the other operation's message again (INV-04); a copy
            // taken for a duplicate never has its effect (LIV-03).
            H::MessageIdsUnique => &[Inv03, Inv04, Liv01, Liv03, Liv04],
            H::BrokerKeepsAccepted => &[Inv04, Inv10, Inv14, Liv03, Liv04],
            H::ReleaseExactlyOnce => &[Inv04, Inv10, Liv04],
            H::RelayMarksOnlySentRows => &[Inv03, Inv09, Liv01, Liv03, Liv04],
            H::RelayLosesOnlyInOutage => &[Inv03, Liv01, Liv03, Liv04],
            H::WorkersKeepNoVolatileState => &[Inv03, Inv06, Liv01, Liv02, Liv03, Liv05],
            // A checkpoint recorded apart from the effect can apply the effect twice
            // (INV-13) or, recorded first, skip it for good (INV-06, LIV-02).
            H::ProjectorCheckpointAtomic => &[Inv06, Inv13, Liv02],
            H::ResolverReadsConsistently => &[Inv01, Inv03, Inv07, Liv01, Liv05],
            H::ExpiryReadsCurrentState => &[Inv03, Inv06, Liv01, Liv02],
            // A stopped pass delays forever what its component makes happen: publication
            // (relays, resolver), materialization (projectors), resolution (resolver),
            // the consumer's effect.
            H::BatchReadIsolated | H::BatchProcessIsolated => &[Liv01, Liv02, Liv03, Liv04, Liv05],
            H::ConsumerDedupKept => &[Inv04, Inv10, Liv04],
            H::ConsumerRedeliversFailures => &[Liv03],
            H::FifoPerKeyConsumer => &[Inv10, Liv04],
            H::FairProgress => &[Liv01, Liv02, Liv03, Liv04, Liv05],
            H::SingleInstance(c) => match c {
                // A duplicate request run in parallel: both pass the check, both commit
                // or append, the client sees two answers.
                Component::Handler => &[Inv08, Inv10, Inv11, Inv12, Inv13],
                // Two instances send the same row twice, or out of order, or race the
                // record of what was sent.
                Component::OutboxRelay | Component::HistoryRelay | Component::JournalRelay => {
                    &[Inv03, Inv04, Inv09, Inv10, Liv01, Liv03, Liv04]
                }
                Component::Resolver => &[Inv01, Inv03, Inv04, Inv07, Liv01, Liv05],
                // Two instances apply the same record twice unless the checkpoint fences
                // them; one that resumes from a stale position can skip or stall.
                Component::Projector | Component::JournalProjector => &[Inv06, Inv13, Liv02],
                // Deletion by two instances: one can act on a state the other changed.
                Component::OutboxCleanup
                | Component::LogExpiry
                | Component::HistoryExpiry
                | Component::JournalExpiry => &[Inv03, Inv06, Liv01, Liv02],
                Component::Consumer => &[Inv04, Inv10, Liv03, Liv04],
            },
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
