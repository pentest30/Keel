//! Reference protocol catalog (FR-04) and scenario problems.
//!
//! These are baseline models and negative controls, composed from the same primitives
//! that synthesis (M2) will enumerate. Pattern names are labels, never validity rules.

use crate::protocol::{Dedup, Protocol, Step, Worker};
use crate::spec::{
    Authority, Capability, Domain, FailureModel, Limits, PROBLEM_SCHEMA, Problem, Requirements, Tri,
};
use std::collections::BTreeMap;

#[allow(clippy::too_many_arguments)]
fn proto(
    id: &str,
    name: &str,
    pattern: Option<&str>,
    authority: Authority,
    steps: Vec<Step>,
    workers: Vec<Worker>,
    dedup: Dedup,
    description: &str,
) -> Protocol {
    Protocol {
        id: id.into(),
        name: name.into(),
        pattern: pattern.map(Into::into),
        authority,
        steps,
        workers,
        dedup,
        description: description.into(),
    }
}

const COMMIT: Step = Step::DbCommit {
    check: true,
    effect: true,
    outbox: false,
    history: false,
};
const COMMIT_OUTBOX: Step = Step::DbCommit {
    check: true,
    effect: true,
    outbox: true,
    history: false,
};

pub fn all() -> Vec<Protocol> {
    use Authority::*;
    vec![
        proto(
            "dual-write-db-first",
            "Direct dual write (commit, then publish)",
            Some("Direct dual write (negative control)"),
            Database,
            vec![COMMIT, Step::Publish],
            vec![],
            Dedup::Atomic,
            "Commit locally, then publish directly with no recovery record.",
        ),
        proto(
            "dual-write-publish-first",
            "Direct dual write (publish, then commit)",
            Some("Direct dual write (negative control)"),
            Database,
            vec![Step::Publish, COMMIT],
            vec![],
            Dedup::Atomic,
            "Publish directly, then commit locally.",
        ),
        proto(
            "outbox",
            "Transactional outbox with relay and atomic consumer dedup",
            Some("Transactional Outbox"),
            Database,
            vec![COMMIT_OUTBOX],
            vec![
                Worker::OutboxRelay,
                Worker::OutboxCleanup { require_sent: true },
            ],
            Dedup::Atomic,
            "Business effect and event record commit atomically; a relay publishes and retries.",
        ),
        proto(
            "outbox-no-dedup",
            "Transactional outbox without consumer dedup",
            Some("Transactional Outbox"),
            Database,
            vec![COMMIT_OUTBOX],
            vec![
                Worker::OutboxRelay,
                Worker::OutboxCleanup { require_sent: true },
            ],
            Dedup::None,
            "As outbox, but the consumer applies every delivery.",
        ),
        proto(
            "outbox-unsafe-cleanup",
            "Transactional outbox with eager row cleanup",
            Some("Transactional Outbox (unsafe retention)"),
            Database,
            vec![COMMIT_OUTBOX],
            vec![
                Worker::OutboxRelay,
                Worker::OutboxCleanup {
                    require_sent: false,
                },
            ],
            Dedup::Atomic,
            "Outbox rows may be deleted before a confirmed send.",
        ),
        proto(
            "outbox-unchecked",
            "Transactional outbox with check-then-act authorization",
            Some("Transactional Outbox (unsafe concurrency)"),
            Database,
            vec![
                Step::ReadCheck,
                Step::DbCommit {
                    check: false,
                    effect: true,
                    outbox: true,
                    history: false,
                },
            ],
            vec![
                Worker::OutboxRelay,
                Worker::OutboxCleanup { require_sent: true },
            ],
            Dedup::Atomic,
            "Availability is read outside the transaction; the commit does not re-check it.",
        ),
        proto(
            "listen-to-yourself",
            "Event-first conditional append with self-projection",
            Some("Listen to Yourself"),
            Broker,
            vec![Step::Append { guard: true }],
            vec![
                Worker::Projector,
                Worker::LogExpiry {
                    require_projected: true,
                },
            ],
            Dedup::Atomic,
            "The broker log is the authority; the service projects its own events into the database.",
        ),
        proto(
            "listen-to-yourself-unchecked",
            "Event-first append with check-then-act authorization",
            Some("Listen to Yourself (unsafe concurrency)"),
            Broker,
            vec![Step::ReadCheck, Step::Append { guard: false }],
            vec![
                Worker::Projector,
                Worker::LogExpiry {
                    require_projected: true,
                },
            ],
            Dedup::Atomic,
            "Availability is read, then appended without an expected-version guard.",
        ),
        proto(
            "commit-gated",
            "Commit-gated messaging with fenced resolver",
            Some("Commit-Gated Messaging"),
            Database,
            vec![Step::Stage, COMMIT, Step::Release],
            vec![Worker::Resolver { fence: true }],
            Dedup::Atomic,
            "Stage invisibly, commit, release; a resolver releases on commit evidence or fences and discards.",
        ),
        proto(
            "commit-gated-timeout-discard",
            "Commit-gated messaging that discards on timeout",
            Some("Commit-Gated Messaging (unsafe expiry)"),
            Database,
            vec![Step::Stage, COMMIT, Step::Release],
            vec![Worker::Resolver { fence: false }],
            Dedup::Atomic,
            "The resolver discards a staged event when it sees no commit yet.",
        ),
        proto(
            "cdc-reconstruction",
            "CDC with deterministic event reconstruction",
            Some("CDC + deterministic event reconstruction"),
            Database,
            vec![Step::DbCommit {
                check: true,
                effect: true,
                outbox: false,
                history: true,
            }],
            vec![
                Worker::HistoryRelay,
                Worker::HistoryExpiry {
                    require_published: true,
                },
            ],
            Dedup::Atomic,
            "Events are reconstructed from retained committed history and relayed.",
        ),
        proto(
            "cdc-unsafe-retention",
            "CDC with retention independent of publication",
            Some("CDC (unsafe retention)"),
            Database,
            vec![Step::DbCommit {
                check: true,
                effect: true,
                outbox: false,
                history: true,
            }],
            vec![
                Worker::HistoryRelay,
                Worker::HistoryExpiry {
                    require_published: false,
                },
            ],
            Dedup::Atomic,
            "Change history may expire before the event is published.",
        ),
    ]
}

