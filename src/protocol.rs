//! Typed vocabulary of architectural primitives (FR-02) and protocol composition.
//!
//! A protocol is data: a request-path sequence of atomic steps, a set of background
//! recovery workers and a consumer deduplication tactic. Semantics live in `model.rs`.

use crate::spec::{Authority, Capability};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// One atomic step of the request handler. Each step is a single atomicity boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "primitive", rename_all = "snake_case")]
pub enum Step {
    /// AUTHORIZE outside any transaction: read the authoritative state and remember the
    /// verdict in volatile memory (check-then-act; not concurrency-safe on its own).
    ReadCheck,
    /// DB_COMMIT: one local transaction. `check` re-validates the domain invariant inside
    /// the transaction; `effect` writes the business effect (D); `outbox` writes a
    /// recoverable event record; `history` makes the change visible to CDC.
    DbCommit {
        check: bool,
        effect: bool,
        outbox: bool,
        history: bool,
    },
    /// APPEND to the broker log, making the event visible. `guard` = conditional append
    /// (expected version re-validated atomically with the append).
    Append { guard: bool },
    /// Direct publish with no durable recovery record (dual write).
    Publish,
    /// STAGE: durably hold an invisible event in the broker.
    Stage,
    /// RELEASE: make a staged event visible, only with commit evidence.
    Release,
}

impl Step {
    pub fn describe(&self) -> String {
        match *self {
            Step::ReadCheck => "AUTHORIZE(read, unlocked)".into(),
            Step::DbCommit {
                check,
                effect,
                outbox,
                history,
            } => {
                let mut parts = Vec::new();
                if check {
                    parts.push("check");
                }
                if effect {
                    parts.push("effect");
                }
                if outbox {
                    parts.push("outbox");
                }
                if history {
                    parts.push("history");
                }
                format!("DB_COMMIT[{}]", parts.join("+"))
            }
            Step::Append { guard } => {
                if guard {
                    "APPEND[expected-version]".into()
                } else {
                    "APPEND[unguarded]".into()
                }
            }
            Step::Publish => "PUBLISH(direct)".into(),
            Step::Stage => "STAGE".into(),
            Step::Release => "RELEASE".into(),
        }
    }
}

/// Background process. Workers hold no volatile state, so a crash cannot lose their work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "worker", rename_all = "snake_case")]
pub enum Worker {
    /// RELAY: publish pending outbox records, mark them sent on ACK.
    OutboxRelay,
    /// EXPIRE outbox records; `require_sent` = only after a confirmed send.
    OutboxCleanup { require_sent: bool },
    /// PROJECT authoritative log entries into the database (effect + checkpoint atomic).
    Projector,
    /// EXPIRE broker log entries; `require_projected` = only after projection.
    LogExpiry { require_projected: bool },
    /// RECONSTRUCT the event from retained change history and RELAY it; checkpoint on ACK.
    HistoryRelay,
    /// EXPIRE change history; `require_published` = only after the publication checkpoint.
    HistoryExpiry { require_published: bool },
    /// Resolve staged events. With commit evidence: RELEASE. With a recorded abort: DISCARD.
    /// Otherwise `fence` records an ABORT in the database atomically (so a late commit is
    /// refused); without `fence` it discards on timeout.
    Resolver { fence: bool },
}

