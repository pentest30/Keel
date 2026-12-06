//! Per-run measurements and cross-repetition summaries.

use serde::Serialize;
use std::collections::BTreeMap;

/// Nearest-rank percentiles over completed observations. `n` is the sample size;
/// unfinished observations are counted separately, never silently dropped.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Percentiles {
    pub n: usize,
    pub p50: Option<f64>,
    pub p95: Option<f64>,
    pub p99: Option<f64>,
    pub max: Option<f64>,
}

impl Percentiles {
    pub fn from_samples(mut v: Vec<f64>) -> Percentiles {
        v.sort_by(|a, b| a.total_cmp(b));
        let n = v.len();
        let q = |p: f64| -> Option<f64> {
            if n == 0 {
                return None;
            }
            let rank = ((p * n as f64).ceil() as usize).clamp(1, n);
            Some(v[rank - 1])
        };
        Percentiles {
            n,
            p50: q(0.50),
            p95: q(0.95),
            p99: q(0.99),
            max: v.last().copied(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryStatus {
    /// Backlog returned to its pre-outage level while arrivals continued.
    Recovered,
    /// Backlog only cleared after arrivals stopped (non-draining under load).
    RecoveredAfterArrivalsStopped,
    /// Backlog had not cleared by the end of the simulation.
    NotRecovered,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Recovery {
    pub resource: String,
    pub start_s: f64,
    pub end_s: f64,
    pub accepted_during_outage: u64,
    pub backlog_at_start: u64,
    pub peak_backlog: u64,
    pub status: RecoveryStatus,
    /// Seconds from outage end until the backlog returned to its pre-outage level (+1).
    pub recovery_s: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Unfinished {
    pub unpublished: u64,
    pub unmaterialized: u64,
    pub unconsumed: u64,
    /// Accepted operations not fully converged at the end of the simulation.
    pub not_converged: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Sample {
    pub t_s: f64,
    pub publication_backlog: u64,
    pub materialization_backlog: u64,
    pub outstanding_gap: u64,
    pub storage_bytes: u64,
    pub accepted_total: u64,
    pub rejected_total: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Rejections {
    pub unavailable: u64,
    pub timeout: u64,
    pub storage_full: u64,
}

impl Rejections {
    pub fn total(&self) -> u64 {
        self.unavailable + self.timeout + self.storage_full
    }
}

/// One simulation run. Counts cover operations arriving after warmup unless noted.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RunMetrics {
    pub seed: u64,
    pub offered: u64,
    pub accepted: u64,
    pub rejected: Rejections,
    pub acceptance_rate: f64,
    pub accepted_throughput_per_s: f64,
    pub acceptance_latency_ms: Percentiles,
    pub convergence_latency_ms: Percentiles,
    pub publication_lag_ms: Percentiles,
    pub materialization_lag_ms: Percentiles,
    pub consistency_gap_ms: Percentiles,
    pub peak_publication_backlog: u64,
    pub peak_materialization_backlog: u64,
    pub peak_backlog: u64,
    pub avg_outstanding_gap_ops: f64,
    pub peak_storage_bytes: u64,
    pub avg_storage_bytes: f64,
    pub retries: u64,
    pub physical_publications: u64,
    pub duplicate_deliveries: u64,
    pub duplicate_effects: u64,
    pub stuck_events: u64,
    pub recoveries: Vec<Recovery>,
    pub unfinished: Unfinished,
    pub cost: f64,
    pub events_processed: u64,
    pub series: Vec<Sample>,
}

/// Scalar metrics usable as objectives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MetricId {
    AcceptanceRate,
    AcceptedThroughput,
    AcceptanceLatencyP50,
    AcceptanceLatencyP99,
    ConvergenceLatencyP50,
    ConvergenceLatencyP99,
    PublicationLagP99,
    MaterializationLagP99,
    ConsistencyGapP99,
    PeakBacklog,
    AvgOutstandingGap,
    PeakStorage,
    AvgStorage,
    RecoveryTime,
    Retries,
    DuplicateDeliveries,
    DuplicateEffects,
    Unfinished,
    Cost,
}

impl MetricId {
    pub const ALL: [MetricId; 19] = [
        MetricId::AcceptanceRate,
        MetricId::AcceptedThroughput,
        MetricId::AcceptanceLatencyP50,
        MetricId::AcceptanceLatencyP99,
        MetricId::ConvergenceLatencyP50,
        MetricId::ConvergenceLatencyP99,
        MetricId::PublicationLagP99,
        MetricId::MaterializationLagP99,
        MetricId::ConsistencyGapP99,
        MetricId::PeakBacklog,
        MetricId::AvgOutstandingGap,
        MetricId::PeakStorage,
        MetricId::AvgStorage,
        MetricId::RecoveryTime,
        MetricId::Retries,
        MetricId::DuplicateDeliveries,
        MetricId::DuplicateEffects,
        MetricId::Unfinished,
        MetricId::Cost,
    ];

    pub fn key(self) -> &'static str {
        match self {
            MetricId::AcceptanceRate => "acceptance_rate",
            MetricId::AcceptedThroughput => "accepted_throughput",
            MetricId::AcceptanceLatencyP50 => "acceptance_latency_p50",
            MetricId::AcceptanceLatencyP99 => "acceptance_latency_p99",
            MetricId::ConvergenceLatencyP50 => "convergence_latency_p50",
            MetricId::ConvergenceLatencyP99 => "convergence_latency_p99",
            MetricId::PublicationLagP99 => "publication_lag_p99",
            MetricId::MaterializationLagP99 => "materialization_lag_p99",
            MetricId::ConsistencyGapP99 => "consistency_gap_p99",
            MetricId::PeakBacklog => "peak_backlog",
            MetricId::AvgOutstandingGap => "avg_outstanding_gap",
            MetricId::PeakStorage => "peak_storage",
            MetricId::AvgStorage => "avg_storage",
            MetricId::RecoveryTime => "recovery_time",
            MetricId::Retries => "retries",
            MetricId::DuplicateDeliveries => "duplicate_deliveries",
            MetricId::DuplicateEffects => "duplicate_effects",
            MetricId::Unfinished => "unfinished",
            MetricId::Cost => "cost",
        }
    }

    pub fn unit(self) -> &'static str {
        match self {
            MetricId::AcceptanceRate => "fraction",
            MetricId::AcceptedThroughput => "ops/s",
            MetricId::AcceptanceLatencyP50
            | MetricId::AcceptanceLatencyP99
            | MetricId::ConvergenceLatencyP50
            | MetricId::ConvergenceLatencyP99
            | MetricId::PublicationLagP99
            | MetricId::MaterializationLagP99
            | MetricId::ConsistencyGapP99 => "ms",
            MetricId::PeakBacklog | MetricId::AvgOutstandingGap | MetricId::Unfinished => "ops",
            MetricId::PeakStorage | MetricId::AvgStorage => "bytes",
            MetricId::RecoveryTime => "s",
            MetricId::Retries | MetricId::DuplicateDeliveries | MetricId::DuplicateEffects => {
                "count"
            }
            MetricId::Cost => "cost units",
        }
    }

    pub fn parse(s: &str) -> Option<MetricId> {
        MetricId::ALL.into_iter().find(|m| m.key() == s)
    }

    /// Natural direction: true if larger is better.
    pub fn higher_is_better(self) -> bool {
        matches!(
            self,
            MetricId::AcceptanceRate | MetricId::AcceptedThroughput
        )
    }
}

/// A metric observation: a number, +infinity (e.g. a backlog that never drains), or
/// missing (not applicable or not observable), which must never be fabricated.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Obs {
    Value(f64),
    Infinite,
    Missing(String),
}

impl RunMetrics {
    pub fn observe(&self, m: MetricId) -> Obs {
        let opt = |v: Option<f64>, why: &str| match v {
            Some(x) => Obs::Value(x),
            None => Obs::Missing(why.into()),
        };
        match m {
            MetricId::AcceptanceRate => Obs::Value(self.acceptance_rate),
            MetricId::AcceptedThroughput => Obs::Value(self.accepted_throughput_per_s),
            MetricId::AcceptanceLatencyP50 => {
                opt(self.acceptance_latency_ms.p50, "no accepted operation")
            }
            MetricId::AcceptanceLatencyP99 => {
                opt(self.acceptance_latency_ms.p99, "no accepted operation")
            }
            MetricId::ConvergenceLatencyP50 => {
                opt(self.convergence_latency_ms.p50, "no converged operation")
            }
            MetricId::ConvergenceLatencyP99 => {
                opt(self.convergence_latency_ms.p99, "no converged operation")
            }
            MetricId::PublicationLagP99 => {
                opt(self.publication_lag_ms.p99, "no published operation")
            }
            MetricId::MaterializationLagP99 => {
                opt(self.materialization_lag_ms.p99, "no materialized operation")
            }
            MetricId::ConsistencyGapP99 => opt(
                self.consistency_gap_ms.p99,
                "no operation both published and materialized",
            ),
            MetricId::PeakBacklog => Obs::Value(self.peak_backlog as f64),
            MetricId::AvgOutstandingGap => Obs::Value(self.avg_outstanding_gap_ops),
            MetricId::PeakStorage => Obs::Value(self.peak_storage_bytes as f64),
            MetricId::AvgStorage => Obs::Value(self.avg_storage_bytes),
            MetricId::RecoveryTime => {
                if self.recoveries.is_empty() {
                    return Obs::Missing("the workload has no outage".into());
                }
                let mut worst: f64 = 0.0;
                for r in &self.recoveries {
                    match (r.status, r.recovery_s) {
                        (RecoveryStatus::Recovered, Some(s)) => worst = worst.max(s),
                        _ => return Obs::Infinite,
                    }
                }
                Obs::Value(worst)
            }
            MetricId::Retries => Obs::Value(self.retries as f64),
            MetricId::DuplicateDeliveries => Obs::Value(self.duplicate_deliveries as f64),
            MetricId::DuplicateEffects => Obs::Value(self.duplicate_effects as f64),
            MetricId::Unfinished => Obs::Value(self.unfinished.not_converged as f64),
            MetricId::Cost => Obs::Value(self.cost),
        }
    }
}

/// Aggregate of one metric over repetitions.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Stat {
    pub n: usize,
    pub mean: Option<f64>,
    pub std_dev: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// Repetitions where the metric was infinite (e.g. never recovered).
    pub infinite_runs: usize,
    /// Repetitions where the metric was missing, with the first reason.
    pub missing_runs: usize,
    pub missing_reason: Option<String>,
}

impl Stat {
    pub fn from_obs(obs: &[Obs]) -> Stat {
        let vals: Vec<f64> = obs
            .iter()
            .filter_map(|o| match o {
                Obs::Value(v) => Some(*v),
                _ => None,
            })
            .collect();
        let n = vals.len();
        let mean = (n > 0).then(|| vals.iter().sum::<f64>() / n as f64);
        let std_dev = (n > 1).then(|| {
            let m = mean.unwrap();
            (vals.iter().map(|v| (v - m).powi(2)).sum::<f64>() / (n as f64 - 1.0)).sqrt()
        });
        Stat {
            n,
            mean,
            std_dev,
            min: vals.iter().copied().reduce(f64::min),
            max: vals.iter().copied().reduce(f64::max),
            infinite_runs: obs.iter().filter(|o| matches!(o, Obs::Infinite)).count(),
            missing_runs: obs.iter().filter(|o| matches!(o, Obs::Missing(_))).count(),
            missing_reason: obs.iter().find_map(|o| match o {
                Obs::Missing(r) => Some(r.clone()),
                _ => None,
            }),
        }
    }

    /// Value used for comparison: infinite dominates, otherwise the mean.
    pub fn summary_obs(&self) -> Obs {
        if self.infinite_runs > 0 {
            Obs::Infinite
        } else if let Some(m) = self.mean {
            Obs::Value(m)
        } else {
            Obs::Missing(
                self.missing_reason
                    .clone()
                    .unwrap_or_else(|| "not observed".into()),
            )
        }
    }

    /// Standard error of the mean (0 for a single deterministic run).
    pub fn std_error(&self) -> f64 {
        match self.std_dev {
            Some(s) if self.n > 1 => s / (self.n as f64).sqrt(),
            _ => 0.0,
        }
    }
}

pub fn summarize(runs: &[RunMetrics]) -> BTreeMap<MetricId, Stat> {
    MetricId::ALL
        .into_iter()
        .map(|m| {
            let obs: Vec<Obs> = runs.iter().map(|r| r.observe(m)).collect();
            (m, Stat::from_obs(&obs))
        })
        .collect()
}