pub fn get(id: &str) -> Option<Protocol> {
    all().into_iter().find(|p| p.id == id)
}

fn all_capabilities(v: Tri) -> BTreeMap<Capability, Tri> {
    [
        Capability::AtomicLocalTransaction,
        Capability::DurableBrokerLog,
        Capability::ConditionalAppend,
        Capability::DurableStaging,
        Capability::CommittedChangeHistory,
        Capability::AtomicDeduplication,
    ]
    .into_iter()
    .map(|c| (c, v))
    .collect()
}

/// Order confirmation: database-first visibility required (AC-01 shape).
pub fn db_first_problem() -> Problem {
    Problem {
        schema: PROBLEM_SCHEMA.into(),
        name: "Order confirmation, database-first visibility".into(),
        allowed_authorities: vec![Authority::Database, Authority::Broker],
        capabilities: all_capabilities(Tri::Yes),
        requirements: Requirements {
            db_first_visibility: true,
            at_most_once_effect: true,
            eventual_publication: true,
            eventual_materialization: true,
            eventual_consumer_effect: true,
        },
        domain: Domain {
            stock: 100,
            quantities: vec![60, 60],
        },
        failures: FailureModel::default(),
        limits: Limits::default(),
    }
}

/// Event-first acceptance with eventual database projection allowed (AC-02 shape).
pub fn event_first_problem() -> Problem {
    let mut p = db_first_problem();
    p.name = "Order confirmation, eventual database projection allowed".into();
    p.requirements.db_first_visibility = false;
    p
}

pub fn scenario(name: &str) -> Option<Problem> {
    match name {
        "db-first" => Some(db_first_problem()),
        "event-first" => Some(event_first_problem()),
        "broker-only-db-first" => Some(broker_only_db_first_problem()),
        _ => None,
    }
}

pub const SCENARIOS: [&str; 3] = ["db-first", "event-first", "broker-only-db-first"];

/// Contradictory on purpose (AC-12): only the broker may hold the decision, yet the
/// database effect must become visible before the event.
pub fn broker_only_db_first_problem() -> Problem {
    let mut p = db_first_problem();
    p.name = "Broker-only authority with database-first visibility (contradictory)".into();
    p.allowed_authorities = vec![Authority::Broker];
    p
}
