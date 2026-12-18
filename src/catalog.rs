//! Reference protocol catalog (FR-04) and scenario problems.
//!
//! These are baseline models and negative controls, composed from the same primitives
//! that synthesis (M2) will enumerate. Pattern names are labels, never validity rules.

use crate::hypotheses::Hypothesis;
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
        acks_failures: false,
        batched: Vec::new(),
        outside_model: Vec::new(),
        description: description.into(),
        evidence: Default::default(),
    }
}

const COMMIT: Step = Step::DbCommit {
    check: true,
    effect: true,
    outbox: false,
    history: false,
    swallows_errors: false,
};
const COMMIT_OUTBOX: Step = Step::DbCommit {
    check: true,
    effect: true,
    outbox: true,
    history: false,
    swallows_errors: false,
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
                Worker::OutboxRelay {
                    ordered: false,
                    positional: false,
                    unconfirmed: false,
                    gives_up: false,
                    skips_aged: false,
                },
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
                Worker::OutboxRelay {
                    ordered: false,
                    positional: false,
                    unconfirmed: false,
                    gives_up: false,
                    skips_aged: false,
                },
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
                Worker::OutboxRelay {
                    ordered: false,
                    positional: false,
                    unconfirmed: false,
                    gives_up: false,
                    skips_aged: false,
                },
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
                    swallows_errors: false,
                },
            ],
            vec![
                Worker::OutboxRelay {
                    ordered: false,
                    positional: false,
                    unconfirmed: false,
                    gives_up: false,
                    skips_aged: false,
                },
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
            vec![Worker::Resolver {
                fence: true,
                ordered: false,
                wait: false,
                cleanup: false,
            }],
            Dedup::Atomic,
            "Stage invisibly, commit, release; a resolver releases on commit evidence or fences and discards.",
        ),
        proto(
            "commit-gated-timeout-discard",
            "Commit-gated messaging that discards on timeout",
            Some("Commit-Gated Messaging (unsafe expiry)"),
            Database,
            vec![Step::Stage, COMMIT, Step::Release],
            vec![Worker::Resolver {
                fence: false,
                ordered: false,
                wait: false,
                cleanup: false,
            }],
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
                swallows_errors: false,
            }],
            vec![
                Worker::HistoryRelay {
                    ordered: false,
                    positional: false,
                },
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
                swallows_errors: false,
            }],
            vec![
                Worker::HistoryRelay {
                    ordered: false,
                    positional: false,
                },
                Worker::HistoryExpiry {
                    require_published: false,
                },
            ],
            Dedup::Atomic,
            "Change history may expire before the event is published.",
        ),
        // ---------------------------------------------------- M3: ordering variants
        proto(
            "outbox-ordered",
            "Transactional outbox with a per-aggregate ordered relay",
            Some("Transactional Outbox"),
            Database,
            vec![COMMIT_OUTBOX],
            vec![
                Worker::OutboxRelay {
                    ordered: true,
                    positional: false,
                    unconfirmed: false,
                    gives_up: false,
                    skips_aged: false,
                },
                Worker::OutboxCleanup { require_sent: true },
            ],
            Dedup::Atomic,
            "The relay sends one aggregate's rows in commit order and waits on the oldest.",
        ),
        proto(
            "outbox-ordered-no-dedup",
            "Ordered outbox relay feeding a consumer without dedup",
            Some("Transactional Outbox"),
            Database,
            vec![COMMIT_OUTBOX],
            vec![
                Worker::OutboxRelay {
                    ordered: true,
                    positional: false,
                    unconfirmed: false,
                    gives_up: false,
                    skips_aged: false,
                },
                Worker::OutboxCleanup { require_sent: true },
            ],
            Dedup::None,
            "Events become visible in order, but a copy re-sent after a lost ACK lands behind a later event.",
        ),
        proto(
            "outbox-positional-no-dedup",
            "Log-tailing relay that replays from its recorded position, consumer without dedup",
            Some("Transactional Outbox"),
            Database,
            vec![COMMIT_OUTBOX],
            vec![
                Worker::OutboxRelay {
                    ordered: true,
                    positional: true,
                    unconfirmed: false,
                    gives_up: false,
                    skips_aged: false,
                },
                Worker::OutboxCleanup { require_sent: true },
            ],
            Dedup::None,
            "Like a CDC connector: after a lost ACK it re-sends everything from its last recorded position, so newer events follow the stale copy again.",
        ),
        proto(
            "cdc-ordered",
            "CDC relaying one aggregate's history in commit order",
            Some("CDC + deterministic event reconstruction"),
            Database,
            vec![Step::DbCommit {
                check: true,
                effect: true,
                outbox: false,
                history: true,
                swallows_errors: false,
            }],
            vec![
                Worker::HistoryRelay {
                    ordered: true,
                    positional: false,
                },
                Worker::HistoryExpiry {
                    require_published: true,
                },
            ],
            Dedup::Atomic,
            "Change history is tailed in commit order, as a log-based CDC reader does.",
        ),
        proto(
            "commit-gated-ordered",
            "Commit-gated messaging released only by an ordered resolver",
            Some("Commit-Gated Messaging"),
            Database,
            vec![Step::Stage, COMMIT],
            vec![Worker::Resolver {
                fence: true,
                ordered: true,
                wait: false,
                cleanup: false,
            }],
            Dedup::Atomic,
            "The request path never releases; the resolver releases in commit order.",
        ),
        // ---------------------------------------------- M3: independent journal authority
        proto(
            "event-sourcing-journal",
            "Event sourcing on an independent journal, projected and published",
            Some("Event sourcing + projection/publication"),
            Journal,
            vec![Step::Journal { guard: true }],
            vec![
                Worker::JournalProjector,
                Worker::JournalRelay {
                    ordered: false,
                    after_projection: false,
                },
                Worker::JournalExpiry { require_done: true },
            ],
            Dedup::Atomic,
            "The decision is a guarded journal append; a projector and a relay derive D and P.",
        ),
        proto(
            "event-sourcing-journal-db-first",
            "Event sourcing on a journal, publishing only after projection",
            Some("Event sourcing + projection/publication"),
            Journal,
            vec![Step::Journal { guard: true }],
            vec![
                Worker::JournalProjector,
                Worker::JournalRelay {
                    ordered: false,
                    after_projection: true,
                },
                Worker::JournalExpiry { require_done: true },
            ],
            Dedup::Atomic,
            "The relay waits for the database effect, so the event is never ahead of the database.",
        ),
        proto(
            "event-sourcing-journal-unguarded",
            "Event sourcing on a journal without an expected-version guard",
            Some("Event sourcing (unguarded append)"),
            Journal,
            vec![Step::ReadCheck, Step::Journal { guard: false }],
            vec![
                Worker::JournalProjector,
                Worker::JournalRelay {
                    ordered: false,
                    after_projection: false,
                },
            ],
            Dedup::Atomic,
            "Availability is read, then appended to the journal without a guard.",
        ),
        proto(
            "journal-unsafe-retention",
            "Event sourcing on a journal with retention independent of progress",
            Some("Event sourcing (unsafe retention)"),
            Journal,
            vec![Step::Journal { guard: true }],
            vec![
                Worker::JournalProjector,
                Worker::JournalRelay {
                    ordered: false,
                    after_projection: false,
                },
                Worker::JournalExpiry {
                    require_done: false,
                },
            ],
            Dedup::Atomic,
            "Journal entries may expire before they are projected or published.",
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
            per_key_order: false,
            per_key_convergence: false,
            broker_holds_confirmed: false,
        },
        domain: Domain {
            stock: 100,
            stock_max: None,
            quantities: vec![60, 60],
            keys: vec![],
        },
        failures: FailureModel::default(),
        limits: Limits::default(),
        // The reference scenarios state every hypothesis, which keeps the catalog's
        // verdicts; each verified property lists the ones it depends on.
        assumes: Hypothesis::ALL.into_iter().collect(),
        contradicted_by: Default::default(),
        exceptions: Vec::new(),
        excepted: Default::default(),
        evidence: Default::default(),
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
        "ordered-db-first" => Some(ordered_db_first_problem()),
        "journal" => Some(journal_problem()),
        "journal-db-first" => Some(journal_db_first_problem()),
        "two-aggregates" => Some(two_aggregates_problem()),
        "ordered-idempotent" => Some(ordered_idempotent_problem()),
        "converging-idempotent" => Some(converging_idempotent_problem()),
        _ => None,
    }
}

