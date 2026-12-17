//! Documented exceptions: traces a property accepts.
//!
//! A real library often breaks a property on purpose, and says so: CAP gives up on a
//! message after `FailedRetryCount` attempts and deletes a failed row after
//! `FailedMessageExpiredAfter`. Such a known cause rejects the property with every
//! hypothesis asserted, and the first counterexample hides every other cause: a new defect
//! on the same property stays invisible.
//!
//! An exception names a property and a behavior of the model, with its source. Keel checks
//! the property on the system without that behavior, as if the code did not have it, so the
//! other causes show. The behavior stays in the model for every other property. The
//! report lists the exceptions applied, and one without a source is a premise without a
//! source: the property is at best CONDITIONAL.
//!
//! The property is checked on the system without the behavior, not on the runs of the
//! real system that avoid it. The two differ under fairness: a run that waits forever
//! while the behavior stays possible is unfair in the real system (the behavior would
//! eventually happen) but fair without it. That is the point: such a run is a cause of its
//! own (records stuck until they expire), which the expiry would hide.

use crate::evidence::Evidence;
use crate::hypotheses::Component;
use crate::protocol::{Protocol, Worker};
use crate::spec::Problem;
use crate::verify::PropId;
use serde::{Deserialize, Serialize};

/// A behavior of the model that an exception can set aside: the weaker variants of the
/// primitives, which lose work on purpose.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Behavior {
    /// An outbox relay with `gives_up` stops retrying a row and marks it failed.
    RelayGivesUp,
    /// An outbox relay with `unconfirmed` marks a row sent though the broker dropped it.
    RelayUnconfirmed,
    /// An expiry worker that does not wait for its condition deletes a record not yet
    /// sent, projected or published.
    ExpiryBeforeDone,
    /// The consumer acknowledges a delivery whose handler failed, so the effect is lost.
    ConsumerAcksFailures,
    /// An outbox relay with `skips_aged` leaves out of its read a row older than an age,
    /// which is then never sent.
    RelaySkipsAged,
}

impl Behavior {
    pub const ALL: [Behavior; 5] = [
        Behavior::RelayGivesUp,
        Behavior::RelayUnconfirmed,
        Behavior::ExpiryBeforeDone,
        Behavior::ConsumerAcksFailures,
        Behavior::RelaySkipsAged,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Behavior::RelayGivesUp => "relay_gives_up",
            Behavior::RelayUnconfirmed => "relay_unconfirmed",
            Behavior::ExpiryBeforeDone => "expiry_before_done",
            Behavior::ConsumerAcksFailures => "consumer_acks_failures",
            Behavior::RelaySkipsAged => "relay_skips_aged",
        }
    }

    /// The traces the exception accepts.
    pub fn statement(self) -> &'static str {
        match self {
            Behavior::RelayGivesUp => {
                "the outbox relay gives up on a row once its retries fail, and never sends it again"
            }
            Behavior::RelayUnconfirmed => {
                "the outbox relay marks a row sent without the broker's confirmation, so a message the broker drops counts as sent"
            }
            Behavior::ExpiryBeforeDone => {
                "an expiry worker deletes a record not yet sent, projected or published"
            }
            Behavior::ConsumerAcksFailures => {
                "the consumer acknowledges a delivery whose handler failed, so the effect is never applied"
            }
            Behavior::RelaySkipsAged => {
                "the outbox relay leaves out of its read a row older than an age, and never sends it"
            }
        }
    }

    /// Whether the design has the behavior (whatever the hypotheses).
    pub fn in_design(self, d: &Protocol) -> bool {
        let has = |f: &dyn Fn(&Worker) -> bool| d.workers.iter().any(f);
        match self {
            Behavior::RelayGivesUp => {
                has(&|w| matches!(w, Worker::OutboxRelay { gives_up: true, .. }))
            }
            Behavior::RelayUnconfirmed => has(&|w| {
                matches!(
                    w,
                    Worker::OutboxRelay {
                        unconfirmed: true,
                        ..
                    }
                )
            }),
            Behavior::ExpiryBeforeDone => has(&|w| {
                matches!(
                    w,
                    Worker::OutboxCleanup {
                        require_sent: false
                    } | Worker::LogExpiry {
                        require_projected: false
                    } | Worker::HistoryExpiry {
                        require_published: false
                    } | Worker::JournalExpiry {
                        require_done: false
                    }
                )
            }),
            // The consumer may acknowledge failures without the hypothesis that it does
            // not, so the behavior exists wherever there is a consumer.
            Behavior::ConsumerAcksFailures => Component::Consumer.in_design(d),
            Behavior::RelaySkipsAged => has(&|w| {
                matches!(
                    w,
                    Worker::OutboxRelay {
                        skips_aged: true,
                        ..
                    }
                )
            }),
        }
    }
}

