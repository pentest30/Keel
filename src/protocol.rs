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
    /// `swallows_errors`: the handler catches a failure inside the transaction and goes on,
    /// so the transaction commits the writes made before the failure. Weaker than a commit
    /// should be: Keel models it to show what it loses and never synthesizes it.
    DbCommit {
        check: bool,
        effect: bool,
        outbox: bool,
        history: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        swallows_errors: bool,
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
    /// APPEND the decision to an independent durable journal (not visible to consumers).
    /// `guard` = expected-version append on the aggregate's journal stream.
    Journal { guard: bool },
    /// DISPATCH: send the operation's own outbox row right after the commit, outside any
    /// batch, and mark it sent on ACK (an immediate publish, `ClearOutbox`). Needs an
    /// earlier DB_COMMIT with `outbox`. A failed dispatch leaves the row pending for the
    /// relay and the handler still answers success; a crash during it leaves the client
    /// without an answer. Never synthesized: it trades latency, it fixes nothing.
    Dispatch,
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
                swallows_errors,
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
                let swallows = if swallows_errors {
                    ", swallows errors"
                } else {
                    ""
                };
                format!("DB_COMMIT[{}{swallows}]", parts.join("+"))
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
            Step::Journal { guard } => {
                if guard {
                    "JOURNAL[expected-version]".into()
                } else {
                    "JOURNAL[unguarded]".into()
                }
            }
            Step::Dispatch => "DISPATCH(own outbox row)".into(),
        }
    }
}

/// Background process. Workers hold no volatile state, so a crash cannot lose their work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "worker", rename_all = "snake_case")]
pub enum Worker {
    /// RELAY: publish pending outbox records, mark them sent on ACK. `ordered` = rows of
    /// one aggregate are relayed in commit order (head-of-line). `positional` (implies
    /// `ordered`) = progress is one recorded position per aggregate: a row is confirmed
    /// only once every earlier row is, and after a lost ACK everything from the recorded
    /// position is sent again, in order (log-tailing connectors such as CDC).
    /// Two weaker relays, which Keel models to show what they lose and never synthesizes:
    /// `unconfirmed` marks a row sent without waiting for the broker's confirmation, so a
    /// message the broker drops counts as sent; `gives_up` stops retrying a row once its
    /// retries fail and marks it failed, so it is never sent again.
    /// `skips_aged`: the relay's read leaves out rows older than an age (a `MaxAge`): a row
    /// that ages out stays in the outbox and is never sent. Never synthesized either.
    OutboxRelay {
        #[serde(default)]
        ordered: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        positional: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        unconfirmed: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        gives_up: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        skips_aged: bool,
    },
    /// EXPIRE outbox records; `require_sent` = only after a confirmed send.
    OutboxCleanup { require_sent: bool },
    /// PROJECT authoritative log entries into the database (effect + checkpoint atomic).
    Projector,
    /// EXPIRE broker log entries; `require_projected` = only after projection.
    LogExpiry { require_projected: bool },
    /// RECONSTRUCT the event from retained change history and RELAY it; checkpoint on ACK.
    /// `ordered` = history of one aggregate is relayed in commit order; `positional` as
    /// for the outbox relay.
    HistoryRelay {
        #[serde(default)]
        ordered: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        positional: bool,
    },
    /// EXPIRE change history; `require_published` = only after the publication checkpoint.
    HistoryExpiry { require_published: bool },
    /// Resolve staged events. With commit evidence: RELEASE. With a recorded abort: DISCARD.
    /// Otherwise `fence` records an ABORT in the database atomically (so a late commit is
    /// refused); without `fence` it discards on timeout. `ordered` = releases of one
    /// aggregate follow commit order.
    Resolver {
        fence: bool,
        #[serde(default)]
        ordered: bool,
        /// Without a fence: when there is no commit evidence yet, leave the staged event
        /// to be redelivered and checked again instead of discarding it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        wait: bool,
        /// The commit evidence is a marker row written by the commit. After publishing,
        /// the resolver deletes the marker and then acknowledges the staged event; a lost
        /// acknowledgement redelivers it, possibly after the marker is gone.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        cleanup: bool,
    },
    /// PROJECT journal entries into the database (effect + checkpoint atomic).
    JournalProjector,
    /// RELAY journal entries to the broker; checkpoint on ACK. `ordered` = per aggregate in
    /// journal order; `after_projection` = only once the database effect exists.
    JournalRelay {
        ordered: bool,
        after_projection: bool,
    },
    /// EXPIRE journal entries; `require_done` = only after projection and publication.
    JournalExpiry { require_done: bool },
}

fn relay_mode(ordered: bool, positional: bool) -> &'static str {
    match (ordered, positional) {
        (_, true) => ", ordered, replay from position",
        (true, false) => ", ordered",
        (false, false) => "",
    }
}

impl Worker {
    /// A relay that keeps one recorded position per aggregate (see `OutboxRelay`).
    pub fn is_positional(&self) -> bool {
        matches!(
            self,
            Worker::OutboxRelay {
                positional: true,
                ..
            } | Worker::HistoryRelay {
                positional: true,
                ..
            }
        )
    }

    pub fn is_ordered(&self) -> bool {
        matches!(
            self,
            Worker::OutboxRelay { ordered: true, .. }
                | Worker::HistoryRelay { ordered: true, .. }
                | Worker::Resolver { ordered: true, .. }
                | Worker::JournalRelay { ordered: true, .. }
        )
    }