pub const SCENARIOS: [&str; 9] = [
    "db-first",
    "event-first",
    "broker-only-db-first",
    "ordered-db-first",
    "journal",
    "journal-db-first",
    "two-aggregates",
    "ordered-idempotent",
    "converging-idempotent",
];

/// Database-first visibility plus per-aggregate event order. Both operations fit in
/// stock, so both are authorized and their relative order matters.
pub fn ordered_db_first_problem() -> Problem {
    let mut p = db_first_problem();
    p.name = "Order confirmation, database-first, events in order per aggregate".into();
    p.requirements.per_key_order = true;
    p.domain.quantities = vec![30, 30];
    p
}

/// Only an independent journal may hold the decision; D and P are both derived.
pub fn journal_problem() -> Problem {
    let mut p = event_first_problem();
    p.name = "Order confirmation, decision on an independent journal".into();
    p.allowed_authorities = vec![Authority::Journal];
    p.capabilities.insert(Capability::DurableJournal, Tri::Yes);
    // The journal search space (about 32,600 candidates at 3 steps) exceeds the default
    // cap; raise it so the search is complete rather than truncated.
    p.limits.max_candidates = 50_000;
    p
}

/// Per-aggregate order for a consumer whose effect is idempotent but order-sensitive
/// (for example "set the stock level to x"): duplicates are harmless, stale copies are not.
pub fn ordered_idempotent_problem() -> Problem {
    let mut p = ordered_db_first_problem();
    p.name = "Ordered events for an idempotent, order-sensitive consumer".into();
    p.requirements.at_most_once_effect = false;
    p
}