/// The behavior an exception names, as written. Only a behavior that loses work can be
/// excepted; any other name is kept so that validation can refuse it with its reason
/// (`refusal`), rather than fail to parse the problem.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum ExceptedBehavior {
    Loss(Behavior),
    Other(String),
}

impl From<String> for ExceptedBehavior {
    fn from(s: String) -> Self {
        Behavior::ALL
            .into_iter()
            .find(|b| b.key() == s)
            .map_or(ExceptedBehavior::Other(s), ExceptedBehavior::Loss)
    }
}

impl From<ExceptedBehavior> for String {
    fn from(b: ExceptedBehavior) -> String {
        b.key().to_string()
    }
}

impl From<Behavior> for ExceptedBehavior {
    fn from(b: Behavior) -> Self {
        ExceptedBehavior::Loss(b)
    }
}

impl ExceptedBehavior {
    pub fn loss(&self) -> Option<Behavior> {
        match self {
            ExceptedBehavior::Loss(b) => Some(*b),
            ExceptedBehavior::Other(_) => None,
        }
    }

    pub fn key(&self) -> &str {
        match self {
            ExceptedBehavior::Loss(b) => b.key(),
            ExceptedBehavior::Other(s) => s,
        }
    }

    pub fn statement(&self) -> &str {
        match self {
            ExceptedBehavior::Loss(b) => b.statement(),
            ExceptedBehavior::Other(_) => "not a behavior that loses work",
        }
    }

    /// Whether the design has the behavior; never for a name that is not a loss.
    pub fn in_design(&self, d: &Protocol) -> bool {
        self.loss().is_some_and(|b| b.in_design(d))
    }

    /// Why validation refuses the name, or `None` for a behavior that loses work.
    ///
    /// An exception accepts traces the system takes on purpose and documents, which lose
    /// work: Keel then checks the property without them, so a known loss hides no other
    /// cause. Setting aside a recovery mechanism instead (a retry, a redelivery, a
    /// deduplication, a relay, a hypothesis that excludes a failure) would remove the
    /// traces where it repairs or fails to repair, and hide what it leaves undone: that is
    /// no longer accepting a documented loss, it is changing the system.
    pub fn refusal(&self) -> Option<String> {
        let ExceptedBehavior::Other(name) = self else {
            return None;
        };
        let losses = Behavior::ALL
            .iter()
            .map(|b| b.key())
            .collect::<Vec<_>>()
            .join(", ");
        let what = if crate::hypotheses::Hypothesis::ALL
            .iter()
            .any(|h| h.key() == *name || h.key().starts_with(&format!("{name}(")))
        {
            format!(
                "'{name}' is a hypothesis, not a behavior that loses work: assert it in assumes (with its source) or cite what contradicts it in contradicted_by"
            )
        } else if Component::ALL.iter().any(|c| c.key() == name) {
            format!(
                "'{name}' is a component, a mechanism that does the work or recovers it, not a behavior that loses work"
            )
        } else {
            format!("'{name}' is not a behavior that loses work")
        };
        Some(format!(
            "{what}. An exception accepts only a documented loss ({losses}); setting aside a recovery mechanism (a retry, a redelivery, a deduplication, a relay) would hide the traces it leaves undone"
        ))
    }
}

/// Traces a property accepts, with what documents them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PropertyException {
    pub property: PropId,
    pub behavior: ExceptedBehavior,
    /// What the system does, in the words of its documentation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The documentation, code or issue that makes the behavior accepted. Without one, the
    /// exception is a premise without a source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<Evidence>,
}

impl PropertyException {
    /// Its name in reports, such as `LIV-01 except relay_gives_up`.
    pub fn name(&self) -> String {
        format!("{} except {}", self.property.code(), self.behavior.key())
    }
}

/// How a counterexample found without the behavior names it: the situation lasts until it
/// happens, as the exception describes it, with its first source.
pub fn until(x: &PropertyException) -> String {
    let what = x
        .description
        .clone()
        .unwrap_or_else(|| x.behavior.statement().to_string());
    match x.sources.first() {
        Some(e) => format!(
            "{}: {what} ({})",
            x.behavior.key(),
            crate::evidence::cite(e)
        ),
        None => format!("{}: {what} (no source)", x.behavior.key()),
    }
}

/// The exceptions of `p` that apply to property `id` in design `d`.
pub fn applied<'a>(p: &'a Problem, d: &Protocol, id: PropId) -> Vec<&'a PropertyException> {
    p.exceptions
        .iter()
        .filter(|x| x.property == id && x.behavior.in_design(d))
        .collect()
}
