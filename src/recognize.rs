//! Structural pattern recognition (FR-03 step 7, FR-04).
//!
//! Runs only after verification and only attaches labels. A candidate's admissibility
//! never depends on these names; a candidate matching no signature is still valid.

use crate::protocol::{Dedup, Protocol, Step, Worker};
use crate::spec::Authority;
use crate::synthesis::commit_point;
use serde::Serialize;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Recognition {
    /// Known pattern families whose structural signature the candidate contains.
    pub patterns: Vec<String>,
    /// Composable tactics present in the candidate.
    pub tactics: Vec<String>,
}

impl Recognition {
    pub fn label(&self) -> String {
        if self.patterns.is_empty() {
            "unclassified composition".into()
        } else {
            self.patterns.join(" + ")
        }
    }
}

pub fn recognize(p: &Protocol) -> Recognition {
    let steps = &p.steps;
    let commit = commit_point(p.authority, steps);
    let pos = |pred: fn(&Step) -> bool| steps.iter().position(pred);
    let has_worker = |pred: fn(&Worker) -> bool| p.workers.iter().any(pred);
    let mut r = Recognition::default();

    let commit_writes = |pred: fn(&Step) -> bool| commit.is_some_and(|c| pred(&steps[c]));

    // Atomic state + event intent at the commit point, read by a relay.
    if p.authority == Authority::Database
        && commit_writes(|s| matches!(s, Step::DbCommit { outbox: true, .. }))
        && has_worker(|w| matches!(w, Worker::OutboxRelay { .. }))
    {
        r.patterns.push("Transactional Outbox".into());
    }
    // Events reconstructed from retained committed history.
    if commit_writes(|s| matches!(s, Step::DbCommit { history: true, .. }))
        && has_worker(|w| matches!(w, Worker::HistoryRelay { .. }))
    {
        r.patterns
            .push("CDC + deterministic event reconstruction".into());
    }
    // Invisible staging before the commit point, released on commit evidence.
    if let (Some(stage), Some(c)) = (pos(|s| matches!(s, Step::Stage)), commit)
        && stage < c
        && (steps[c..].iter().any(|s| matches!(s, Step::Release))
            || has_worker(|w| matches!(w, Worker::Resolver { .. })))
    {
        r.patterns.push("Commit-Gated Messaging".into());
    }
    // Durable event-first acceptance with a replayable self-consumer.
    if p.authority == Authority::Broker && has_worker(|w| matches!(w, Worker::Projector)) {
        r.patterns
            .push("Listen to Yourself / event-first projection".into());
    }
    // The decision is an append to an independent event store; D and P are derived.
    if p.authority == Authority::Journal
        && has_worker(|w| matches!(w, Worker::JournalProjector | Worker::JournalRelay { .. }))
    {
        r.patterns
            .push("Event sourcing + projection/publication".into());
    }
    if p.authority == Authority::Database && pos(|s| matches!(s, Step::Publish)).is_some() {
        r.patterns.push("Direct dual write".into());
    }

    if p.dedup == Dedup::Atomic {
        r.tactics.push("idempotent consumer (atomic dedup)".into());
    }
    if pos(|s| matches!(s, Step::ReadCheck)).is_some() {
        r.tactics.push("check-then-act authorization".into());
    }
    if p.authority == Authority::Broker
        && commit.is_some_and(|c| {
            steps[c + 1..]
                .iter()
                .any(|s| matches!(s, Step::DbCommit { .. }))
        })
    {
        r.tactics.push("in-request materialization".into());
    }
    if p.authority == Authority::Database
        && pos(|s| matches!(s, Step::Publish)).is_some()
        && r.patterns.len() > 1
    {
        r.tactics
            .push("eager direct publish with durable fallback".into());
    }
    if pos(|s| matches!(s, Step::Dispatch)).is_some() {
        r.tactics
            .push("eager dispatch of the outbox row after the commit".into());
    }
    for w in &p.workers {
        let t = match w {
            Worker::OutboxCleanup { require_sent: true }
            | Worker::LogExpiry {
                require_projected: true,
            }
            | Worker::HistoryExpiry {
                require_published: true,
            }
            | Worker::JournalExpiry { require_done: true } => {
                "retention bounded by confirmed progress"
            }
            Worker::OutboxCleanup {
                require_sent: false,
            }
            | Worker::LogExpiry {
                require_projected: false,
            }
            | Worker::HistoryExpiry {
                require_published: false,
            }
            | Worker::JournalExpiry {
                require_done: false,
            } => "retention independent of progress",
            Worker::Resolver { fence: true, .. } => "fenced resolution",
            Worker::Resolver { fence: false, .. } => "timeout discard",
            Worker::JournalRelay {
                after_projection: true,
                ..
            } => "publication gated on projection",
            _ => "",
        };
        let ordered = w
            .is_ordered()
            .then_some("per-aggregate ordered relay (head-of-line)");
        let positional = w
            .is_positional()
            .then_some("replay from a recorded position (log-tailing relay)");
        for t in [Some(t).filter(|t| !t.is_empty()), ordered, positional]
            .into_iter()
            .flatten()
        {
            if !r.tactics.iter().any(|x| x == t) {
                r.tactics.push(t.into());
            }
        }
    }
    r
}
