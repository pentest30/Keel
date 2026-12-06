//! Problem specification Q = (I, L, C, F, W, O), restricted to what the formal core needs in M1.
//!
//! Unknown capabilities stay `Unknown`: the engine never invents an infrastructure guarantee.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const PROBLEM_SCHEMA: &str = "keel.problem/0.1";

/// Where the authoritative business decision A(e) is committed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Authority {
    Database,
    Broker,
}

impl Authority {
    pub fn label(self) -> &'static str {
        match self {
            Authority::Database => "database",
            Authority::Broker => "broker / event store",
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
}

impl Capability {
    pub fn label(self) -> &'static str {
        match self {
            Capability::AtomicLocalTransaction => "atomic local transaction",
            Capability::DurableBrokerLog => "durable replayable broker log",
            Capability::ConditionalAppend => "conditional (expected-version) append",
            Capability::DurableStaging => "durable invisible staging",
            Capability::CommittedChangeHistory => "committed change history (CDC)",
            Capability::AtomicDeduplication => "atomic consumer deduplication",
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
}

/// The modeled business domain: concurrent commands drawing on one aggregate's capacity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Domain {
    /// Units available on the aggregate (e.g. stock).
    pub stock: u8,
    /// Units requested by each concurrent operation (1 to 3 operations).
    pub quantities: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct FailureModel {
    /// Application-process crashes per run (volatile state lost, durable state kept).
    pub max_crashes: u8,
    /// Clients may retry a failed/crashed request with the same operation id.
    pub client_retries: bool,
    /// Acknowledgements (broker -> relay, consumer -> broker) can be lost.
    pub lost_acks: bool,
    /// A local database transaction can roll back.
    pub db_rollback: bool,
    /// The broker can be temporarily unavailable to the request path.
    pub broker_unavailable: bool,
}

impl Default for FailureModel {
    fn default() -> Self {
        FailureModel {
            max_crashes: 1,
            client_retries: true,
            lost_acks: true,
            db_rollback: true,
            broker_unavailable: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Limits {
    /// State budget per candidate model.
    pub max_states: usize,
    /// Maximum request-path steps per synthesized candidate.
    pub max_steps: usize,
    /// Maximum candidates verified per synthesis run; beyond it the run is incomplete.
    pub max_candidates: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_states: 500_000,
            max_steps: 3,
            max_candidates: 20_000,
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
}

impl Problem {
    pub fn capability(&self, c: Capability) -> Tri {
        self.capabilities.get(&c).copied().unwrap_or_default()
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
        if self.domain.quantities.contains(&0) {
            errors.push("every requested quantity must be at least 1".into());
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
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}
