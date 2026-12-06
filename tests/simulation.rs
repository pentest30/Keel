//! M4: simulation, analytical benchmark, reproducibility and Pareto comparison.

use keel::catalog::{self, event_first_problem};
use keel::compare::{ComparisonRequest, compare};
use keel::pareto::{Cmp, Direction, Objective, compare_stat, dominates, pareto, rank};
use keel::sim::config::{
    Arrival, Workload, order_confirmation, outage_benchmark, saturated_benchmark,
};
use keel::sim::simulate_design;
use keel::sim::stats::{MetricId, Obs, Percentiles, RecoveryStatus, Stat};
use std::collections::BTreeMap;

fn sim(id: &str, w: &Workload) -> keel::sim::DesignSimulation {
    simulate_design(&catalog::get(id).unwrap(), w).unwrap()
}

/// AC-10: outbox accumulates lambda*d = 30,000 events during the 60 s outage and drains
/// them in backlog/(mu - lambda) = 100 s while arrivals continue.
#[test]
fn ac10_outbox_matches_the_analytical_benchmark() {
    let d = sim("outbox", &outage_benchmark());
    let run = &d.runs[0];
    assert_eq!(run.offered, 150_000);
    assert_eq!(run.accepted, 150_000);
    let rec = &run.recoveries[0];
    assert_eq!(rec.accepted_during_outage, 30_000);
    assert!(
        (30_000..=30_001).contains(&rec.peak_backlog),
        "{}",
        rec.peak_backlog
    ); // +1 in flight
    assert_eq!(rec.status, RecoveryStatus::Recovered);
    let drain = rec.recovery_s.unwrap();
    assert!((drain - 100.0).abs() < 0.01, "drained in {drain} s");

    let a = d.analytic.as_ref().unwrap();
    assert_eq!(a.expected_backlog, 30_000.0);
    assert_eq!(a.expected_clearance_s, Some(100.0));
    assert_eq!(run.unfinished.not_converged, 0);
}

/// AC-10: broker-first without an alternative buffer accepts zero operations during the outage.
#[test]
fn ac10_broker_first_accepts_nothing_during_outage() {
    let run = &sim("listen-to-yourself", &outage_benchmark()).runs[0];
    assert_eq!(run.recoveries[0].accepted_during_outage, 0);
    assert_eq!(run.rejected.unavailable, 30_000);
    assert_eq!(run.accepted, 120_000);
}

/// AC-11: arrival rate >= recovery capacity -> non-draining under continuing arrivals.
#[test]
fn ac11_non_draining_backlog_is_reported() {
    for rate in [800.0, 900.0] {
        let mut w = saturated_benchmark();
        w.arrival = Arrival::Constant { rate_per_s: rate };
        let d = sim("outbox", &w);
        let rec = &d.runs[0].recoveries[0];
        assert_ne!(rec.status, RecoveryStatus::Recovered, "rate {rate}");
        assert_eq!(d.analytic.as_ref().unwrap().expected_clearance_s, None);
        assert_eq!(d.runs[0].observe(MetricId::RecoveryTime), Obs::Infinite);
    }
}

/// AC-14: same seed, schedule and configuration give identical outputs; another seed differs.
#[test]
fn ac14_deterministic_with_seed() {
    let w = order_confirmation();
    assert_eq!(sim("outbox", &w), sim("outbox", &w));
    let mut other = w.clone();
    other.seed += 1;
    assert_ne!(
        sim("outbox", &w).runs[0].offered,
        sim("outbox", &other).runs[0].offered
    );
}

/// AC-14: an exported comparison re-imported into the same engine reproduces exactly.
#[test]
fn ac14_exported_json_reproduces_the_run() {
    let req = ComparisonRequest {
        problem: event_first_problem(),
        workload: order_confirmation(),
        objectives: vec![],
        weights: vec![("acceptance_rate".into(), 2.0), ("cost".into(), 1.0)],
        workload_sensitivity: false,
        extra_protocols: vec![],
    };
    let first = serde_json::to_string(&compare(&req).unwrap()).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&first).unwrap();
    let req2: ComparisonRequest = serde_json::from_value(parsed["request"].clone()).unwrap();
    assert_eq!(req2, req);
    let second = serde_json::to_value(compare(&req2).unwrap()).unwrap();
    assert_eq!(second, parsed);
}