    pub fn describe(&self) -> String {
        match *self {
            Worker::OutboxRelay {
                ordered,
                positional,
                unconfirmed,
                gives_up,
                skips_aged,
            } => format!(
                "RELAY(outbox{}{}{}{})",
                relay_mode(ordered, positional),
                if unconfirmed { ", unconfirmed" } else { "" },
                if gives_up { ", gives up" } else { "" },
                if skips_aged { ", skips aged rows" } else { "" }
            ),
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
            Worker::HistoryRelay {
                ordered,
                positional,
            } => format!(
                "RECONSTRUCT+RELAY(history{})",
                relay_mode(ordered, positional)
            ),
            Worker::HistoryExpiry { require_published } => format!(
                "EXPIRE(history, {})",
                if require_published {
                    "after publication"
                } else {
                    "any time"
                }
            ),
            Worker::Resolver {
                fence,
                ordered,
                wait,
                cleanup,
            } => format!(
                "RESOLVE(staged, {}{}{})",
                if fence {
                    "evidence + ABORT fence"
                } else if wait {
                    "wait for evidence"
                } else {
                    "discard on timeout"
                },
                if cleanup {
                    ", marker deleted after publish"
                } else {
                    ""
                },
                if ordered { ", ordered" } else { "" }
            ),
            Worker::JournalProjector => "PROJECT(journal -> db)".into(),
            Worker::JournalRelay {
                ordered,
                after_projection,
            } => {
                let mut f = Vec::new();
                if ordered {
                    f.push("ordered");
                }
                if after_projection {
                    f.push("after projection");
                }
                if f.is_empty() {
                    "RELAY(journal)".into()
                } else {
                    format!("RELAY(journal, {})", f.join(", "))
                }
            }
            Worker::JournalExpiry { require_done } => format!(
                "EXPIRE(journal, {})",
                if require_done {
                    "after projection and publication"
                } else {
                    "any time"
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
    /// The consumer acknowledges a delivery even when its handler fails, so the failed
    /// effect is never applied. Weaker than a consumer should be: Keel models it to show
    /// what it loses and never synthesizes it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub acks_failures: bool,
    /// The components whose pass reads a batch of records and processes it in one go
    /// (a relay that fetches its pending rows, a consumer that takes a batch of messages).
    /// Without `assumes.batch_read_isolated`, one record that cannot be read stops the
    /// whole pass, so no record of the batch advances. Without
    /// `assumes.batch_process_isolated`, one record whose processing always fails holds
    /// the records the pass reaches after it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub batched: Vec<crate::hypotheses::Component>,
    /// Mechanisms of the system that no primitive expresses. Keel never approximates
    /// them: the properties they can affect are UNKNOWN unless a counterexample rejects
    /// them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outside_model: Vec<crate::hypotheses::OutsideModel>,
    pub description: String,
    /// What supports each fact of the design (never used to decide a verdict).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub evidence: crate::evidence::EvidenceMap,
}

impl Protocol {
    pub fn validate(&self) -> Result<(), String> {
        if self.steps.is_empty() {
            return Err(format!("protocol {} has no request-path steps", self.id));
        }
        if self.steps.len() > 8 {
            return Err(format!("protocol {} exceeds 8 request-path steps", self.id));
        }
        for (i, s) in self.steps.iter().enumerate() {
            let outbox_before = self.steps[..i]
                .iter()
                .any(|s| matches!(s, Step::DbCommit { outbox: true, .. }));
            if *s == Step::Dispatch && !outbox_before {
                return Err(format!(
                    "protocol {}: dispatch (step {}) sends the operation's own outbox row, so it needs an earlier DB_COMMIT with outbox = true",
                    self.id,
                    i + 1
                ));
            }
        }
        for w in &self.workers {
            if w.is_positional() && !w.is_ordered() {
                return Err(format!(
                    "protocol {}: {} replays from a position, which requires ordered = true",
                    self.id,
                    w.describe()
                ));
            }
            if let Worker::Resolver {
                fence: true,
                wait: true,
                ..
            } = w
            {
                return Err(format!(
                    "protocol {}: a fenced resolver never waits (wait requires fence = false)",
                    self.id
                ));
            }
        }
        for c in &self.batched {
            if *c == crate::hypotheses::Component::Handler {
                return Err(format!(
                    "protocol {}: batched names the request handler, which runs one operation; name a worker or the consumer",
                    self.id
                ));
            }
            if !c.in_design(self) {
                return Err(format!(
                    "protocol {}: batched names {}, which the design does not have",
                    self.id,
                    c.key()
                ));
            }
        }
        let errors = crate::evidence::check_design(self);
        if !errors.is_empty() {
            return Err(format!("protocol {}: {}", self.id, errors.join("; ")));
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
                    ..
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
                Step::Journal { .. } => need(Capability::DurableJournal, step.describe()),
                Step::ReadCheck | Step::Publish | Step::Dispatch => {}
            }
        }
        for w in &self.workers {
            match *w {
                Worker::Projector | Worker::LogExpiry { .. } => {
                    need(Capability::DurableBrokerLog, w.describe())
                }
                Worker::HistoryRelay { .. } | Worker::HistoryExpiry { .. } => {
                    need(Capability::CommittedChangeHistory, w.describe())
                }
                Worker::Resolver { fence: true, .. } => {
                    need(Capability::AtomicLocalTransaction, w.describe())
                }
                Worker::JournalProjector
                | Worker::JournalRelay { .. }
                | Worker::JournalExpiry { .. } => need(Capability::DurableJournal, w.describe()),
                Worker::Resolver { fence: false, .. }
                | Worker::OutboxRelay { .. }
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

    /// True if any worker preserves per-aggregate order.
    pub fn ordered_workers(&self) -> bool {
        self.workers.iter().any(Worker::is_ordered)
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
        if self.acks_failures {
            s.push_str(", acks failures");
        }
        s
    }
}