/// An order-sensitive, idempotent consumer that only needs to end in the right state:
/// the newest event of each aggregate must be applied last (LIV-04). Transient
/// regressions are tolerated, so INV-09 and INV-10 are not required.
pub fn converging_idempotent_problem() -> Problem {
    let mut p = ordered_idempotent_problem();
    p.name = "Idempotent, order-sensitive consumer that must converge".into();
    p.requirements.per_key_order = false;
    p.requirements.per_key_convergence = true;
    // Designs without dedup fail only LIV-04, which needs each complete graph, and no
    // INV-09/10 violation stops their exploration early. The relay designs compared here
    // need one request-path step; two steps take more than ten minutes.
    p.limits.max_steps = 1;
    p
}

/// Journal authority with database-first visibility: publication must wait for D.
pub fn journal_db_first_problem() -> Problem {
    let mut p = journal_problem();
    p.name = "Journal authority, database-first visibility".into();
    p.requirements.db_first_visibility = true;
    p
}

/// Two operations on different aggregates: no capacity contention between them.
pub fn two_aggregates_problem() -> Problem {
    let mut p = event_first_problem();
    p.name = "Order confirmation, operations on two different aggregates".into();
    p.domain.keys = vec![0, 1];
    // The two aggregates are independent, so each is explored on its own
    // (`verify::aggregate_groups`) and the default three request-path steps stay fast.
    p
}

/// Contradictory on purpose (AC-12): only the broker may hold the decision, yet the
/// database effect must become visible before the event.
pub fn broker_only_db_first_problem() -> Problem {
    let mut p = db_first_problem();
    p.name = "Broker-only authority with database-first visibility (contradictory)".into();
    p.allowed_authorities = vec![Authority::Broker];
    p
}
