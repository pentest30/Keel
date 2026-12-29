//! Problem specification Q = (I, L, C, F, W, O), restricted to what the formal core needs in M1.
//!
//! Unknown capabilities stay `Unknown`: the engine never invents an infrastructure guarantee.

use crate::hypotheses::Hypothesis;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const PROBLEM_SCHEMA: &str = "keel.problem/0.1";

/// Where the authoritative business decision A(e) is committed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Authority {
    Database,
    Broker,
    /// An independent durable journal (event store) that is neither the database nor
    /// the broker; database effects and visible events are both derived from it.
    Journal,
}

impl Authority {
    pub const ALL: [Authority; 3] = [Authority::Database, Authority::Broker, Authority::Journal];

    pub fn label(self) -> &'static str {
        match self {
            Authority::Database => "database",
            Authority::Broker => "broker / event store",
            Authority::Journal => "independent journal",
        }
    }
}

/// Three-valued declaration of an infrastructure capability.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tri {
    Yes,
    No,
    #[default]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// Several local writes (and a guard) commit atomically in the database.
    AtomicLocalTransaction,
    /// The broker keeps a durable, replayable log and deduplicates appends by operation id.
    DurableBrokerLog,
    /// Append succeeds only if an expected version / invariant guard still holds.
    ConditionalAppend,
    /// The broker can durably hold a message invisible until it is released.
    DurableStaging,
    /// The database exposes retained, ordered committed change history (CDC).
    CommittedChangeHistory,
    /// The consumer records the operation id and the business effect atomically.
    AtomicDeduplication,
    /// An independent durable journal: appends are durable, deduplicated by operation id,
    /// ordered per aggregate, and support an expected-version guard.
    DurableJournal,
}

impl Capability {
    pub const ALL: [Capability; 7] = [
        Capability::AtomicLocalTransaction,
        Capability::DurableBrokerLog,
        Capability::ConditionalAppend,
        Capability::DurableStaging,
        Capability::CommittedChangeHistory,
        Capability::AtomicDeduplication,
        Capability::DurableJournal,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Capability::AtomicLocalTransaction => "atomic local transaction",
            Capability::DurableBrokerLog => "durable replayable broker log",
            Capability::ConditionalAppend => "conditional (expected-version) append",
            Capability::DurableStaging => "durable invisible staging",
            Capability::CommittedChangeHistory => "committed change history (CDC)",
            Capability::AtomicDeduplication => "atomic consumer deduplication",
            Capability::DurableJournal => "independent durable journal",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Requirements {
    /// INV-05: G(P(e) -> D(e)).
    pub db_first_visibility: bool,
    /// INV-04: G(N(e) <= 1).
    pub at_most_once_effect: bool,
    /// LIV-01: G(A(e) -> F P(e)).
    pub eventual_publication: bool,
    /// LIV-02 and INV-06: G(A(e) -> F D(e)) with a recoverable materialization gap.
    pub eventual_materialization: bool,
    /// LIV-03: G(A(e) -> F N(e) >= 1).
    pub eventual_consumer_effect: bool,
    /// INV-09: events of one aggregate become visible in the order their decisions were
    /// authorized. INV-10: no physical copy is applied after a later event of the same
    /// aggregate (re-sent copies included).
    #[serde(default)]
    pub per_key_order: bool,
    /// LIV-04: the newest event of each aggregate is eventually the last one applied, so
    /// an order-sensitive consumer converges even if it sees stale copies on the way.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub per_key_convergence: bool,
    /// INV-14: a message the broker confirmed stays held by the broker until a consumer
    /// takes it. Added after Brighter (validation/library/brighter), whose RabbitMQ
    /// messages are transient by default: a broker restart drops what the outbox already
    /// marked dispatched, and no other property of a publish-only model sees it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub broker_holds_confirmed: bool,
}

impl Requirements {
    /// Authorization order is recorded (and ordered workers are meaningful) when either
    /// per-aggregate requirement is set.
    pub fn tracks_order(&self) -> bool {
        self.per_key_order || self.per_key_convergence
    }
}

/// The modeled business domain: concurrent commands, each drawing on the capacity of
/// the aggregate it targets (the concurrency scope).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Domain {
    /// Units available on each aggregate (e.g. stock).
    pub stock: u8,
    /// When set, the initial stock is not a constant: it is any value from `stock` to
    /// `stock_max`, and every value is explored. A verdict that depends on the stock
    /// (a replayed debit refused below twice the amount, accepted above) then covers
    /// both regimes. At most 32 values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stock_max: Option<u8>,
    /// Units requested by each concurrent operation (1 to 3 operations).
    pub quantities: Vec<u8>,
    /// Aggregate key of each operation (0 to 2). Empty means every operation targets
    /// the same aggregate. Capacity checks and ordering apply per key.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<u8>,
}

impl Domain {
    pub fn key(&self, e: usize) -> u8 {
        self.keys.get(e).copied().unwrap_or(0)
    }