impl Worker {
    pub fn describe(&self) -> String {
        match *self {
            Worker::OutboxRelay => "RELAY(outbox)".into(),
            Worker::OutboxCleanup { require_sent } => {
                format!(
                    "EXPIRE(outbox, {})",
                    if require_sent {
                        "after ACK"
                    } else {
                        "any time"
                    }
                )
            }
            Worker::Projector => "PROJECT(log -> db)".into(),
            Worker::LogExpiry { require_projected } => format!(
                "EXPIRE(log, {})",
                if require_projected {
                    "after projection"
                } else {
                    "any time"
                }
            ),
            Worker::HistoryRelay => "RECONSTRUCT+RELAY(history)".into(),
            Worker::HistoryExpiry { require_published } => format!(
                "EXPIRE(history, {})",
                if require_published {
                    "after publication"
                } else {
                    "any time"
                }
            ),
            Worker::Resolver { fence } => format!(
                "RESOLVE(staged, {})",
                if fence {
                    "evidence + ABORT fence"
                } else {
                    "discard on timeout"
                }
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dedup {
    /// Every delivery applies the business effect.
    None,
    /// Operation id and business effect recorded in one atomic step.
    Atomic,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Protocol {
    pub id: String,
    pub name: String,
    /// Classification label only; never used to decide validity.
    pub pattern: Option<String>,
    pub authority: Authority,
    pub steps: Vec<Step>,
    pub workers: Vec<Worker>,
    pub dedup: Dedup,
    pub description: String,
}

impl Protocol {
    pub fn validate(&self) -> Result<(), String> {
        if self.steps.is_empty() {
            return Err(format!("protocol {} has no request-path steps", self.id));
        }
        if self.steps.len() > 8 {
            return Err(format!("protocol {} exceeds 8 request-path steps", self.id));
        }
        Ok(())
    }

    /// Capabilities this protocol assumes, with the element that needs each one.
    pub fn required_capabilities(&self) -> BTreeMap<Capability, String> {
        let mut req: BTreeMap<Capability, String> = BTreeMap::new();
        let mut need = |c: Capability, why: String| {
            req.entry(c).or_insert(why);
        };
        for step in &self.steps {
            match *step {
                Step::DbCommit {
                    check,
                    effect,
                    outbox,
                    history,
                } => {
                    let writes = effect as u8 + outbox as u8 + history as u8;
                    if writes > 1 || check {
                        need(Capability::AtomicLocalTransaction, step.describe());
                    }
                    if history {
                        need(Capability::CommittedChangeHistory, step.describe());
                    }
                }
                Step::Append { guard } => {
                    need(Capability::DurableBrokerLog, step.describe());
                    if guard {
                        need(Capability::ConditionalAppend, step.describe());
                    }
                }
                Step::Stage | Step::Release => need(Capability::DurableStaging, step.describe()),
                Step::ReadCheck | Step::Publish => {}
            }
        }
        for w in &self.workers {
            match *w {
                Worker::Projector | Worker::LogExpiry { .. } => {
                    need(Capability::DurableBrokerLog, w.describe())
                }
                Worker::HistoryRelay | Worker::HistoryExpiry { .. } => {
                    need(Capability::CommittedChangeHistory, w.describe())
                }
                Worker::Resolver { fence: true } => {
                    need(Capability::AtomicLocalTransaction, w.describe())
                }
                Worker::Resolver { fence: false }
                | Worker::OutboxRelay
                | Worker::OutboxCleanup { .. } => {}
            }
        }
        if self.dedup == Dedup::Atomic {
            need(Capability::AtomicDeduplication, "consumer dedup".into());
        }
        req
    }

    pub fn uses_append(&self) -> bool {
        self.steps.iter().any(|s| matches!(s, Step::Append { .. }))
    }

    pub fn has_worker(&self, pred: impl Fn(&Worker) -> bool) -> bool {
        self.workers.iter().any(pred)
    }

    /// One-line structural description, e.g. `DB_COMMIT[check+effect+outbox] ; RELAY(outbox)`.
    pub fn signature(&self) -> String {
        let steps: Vec<String> = self.steps.iter().map(Step::describe).collect();
        let workers: Vec<String> = self.workers.iter().map(Worker::describe).collect();
        let mut s = format!(
            "authority={} | {}",
            self.authority.label(),
            steps.join(" -> ")
        );
        if !workers.is_empty() {
            s.push_str(&format!(" | workers: {}", workers.join(", ")));
        }
        s.push_str(&format!(" | dedup={:?}", self.dedup));
        s
    }
}
