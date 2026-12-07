//! Workload and infrastructure inputs for the trade-off simulator (FR-06).
//! Field names carry their units; every numeric input is validated as finite.

use serde::{Deserialize, Serialize};

pub const WORKLOAD_SCHEMA: &str = "keel.workload/0.1";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Arrival {
    /// Evenly spaced requests.
    Constant { rate_per_s: f64 },
    /// Poisson process (exponential inter-arrival times).
    Poisson { rate_per_s: f64 },
}

impl Arrival {
    pub fn rate_per_s(&self) -> f64 {
        match *self {
            Arrival::Constant { rate_per_s } | Arrival::Poisson { rate_per_s } => rate_per_s,
        }
    }
    pub fn scaled(&self, f: f64) -> Arrival {
        match *self {
            Arrival::Constant { rate_per_s } => Arrival::Constant {
                rate_per_s: rate_per_s * f,
            },
            Arrival::Poisson { rate_per_s } => Arrival::Poisson {
                rate_per_s: rate_per_s * f,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceDistribution {
    /// Service time = 1 / capacity.
    Deterministic,
    /// Exponential service time with mean 1 / capacity.
    Exponential,
}

/// A processing station: a FIFO single server plus a fixed delay.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Station {
    /// Operations per second; `null` means unlimited (zero service time).
    pub capacity_per_s: Option<f64>,
    /// Fixed delay added after service (network, persistence or polling lag).
    pub latency_ms: f64,
}

impl Station {
    pub fn new(capacity_per_s: Option<f64>, latency_ms: f64) -> Station {
        Station {
            capacity_per_s,
            latency_ms,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Window {
    pub start_s: f64,
    pub end_s: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SimFailures {
    pub broker_outages: Vec<Window>,
    pub db_outages: Vec<Window>,
    /// Outages of an independent journal (only designs that use one are affected).
    #[serde(default)]
    pub journal_outages: Vec<Window>,
    /// Probability that a relay publish is accepted but its ACK is lost (retry + duplicate).
    pub relay_ack_loss_probability: f64,
    /// Probability that a consumer ACK is lost (redelivery).
    pub consumer_ack_loss_probability: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetryPolicy {
    pub backoff_ms: f64,
    pub max_retries: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sizes {
    pub payload_bytes: u64,
    pub metadata_bytes: u64,
}

/// User-defined cost units; the engine only multiplies and adds them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Costs {
    pub unit: String,
    pub per_db_op: f64,
    pub per_broker_op: f64,
    pub per_worker_op: f64,
    pub per_consumer_op: f64,
    pub per_gb_hour_storage: f64,
    /// Per append to an independent journal.
    #[serde(default = "default_journal_op_cost")]
    pub per_journal_op: f64,
}

fn one() -> u32 {
    1
}

fn is_one(n: &u32) -> bool {
    *n == 1
}

fn default_journal_op_cost() -> f64 {
    1e-6
}

fn default_journal_station() -> Station {
    Station::new(Some(2000.0), 2.0)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workload {
    pub schema: String,
    pub name: String,
    pub arrival: Arrival,
    /// Arrivals are generated in [0, duration_s).
    pub duration_s: f64,
    /// Operations arriving before warmup_s are processed but excluded from statistics.
    pub warmup_s: f64,
    /// Processing continues for drain_s after arrivals stop; then unfinished work is counted.
    pub drain_s: f64,
    pub sample_interval_ms: f64,
    pub service_times: ServiceDistribution,
    /// Request-path database (local transactions and reads).
    pub db: Station,
    /// Request-path broker (append, publish, stage, release).
    pub broker: Station,
    /// Outbox relay (latency = polling lag).
    pub relay: Station,
    /// CDC reader + reconstruction (latency = log-tailing lag).
    pub cdc: Station,
    /// Projector into the database (from the broker log or from a journal).
    pub projector: Station,
    /// Request-path independent journal (append).
    #[serde(default = "default_journal_station")]
    pub journal: Station,
    /// Resolver scan period for staged events.
    pub resolver_interval_ms: f64,
    pub consumer: Station,
    /// Requests not started within this time of arrival time out.
    pub request_timeout_ms: Option<f64>,
    pub failures: SimFailures,
    pub retry: RetryPolicy,
    pub sizes: Sizes,
    /// Total durable bytes (outbox, history, staging, log) before requests are refused.
    pub storage_capacity_bytes: Option<u64>,
    /// Number of aggregates the operations are spread over, uniformly at random. Ordered
    /// workers and resolvers only hold back operations on the same aggregate; 1 treats
    /// all operations as one aggregate (the most conservative ordering delay).
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub aggregates: u32,
    pub costs: Costs,
    pub seed: u64,
    pub repetitions: u32,
}

impl Workload {
    pub fn end_s(&self) -> f64 {
        self.duration_s + self.drain_s
    }

    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut e = Vec::new();
        if self.schema != WORKLOAD_SCHEMA {
            e.push(format!("schema must be \"{WORKLOAD_SCHEMA}\""));
        }
        fn check(e: &mut Vec<String>, name: &str, v: f64, min_exclusive: bool) {
            if !v.is_finite() || v < 0.0 || (min_exclusive && v == 0.0) {
                e.push(format!(
                    "{name} must be a finite number {} 0 (got {v})",
                    if min_exclusive { ">" } else { ">=" }
                ));
            }
        }
        let mut num =
            |name: &str, v: f64, min_exclusive: bool| check(&mut e, name, v, min_exclusive);
        num("arrival.rate_per_s", self.arrival.rate_per_s(), true);
        num("duration_s", self.duration_s, true);
        num("warmup_s", self.warmup_s, false);
        num("drain_s", self.drain_s, false);
        num("sample_interval_ms", self.sample_interval_ms, true);
        num("resolver_interval_ms", self.resolver_interval_ms, true);
        num("retry.backoff_ms", self.retry.backoff_ms, false);
        for (name, s) in [
            ("db", &self.db),
            ("broker", &self.broker),
            ("relay", &self.relay),
            ("cdc", &self.cdc),
            ("projector", &self.projector),
            ("journal", &self.journal),
            ("consumer", &self.consumer),
        ] {
            if let Some(c) = s.capacity_per_s {
                num(&format!("{name}.capacity_per_s"), c, true);
            }
            num(&format!("{name}.latency_ms"), s.latency_ms, false);
        }
        if let Some(t) = self.request_timeout_ms {
            num("request_timeout_ms", t, true);
        }
        let mut probability_errors = Vec::new();
        for (name, p) in [
            (
                "failures.relay_ack_loss_probability",
                self.failures.relay_ack_loss_probability,
            ),
            (
                "failures.consumer_ack_loss_probability",
                self.failures.consumer_ack_loss_probability,
            ),
        ] {
            if !(0.0..1.0).contains(&p) {
                probability_errors.push(format!("{name} must be in [0, 1) (got {p})"));
            }
        }
        for c in [
            self.costs.per_db_op,
            self.costs.per_broker_op,
            self.costs.per_worker_op,
            self.costs.per_consumer_op,
            self.costs.per_gb_hour_storage,
            self.costs.per_journal_op,
        ] {
            num("costs.*", c, false);
        }
        e.extend(probability_errors);
        if self.warmup_s >= self.duration_s {
            e.push("warmup_s must be shorter than duration_s".into());
        }
        for (kind, ws) in [
            ("broker", &self.failures.broker_outages),
            ("db", &self.failures.db_outages),
            ("journal", &self.failures.journal_outages),
        ] {
            let mut last_end = f64::NEG_INFINITY;
            for w in ws {
                if !(w.start_s.is_finite()
                    && w.end_s.is_finite()
                    && 0.0 <= w.start_s
                    && w.start_s < w.end_s)
                {
                    e.push(format!(
                        "{kind} outage [{}, {}) is not a valid window",
                        w.start_s, w.end_s
                    ));
                } else if w.start_s < last_end {
                    e.push(format!("{kind} outages must be sorted and non-overlapping"));
                }
                last_end = w.end_s;
            }
        }
        if !(1..=1_000_000).contains(&self.aggregates) {
            e.push(format!(
                "aggregates must be between 1 and 1000000 (got {})",
                self.aggregates
            ));
        }
        if !(1..=100).contains(&self.repetitions) {
            e.push("repetitions must be between 1 and 100".into());
        }
        let n = self.arrival.rate_per_s() * self.duration_s;
        if n > 5_000_000.0 {
            e.push(format!(
                "about {n:.0} requests exceeds the 5,000,000 request budget"
            ));
        }
        if e.is_empty() { Ok(()) } else { Err(e) }
    }
}

fn default_costs() -> Costs {
    Costs {
        unit: "cost units".into(),
        per_db_op: 1.0e-6,
        per_broker_op: 1.0e-6,
        per_worker_op: 0.5e-6,
        per_consumer_op: 1.0e-6,
        per_gb_hour_storage: 0.01,
        per_journal_op: 1.0e-6,
    }
}

/// AC-10: 500 req/s, 60 s broker outage, 800/s recovery capacity, everything else ideal.
pub fn outage_benchmark() -> Workload {
    Workload {
        schema: WORKLOAD_SCHEMA.into(),
        name: "Analytical outage benchmark (AC-10)".into(),
        arrival: Arrival::Constant { rate_per_s: 500.0 },
        duration_s: 300.0,
        warmup_s: 0.0,
        drain_s: 120.0,
        sample_interval_ms: 1000.0,
        service_times: ServiceDistribution::Deterministic,
        db: Station::new(None, 0.0),
        broker: Station::new(None, 0.0),
        relay: Station::new(Some(800.0), 0.0),
        cdc: Station::new(Some(800.0), 0.0),
        projector: Station::new(Some(800.0), 0.0),
        journal: Station::new(None, 0.0),
        resolver_interval_ms: 100.0,
        consumer: Station::new(None, 0.0),
        request_timeout_ms: None,
        failures: SimFailures {
            broker_outages: vec![Window {
                start_s: 60.0,
                end_s: 120.0,
            }],
            db_outages: vec![],
            journal_outages: vec![],
            relay_ack_loss_probability: 0.0,
            consumer_ack_loss_probability: 0.0,
        },
        retry: RetryPolicy {
            backoff_ms: 100.0,
            max_retries: 10,
        },
        sizes: Sizes {
            payload_bytes: 512,
            metadata_bytes: 128,
        },
        storage_capacity_bytes: None,
        aggregates: 1,
        costs: default_costs(),
        seed: 1,
        repetitions: 1,
    }
}

/// AC-11: as the benchmark, but arrivals equal the recovery capacity.
pub fn saturated_benchmark() -> Workload {
    let mut w = outage_benchmark();
    w.name = "Saturated recovery (AC-11): arrival rate = recovery capacity".into();
    w.arrival = Arrival::Constant { rate_per_s: 800.0 };
    w
}

/// A stochastic, more realistic order-confirmation workload.
pub fn order_confirmation() -> Workload {
    Workload {
        schema: WORKLOAD_SCHEMA.into(),
        name: "Order confirmation (stochastic)".into(),
        arrival: Arrival::Poisson { rate_per_s: 200.0 },
        duration_s: 120.0,
        warmup_s: 10.0,
        drain_s: 60.0,
        sample_interval_ms: 1000.0,
        service_times: ServiceDistribution::Exponential,
        db: Station::new(Some(2000.0), 2.0),
        broker: Station::new(Some(5000.0), 3.0),
        relay: Station::new(Some(1000.0), 50.0),
        cdc: Station::new(Some(1000.0), 200.0),
        projector: Station::new(Some(1000.0), 5.0),
        journal: Station::new(Some(2000.0), 2.0),
        resolver_interval_ms: 500.0,
        consumer: Station::new(Some(1000.0), 2.0),
        request_timeout_ms: Some(2000.0),
        failures: SimFailures {
            broker_outages: vec![Window {
                start_s: 40.0,
                end_s: 55.0,
            }],
            db_outages: vec![],
            journal_outages: vec![],
            relay_ack_loss_probability: 0.01,
            consumer_ack_loss_probability: 0.01,
        },
        retry: RetryPolicy {
            backoff_ms: 200.0,
            max_retries: 20,
        },
        sizes: Sizes {
            payload_bytes: 1024,
            metadata_bytes: 256,
        },
        storage_capacity_bytes: Some(1_000_000_000),
        aggregates: 1000,
        costs: default_costs(),
        seed: 42,
        repetitions: 5,
    }
}

pub fn preset(name: &str) -> Option<Workload> {
    match name {
        "outage-benchmark" => Some(outage_benchmark()),
        "saturated" => Some(saturated_benchmark()),
        "order-confirmation" => Some(order_confirmation()),
        _ => None,
    }
}

pub const PRESETS: [&str; 3] = ["outage-benchmark", "saturated", "order-confirmation"];
