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
}

impl Behavior {
    pub const ALL: [Behavior; 4] = [
        Behavior::RelayGivesUp,
        Behavior::RelayUnconfirmed,
        Behavior::ExpiryBeforeDone,
        Behavior::ConsumerAcksFailures,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Behavior::RelayGivesUp => "relay_gives_up",
            Behavior::RelayUnconfirmed => "relay_unconfirmed",
            Behavior::ExpiryBeforeDone => "expiry_before_done",
            Behavior::ConsumerAcksFailures => "consumer_acks_failures",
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
        }
    }
}

/// Traces a property accepts, with what documents them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PropertyException {
    pub property: PropId,
    pub behavior: Behavior,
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

/// The exceptions of `p` that apply to property `id` in design `d`.
pub fn applied<'a>(p: &'a Problem, d: &Protocol, id: PropId) -> Vec<&'a PropertyException> {
    p.exceptions
        .iter()
        .filter(|x| x.property == id && x.behavior.in_design(d))
        .collect()
}