    /// The initial stocks to explore: `stock`, or `stock` to `stock_max`.
    pub fn stocks(&self) -> Vec<u8> {
        match self.stock_max {
            Some(max) if max > self.stock => (self.stock..=max).collect(),
            _ => vec![self.stock],
        }
    }

    /// The stock as the reports state it.
    pub fn stock_label(&self) -> String {
        match self.stock_max {
            Some(max) if max > self.stock => format!("any of {} to {}", self.stock, max),
            _ => self.stock.to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct FailureModel {
    /// Crashes per run (volatile state lost, durable state kept): of the application
    /// process, or of a relay or consumer between a send and its record.
    pub max_crashes: u8,
    /// Clients may retry a failed/crashed request with the same operation id.
    pub client_retries: bool,
    /// A send can succeed without its sender recording it, without any crash: the
    /// acknowledgement (broker -> relay, consumer -> broker) is lost, or the write that
    /// records the send fails. A crash between a send and its record does the same even
    /// with this off, within `max_crashes`.
    pub lost_acks: bool,
    /// A local database transaction can fail and roll back: the request's commit or its
    /// read, or a consumer's effect. A commit that swallows errors keeps the writes made
    /// before the failure; a consumer that acknowledges failures drops the delivery.
    pub db_rollback: bool,
    /// The broker can be temporarily unavailable: a call on the request path fails, a
    /// relay that gives up stops retrying a row, and a relay that does not wait for
    /// confirmation counts a dropped message as sent.
    pub broker_unavailable: bool,
    /// An independent journal can be temporarily unavailable to the request path.
    pub journal_unavailable: bool,
    /// A consumer dedup record can expire (retention lapses) while copies of its event
    /// can still be redelivered. Also on whenever the problem does not assume
    /// `consumer_dedup_kept` (see `Problem::dedup_expires`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dedup_expiry: bool,
    /// Broker and journal appends are deduplicated by operation id only within a window:
    /// a client retry that arrives after it is treated as a new append. Also on whenever
    /// the problem does not assume `append_dedup_unbounded` (see `Problem::append_window`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub append_dedup_window: bool,
}

impl Default for FailureModel {
    fn default() -> Self {
        FailureModel {
            max_crashes: 1,
            client_retries: true,
            lost_acks: true,
            db_rollback: true,
            broker_unavailable: true,
            journal_unavailable: true,
            dedup_expiry: false,
            append_dedup_window: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Limits {
    /// State budget per candidate model. The default finishes the graphs of the reference
    /// designs that decide a verdict (the largest it was chosen for has 1,163,725 states).
    pub max_states: usize,
    /// Maximum request-path steps per synthesized candidate.
    pub max_steps: usize,
    /// Maximum candidates verified per synthesis run; beyond it the run is incomplete.
    pub max_candidates: usize,
    /// Explore all operations together even when they fall into independent aggregate
    /// groups. By default each group is explored on its own and the results combined,
    /// which is exact for this model (see `verify::aggregate_groups`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub explore_product: bool,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_states: 1_200_000,
            max_steps: 3,
            max_candidates: 20_000,
            explore_product: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Problem {
    pub schema: String,
    pub name: String,
    pub allowed_authorities: Vec<Authority>,
    #[serde(default)]
    pub capabilities: BTreeMap<Capability, Tri>,
    pub requirements: Requirements,
    pub domain: Domain,
    #[serde(default)]
    pub failures: FailureModel,
    #[serde(default)]
    pub limits: Limits,
    /// Hypotheses the problem asserts. Each one excludes traces that the model holds
    /// otherwise (the worst case), or that Keel cannot model (UNKNOWN without it).
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub assumes: BTreeSet<Hypothesis>,
    /// What supports each fact of the problem. For a hypothesis (`assumes.<name>`), a
    /// source is what lets the main verdict rest on it (see `ablation::judge`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub evidence: crate::evidence::EvidenceMap,
    /// Hypotheses the sources contradict, with what contradicts each. A property that
    /// needs one is REJECTED; a contradicted hypothesis cannot be asserted.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub contradicted_by: BTreeMap<Hypothesis, Vec<crate::evidence::Evidence>>,
    /// Documented exceptions: traces a property accepts (`exceptions.rs`). Keel checks the
    /// property on the system without the behavior each one names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exceptions: Vec<crate::exceptions::PropertyException>,
    /// The behaviors the current exploration leaves out: set by `verify` while it checks
    /// the properties whose exceptions name them, empty otherwise.
    #[serde(skip)]
    pub excepted: BTreeSet<crate::exceptions::Behavior>,
}

impl Problem {
    pub fn capability(&self, c: Capability) -> Tri {
        self.capabilities.get(&c).copied().unwrap_or_default()
    }

    /// The problem asserts hypothesis `h`.
    pub fn assumes(&self, h: Hypothesis) -> bool {
        self.assumes.contains(&h)
    }

    /// The current exploration leaves behavior `b` out (a documented exception).
    pub fn excepts(&self, b: crate::exceptions::Behavior) -> bool {
        self.excepted.contains(&b)
    }

    /// Consumer dedup records can expire: declared as a failure, or not excluded.
    pub fn dedup_expires(&self) -> bool {
        self.failures.dedup_expiry || !self.assumes(Hypothesis::ConsumerDedupKept)
    }

    /// Appends are deduplicated only within a window: declared, or not excluded.
    pub fn append_window(&self) -> bool {
        self.failures.append_dedup_window || !self.assumes(Hypothesis::AppendDedupUnbounded)
    }

    /// Reports invalid input. Contradictory *requirements* are not an input error:
    /// they surface later as "no valid solution" with cited conflicts.
    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();
        if self.schema != PROBLEM_SCHEMA {
            errors.push(format!(
                "schema must be \"{PROBLEM_SCHEMA}\", found \"{}\"",
                self.schema
            ));
        }
        if self.allowed_authorities.is_empty() {
            errors.push("allowed_authorities must name at least one authority".into());
        }
        let n = self.domain.quantities.len();
        if !(1..=3).contains(&n) {
            errors.push(format!(
                "domain.quantities must describe 1 to 3 concurrent operations, found {n}"
            ));
        }
        if let Some(max) = self.domain.stock_max {
            if max < self.domain.stock {
                errors.push("domain.stock_max must be at least domain.stock".into());
            } else if max - self.domain.stock >= 32 {
                errors.push("domain.stock to domain.stock_max spans more than 32 values".into());
            }
        }
        if self.domain.quantities.contains(&0) {
            errors.push("every requested quantity must be at least 1".into());
        }
        if !self.domain.keys.is_empty() && self.domain.keys.len() != n {
            errors.push(format!(
                "domain.keys must give one aggregate key per operation ({n}), found {}",
                self.domain.keys.len()
            ));
        }
        if self.domain.keys.iter().any(|&k| k > 2) {
            errors.push("aggregate keys must be 0, 1 or 2".into());
        }
        if self.failures.max_crashes > 3 {
            errors.push("failures.max_crashes above 3 is outside the supported model scope".into());
        }
        if !(1..=4).contains(&self.limits.max_steps) {
            errors.push("limits.max_steps must be between 1 and 4".into());
        }
        if self.limits.max_states == 0 {
            errors.push("limits.max_states must be positive".into());
        }
        errors.extend(crate::evidence::check_problem(self));
        for (h, items) in &self.contradicted_by {
            let key = h.key();
            if self.assumes(*h) {
                errors.push(format!(
                    "contradicted_by: {key} is also asserted in assumes; a contradicted hypothesis cannot be asserted"
                ));
            }
            if self
                .evidence
                .get(&format!("assumes.{key}"))
                .is_some_and(|e| !e.is_empty())
            {
                errors.push(format!(
                    "contradicted_by: {key} also has a source in evidence['assumes.{key}']; keep the one the sources support"
                ));
            }
            if items.is_empty() {
                errors.push(format!(
                    "contradicted_by: {key} lists nothing that contradicts it"
                ));
            }
            for (i, e) in items.iter().enumerate() {
                if e.source.trim().is_empty() {
                    errors.push(format!("contradicted_by: {key}[{i}].source is empty"));
                }
            }
        }
        let mut seen = BTreeSet::new();
        for (i, x) in self.exceptions.iter().enumerate() {
            if let Some(why) = x.behavior.refusal() {
                errors.push(format!("exceptions[{i}] ({}): {why}", x.property.code()));
            }
            if !seen.insert((x.property.code(), x.behavior.key().to_string())) {
                errors.push(format!("exceptions[{i}]: {} is listed twice", x.name()));
            }
            for (k, e) in x.sources.iter().enumerate() {
                if e.source.trim().is_empty() {
                    errors.push(format!("exceptions[{i}].sources[{k}].source is empty"));
                }
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}
