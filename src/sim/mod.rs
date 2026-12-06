//! Trade-off simulation (FR-06): workload inputs, the discrete-event engine,
//! measurements, repetitions with common random numbers, and analytical checks.

pub mod config;
pub mod engine;
pub mod stats;

use crate::protocol::Protocol;
use config::{Arrival, Workload};
use engine::{Plan, simulate, stream_seed};
use serde::Serialize;
use stats::{MetricId, RunMetrics, Stat, summarize};
use std::collections::BTreeMap;

/// All repetitions of one design under one workload.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DesignSimulation {
    pub id: String,
    pub repetitions: usize,
    pub seeds: Vec<u64>,
    pub summary: BTreeMap<MetricId, Stat>,
    pub analytic: Option<AnalyticCheck>,
    /// Full metrics of every repetition (time series kept for the first only).
    pub runs: Vec<RunMetrics>,
}

/// Seed of repetition `r`; identical for every design (common random numbers).
pub fn repetition_seed(base: u64, r: u32) -> u64 {
    if r == 0 {
        base
    } else {
        stream_seed(base, 1000 + r as u64)
    }
}

pub fn simulate_design(p: &Protocol, w: &Workload) -> Result<DesignSimulation, String> {
    let plan = Plan::from_protocol(p)?;
    let seeds: Vec<u64> = (0..w.repetitions)
        .map(|r| repetition_seed(w.seed, r))
        .collect();
    let mut runs: Vec<RunMetrics> = seeds.iter().map(|&s| simulate(&plan, w, s)).collect();
    for r in runs.iter_mut().skip(1) {
        r.series.clear();
    }
    Ok(DesignSimulation {
        id: p.id.clone(),
        repetitions: runs.len(),
        seeds,
        summary: summarize(&runs),
        analytic: analytic_check(&plan, w, &runs[0]),
        runs,
    })
}

/// Closed-form expectation for a constant arrival rate and a single outage (spec FR-06):
/// backlog = lambda * d; clearance = backlog / (mu - lambda) if mu > lambda.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AnalyticCheck {
    pub resource: String,
    pub arrival_rate_per_s: f64,
    pub outage_s: f64,
    pub recovery_capacity_per_s: Option<f64>,
    pub expected_backlog: f64,
    /// None when mu <= lambda: the backlog cannot drain under continuing arrivals.
    pub expected_clearance_s: Option<f64>,
    pub simulated_backlog: u64,
    pub simulated_recovery_s: Option<f64>,
    pub assumptions: String,
}

fn analytic_check(plan: &Plan, w: &Workload, run: &RunMetrics) -> Option<AnalyticCheck> {
    let Arrival::Constant { rate_per_s: lambda } = w.arrival else {
        return None;
    };
    if !w.failures.journal_outages.is_empty() {
        return None;
    }
    let (resource, window) = match (
        w.failures.broker_outages.as_slice(),
        w.failures.db_outages.as_slice(),
    ) {
        ([o], []) => ("broker", o),
        ([], [o]) => ("database", o),
        _ => return None,
    };
    // Does the request path (up to and including the commit point) need the failed
    // resource? Then requests are refused during the outage and no backlog builds.
    let uses = |s: &crate::protocol::Step| match s {
        crate::protocol::Step::ReadCheck | crate::protocol::Step::DbCommit { .. } => "database",
        crate::protocol::Step::Journal { .. } => "journal",
        _ => "broker",
    };
    if plan.steps[..=plan.commit_ix]
        .iter()
        .any(|s| uses(s) == resource)
    {
        return None;
    }
    // Which recovery worker drains the backlog for this resource?
    let mu = match resource {
        "broker" if plan.relay || plan.journal_relay => w.relay.capacity_per_s,
        "broker" if plan.cdc => w.cdc.capacity_per_s,
        "database" if plan.projector || plan.journal_projector => w.projector.capacity_per_s,
        _ => return None,
    };
    let d = window.end_s - window.start_s;
    let backlog = lambda * d;
    let clearance = match mu {
        None => Some(0.0),
        Some(mu) if mu > lambda => Some(backlog / (mu - lambda)),
        Some(_) => None,
    };
    let rec = run.recoveries.first();
    Some(AnalyticCheck {
        resource: resource.into(),
        arrival_rate_per_s: lambda,
        outage_s: d,
        recovery_capacity_per_s: mu,
        expected_backlog: backlog,
        expected_clearance_s: clearance,
        simulated_backlog: rec.map_or(0, |r| r.peak_backlog),
        simulated_recovery_s: rec.and_then(|r| r.recovery_s),
        assumptions: "constant arrivals, empty initial backlog, no publication during the outage, \
                      sufficient acceptance capacity, no retries or start-up overhead"
            .into(),
    })
}