/// Common random numbers: every design sees the same arrivals for a repetition.
#[test]
fn designs_share_the_arrival_sequence() {
    let w = order_confirmation();
    let a = sim("outbox", &w);
    let b = sim("listen-to-yourself", &w);
    for (x, y) in a.runs.iter().zip(&b.runs) {
        assert_eq!(x.offered, y.offered);
    }
    assert_eq!(a.seeds, b.seeds);
    assert_eq!(a.repetitions, 5);
}

/// AC-06 quantitatively: lost ACKs cause duplicate deliveries; only dedup keeps effects at one.
#[test]
fn duplicate_effects_need_dedup() {
    let w = order_confirmation();
    let with = &sim("outbox", &w).runs[0];
    let without = &sim("outbox-no-dedup", &w).runs[0];
    assert!(with.duplicate_deliveries > 0 && with.retries > 0);
    assert_eq!(with.duplicate_effects, 0);
    assert!(without.duplicate_effects > 0);
}

#[test]
fn unfinished_operations_are_counted_not_dropped() {
    let mut w = outage_benchmark();
    // An outage at the end of the arrival window leaves a backlog that cannot clear.
    w.failures.broker_outages[0] = keel::sim::config::Window {
        start_s: 250.0,
        end_s: 300.0,
    };
    w.drain_s = 1.0;
    let run = &sim("outbox", &w).runs[0];
    assert!(run.unfinished.not_converged > 0);
    assert_eq!(
        run.convergence_latency_ms.n as u64 + run.unfinished.not_converged,
        run.accepted
    );
}

#[test]
fn finite_storage_applies_backpressure() {
    let mut w = outage_benchmark();
    w.storage_capacity_bytes = Some(640 * 1000); // 1,000 outbox rows
    let run = &sim("outbox", &w).runs[0];
    assert!(run.rejected.storage_full > 0);
    assert!(run.peak_storage_bytes <= 640 * 1000);
}

#[test]
fn hundred_thousand_requests_within_budget() {
    // NFR-04: a deterministic 100,000-request simulation within 10 s.
    let mut w = outage_benchmark();
    w.duration_s = 200.0; // 500/s * 200 s = 100,000 requests
    let t = std::time::Instant::now();
    let run = &sim("commit-gated", &w).runs[0];
    assert_eq!(run.offered, 100_000);
    assert!(t.elapsed().as_secs_f64() < 10.0);
}

#[test]
fn workload_validation_reports_bad_inputs() {
    let mut w = outage_benchmark();
    w.arrival = Arrival::Poisson {
        rate_per_s: f64::NAN,
    };
    w.failures.relay_ack_loss_probability = 1.5;
    w.warmup_s = 1000.0;
    w.repetitions = 0;
    let e = w.validate().unwrap_err();
    assert!(e.len() >= 4, "{e:?}");
}

#[test]
fn percentiles_use_nearest_rank() {
    let p = Percentiles::from_samples((1..=100).map(f64::from).collect());
    assert_eq!(
        (p.p50, p.p95, p.p99, p.max),
        (Some(50.0), Some(95.0), Some(99.0), Some(100.0))
    );
    assert_eq!(Percentiles::from_samples(vec![]).p50, None);
}

// ------------------------------------------------------------------ Pareto (FR-07)

fn stat(values: &[f64]) -> Stat {
    Stat::from_obs(&values.iter().map(|v| Obs::Value(*v)).collect::<Vec<_>>())
}

fn summary(pairs: &[(MetricId, Stat)]) -> BTreeMap<MetricId, Stat> {
    pairs.iter().cloned().collect()
}

/// AC-15: X worse than Y on every objective is excluded from the frontier, but kept.
#[test]
fn ac15_dominated_design_is_excluded_but_inspectable() {
    let objs = [
        Objective::natural(MetricId::Cost),
        Objective::natural(MetricId::AcceptanceRate),
    ];
    let x = summary(&[
        (MetricId::Cost, stat(&[2.0])),
        (MetricId::AcceptanceRate, stat(&[0.8])),
    ]);
    let y = summary(&[
        (MetricId::Cost, stat(&[1.0])),
        (MetricId::AcceptanceRate, stat(&[0.9])),
    ]);
    let r = pareto(&vec![("x", &x), ("y", &y)], &objs);
    assert_eq!(r.frontier, vec!["y"]);
    assert_eq!(r.dominated[0].id, "x");
    assert_eq!(r.dominated[0].dominated_by, vec!["y"]);
}

#[test]
fn missing_metric_is_never_fabricated() {
    let objs = [
        Objective::natural(MetricId::Cost),
        Objective::natural(MetricId::RecoveryTime),
    ];
    let missing = Stat::from_obs(&[Obs::Missing("no outage".into())]);
    let x = summary(&[
        (MetricId::Cost, stat(&[2.0])),
        (MetricId::RecoveryTime, missing),
    ]);
    let y = summary(&[
        (MetricId::Cost, stat(&[1.0])),
        (MetricId::RecoveryTime, stat(&[5.0])),
    ]);
    assert!(!dominates(&y, &x, &objs));
    let r = pareto(&vec![("x", &x), ("y", &y)], &objs);
    assert_eq!(r.frontier.len(), 2);
    assert_eq!(r.incomparable.len(), 1);
    let rk = rank(
        &vec![("x", &x), ("y", &y)],
        &objs,
        &[(MetricId::Cost, 1.0), (MetricId::RecoveryTime, 1.0)],
    );
    let xs = rk.scores.iter().find(|s| s.id == "x").unwrap();
    assert!(xs.score.is_none() && xs.excluded_reason.is_some());
}

#[test]
fn differences_within_noise_are_ties() {
    let a = stat(&[10.0, 12.0, 8.0, 11.0, 9.0]);
    let b = stat(&[10.5, 12.5, 8.5, 11.5, 9.5]);
    assert_eq!(compare_stat(&a, &b, Direction::Minimize), Cmp::Tie);
    let c = stat(&[20.0, 20.1, 19.9, 20.0, 20.0]);
    assert_eq!(compare_stat(&a, &c, Direction::Minimize), Cmp::Better);
}

#[test]
fn infinite_recovery_is_worst() {
    let inf = Stat::from_obs(&[Obs::Infinite]);
    assert_eq!(
        compare_stat(&stat(&[500.0]), &inf, Direction::Minimize),
        Cmp::Better
    );
}

/// End-to-end decision on the stochastic workload: only verified designs are compared,
/// dominated ones stay inspectable, and the trade-off between accepting during broker
/// outages and convergence latency is on the frontier.
#[test]
fn comparison_end_to_end() {
    let req = ComparisonRequest {
        problem: event_first_problem(),
        workload: order_confirmation(),
        objectives: vec![],
        weights: vec![],
        workload_sensitivity: true,
        extra_protocols: vec!["dual-write-db-first".into()],
    };
    let r = compare(&req).unwrap();
    assert!(
        r.skipped
            .iter()
            .any(|s| s.id == "dual-write-db-first" && s.reason.starts_with("REJECTED"))
    );
    let labels: Vec<&str> = r.designs.iter().map(|d| d.label.as_str()).collect();
    assert!(labels.iter().any(|l| l.contains("Outbox")));
    assert!(labels.iter().any(|l| l.contains("Listen to Yourself")));
    let frontier_labels: Vec<&str> = r
        .designs
        .iter()
        .filter(|d| r.pareto.frontier.contains(&d.id))
        .map(|d| d.label.as_str())
        .collect();
    assert!(
        frontier_labels.iter().any(|l| l.contains("Outbox")),
        "{frontier_labels:?}"
    );
    assert!(
        frontier_labels
            .iter()
            .any(|l| l.contains("Listen to Yourself")),
        "{frontier_labels:?}"
    );
    assert_eq!(
        r.pareto.frontier.len() + r.pareto.dominated.len(),
        r.designs.len()
    );
    assert!(!r.workload_sensitivity.is_empty());
}
