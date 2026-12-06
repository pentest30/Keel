//! Decision comparison: simulate the admissible designs under one common workload and
//! compare them (FR-06, FR-07). Only VERIFIED designs are simulated and ranked;
//! conditional, inconclusive and rejected designs are listed separately.

use crate::ENGINE_VERSION;
use crate::catalog;
use crate::control::Control;
use crate::engine::{Outcome, SynthesisReport, synthesize};
use crate::pareto::{
    Objective, ParetoResult, PrioritySensitivity, Ranking, Summaries, default_objectives, pareto,
    parse_objectives, priority_sensitivity, rank,
};
use crate::protocol::{Protocol, Step, Worker};
use crate::recognize::recognize;
use crate::sim::config::{Window, Workload};
use crate::sim::stats::MetricId;
use crate::sim::{DesignSimulation, simulate_design};
use crate::spec::Problem;
use crate::synthesis::{candidate_id, worker_rank};
use crate::verify::{Verdict, verify};
use serde::{Deserialize, Serialize};

/// Everything needed to reproduce a comparison.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonRequest {
    pub problem: Problem,
    pub workload: Workload,
    /// `metric[:min|:max]`; empty = default objectives.
    #[serde(default)]
    pub objectives: Vec<String>,
    /// Optional priorities `(metric, weight)` for a weighted ranking of the frontier.
    #[serde(default)]
    pub weights: Vec<(String, f64)>,
    #[serde(default)]
    pub workload_sensitivity: bool,
    /// Catalog protocol ids to include (they must still verify).
    #[serde(default)]
    pub extra_protocols: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ComparisonDesign {
    pub id: String,
    pub role: String,
    pub label: String,
    pub tactics: Vec<String>,
    pub signature: String,
    pub simulation: DesignSimulation,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Skipped {
    pub id: String,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct WorkloadVariant {
    pub variant: String,
    pub frontier: Vec<String>,
    pub equal_weight_winners: Vec<String>,
    pub frontier_changed: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ComparisonReport {
    pub engine_version: String,
    pub request: ComparisonRequest,
    pub synthesis_outcome: Outcome,
    pub designs: Vec<ComparisonDesign>,
    pub skipped: Vec<Skipped>,
    pub pareto: ParetoResult,
    pub ranking: Option<Ranking>,
    pub priority_sensitivity: Vec<PrioritySensitivity>,
    pub workload_sensitivity: Vec<WorkloadVariant>,
}

/// Adds the safe retention worker for every durable record the design writes.
fn retention_variant(p: &Protocol) -> Option<Protocol> {
    let mut v = p.clone();
    let writes = |pred: fn(&Step) -> bool| p.steps.iter().any(pred);
    let mut add = |w: Worker| {
        if !v.workers.contains(&w) {
            v.workers.push(w);
        }
    };
    if writes(|s| matches!(s, Step::DbCommit { outbox: true, .. })) {
        add(Worker::OutboxCleanup { require_sent: true });
    }
    if writes(|s| matches!(s, Step::DbCommit { history: true, .. })) {
        add(Worker::HistoryExpiry {
            require_published: true,
        });
    }
    if writes(|s| matches!(s, Step::Append { .. })) {
        add(Worker::LogExpiry {
            require_projected: true,
        });
    }
    if v.workers.len() == p.workers.len() {
        return None;
    }
    v.workers.sort_by_key(worker_rank);
    v.id = candidate_id(v.authority, &v.steps, &v.workers, v.dedup);
    Some(v)
}

pub fn compare(req: &ComparisonRequest) -> Result<ComparisonReport, Vec<String>> {
    validate_request(req)?;
    let syn = synthesize(&req.problem);
    compare_designs(req, &syn, &Control::default())
}

/// Validated objectives and priority weights of a request.
pub type Validated = (Vec<Objective>, Vec<(MetricId, f64)>);

pub fn validate_request(req: &ComparisonRequest) -> Result<Validated, Vec<String>> {
    let mut errors = Vec::new();
    if let Err(e) = req.problem.validate() {
        errors.extend(e);
    }
    if let Err(e) = req.workload.validate() {
        errors.extend(e);
    }
    let objectives: Vec<Objective> = if req.objectives.is_empty() {
        default_objectives()
    } else {
        match parse_objectives(&req.objectives.join(",")) {
            Ok(o) => o,
            Err(e) => {
                errors.push(e);
                Vec::new()
            }
        }
    };
    let mut weights = Vec::new();
    for (m, w) in &req.weights {
        match MetricId::parse(m) {
            Some(id) if w.is_finite() && *w >= 0.0 => {
                if !objectives.iter().any(|o| o.metric == id) {
                    errors.push(format!(
                        "weight on '{m}', which is not a selected objective"
                    ));
                }
                weights.push((id, *w));
            }
            Some(_) => errors.push(format!("weight for '{m}' must be a finite number >= 0")),
            None => errors.push(format!("unknown metric '{m}' in weights")),
        }
    }
    if !weights.is_empty() && weights.iter().all(|(_, w)| *w == 0.0) {
        errors.push("at least one weight must be positive".into());
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    Ok((objectives, weights))
}

/// Simulates and compares the admissible designs of an existing synthesis report.
pub fn compare_designs(
    req: &ComparisonRequest,
    syn: &SynthesisReport,
    ctl: &Control,
) -> Result<ComparisonReport, Vec<String>> {
    let (objectives, weights) = validate_request(req)?;
    let mut chosen: Vec<(Protocol, String)> = Vec::new();
    let mut skipped = Vec::new();
    for d in &syn.minimal_verified {
        chosen.push((d.report.protocol.clone(), "minimal verified design".into()));
        if let Some(v) = retention_variant(&d.report.protocol) {
            match syn.candidates.iter().find(|c| c.id == v.id) {
                Some(c) if c.verdict == Verdict::Verified => {
                    chosen.push((v, format!("{} + bounded retention", d.report.protocol.id)))
                }
                Some(c) => skipped.push(Skipped {
                    id: v.id.clone(),
                    reason: format!("retention variant is {}", c.verdict.label()),
                }),
                None => {}
            }
        }
    }
    for d in &syn.minimal_conditional {
        skipped.push(Skipped {
            id: d.report.protocol.id.clone(),
            reason: format!(
                "CONDITIONAL, kept separate: {}",
                d.report.reasons.join("; ")
            ),
        });
    }
    for id in &req.extra_protocols {
        match catalog::get(id) {
            Some(p) => {
                let r = verify(&req.problem, &p);
                if r.verdict == Verdict::Verified {
                    chosen.push((p, "catalog reference".into()));
                } else {
                    skipped.push(Skipped {
                        id: id.clone(),
                        reason: format!(
                            "{}: {}",
                            r.verdict.label(),
                            r.reasons.first().cloned().unwrap_or_default()
                        ),
                    });
                }
            }
            None => skipped.push(Skipped {
                id: id.clone(),
                reason: "unknown catalog protocol".into(),
            }),
        }
    }

    ctl.start_phase("simulating designs", chosen.len());
    let sims = simulate_all(&chosen, &req.workload, ctl);
    if ctl.cancelled() {
        return Err(vec!["cancelled".into()]);
    }
    let mut designs = Vec::new();
    for ((p, role), sim) in chosen.iter().zip(sims) {
        match sim {
            Ok(simulation) => {
                let rec = recognize(p);
                designs.push(ComparisonDesign {
                    id: p.id.clone(),
                    role: role.clone(),
                    label: rec.label(),
                    tactics: rec.tactics,
                    signature: p.signature(),
                    simulation,
                });
            }
            Err(e) => skipped.push(Skipped {
                id: p.id.clone(),
                reason: e,
            }),
        }
    }

    let summaries: Summaries = designs
        .iter()
        .map(|d| (d.id.as_str(), &d.simulation.summary))
        .collect();
    let pareto_result = pareto(&summaries, &objectives);
    let frontier: Summaries = summaries
        .iter()
        .filter(|(id, _)| pareto_result.frontier.iter().any(|f| f == id))
        .cloned()
        .collect();
    let active = &pareto_result.objectives;
    let ranking = (!weights.is_empty()).then(|| rank(&frontier, active, &weights));
    let sensitivity = priority_sensitivity(&frontier, active);

    let mut variants = Vec::new();
    if req.workload_sensitivity {
        for (name, w) in workload_variants(&req.workload) {
            let sims: Vec<DesignSimulation> = simulate_all(&chosen, &w, ctl)
                .into_iter()
                .flatten()
                .collect();
            let s: Summaries = sims.iter().map(|d| (d.id.as_str(), &d.summary)).collect();
            let pr = pareto(&s, &objectives);
            let f: Summaries = s
                .iter()
                .filter(|(id, _)| pr.frontier.iter().any(|x| x == id))
                .cloned()
                .collect();
            let eq: Vec<(MetricId, f64)> = pr.objectives.iter().map(|o| (o.metric, 1.0)).collect();
            let mut variant = name;
            for (m, _) in &pr.not_applicable {
                variant.push_str(&format!(" [{} n/a]", m.key()));
            }
            variants.push(WorkloadVariant {
                variant,
                frontier_changed: pr.frontier != pareto_result.frontier,
                equal_weight_winners: rank(&f, &pr.objectives, &eq).winners(),
                frontier: pr.frontier,
            });
        }
    }

    Ok(ComparisonReport {
        engine_version: ENGINE_VERSION.into(),
        request: req.clone(),
        synthesis_outcome: syn.outcome,
        designs,
        skipped,
        pareto: pareto_result,
        ranking,
        priority_sensitivity: sensitivity,
        workload_sensitivity: variants,
    })
}

fn simulate_all(
    chosen: &[(Protocol, String)],
    w: &Workload,
    ctl: &Control,
) -> Vec<Result<DesignSimulation, String>> {
    std::thread::scope(|scope| {
        let hs: Vec<_> = chosen
            .iter()
            .map(|(p, _)| {
                scope.spawn(move || {
                    if ctl.cancelled() {
                        return Err("cancelled".to_string());
                    }
                    let r = simulate_design(p, w);
                    ctl.tick();
                    r
                })
            })
            .collect();
        hs.into_iter()
            .map(|h| h.join().expect("simulation thread panicked"))
            .collect()
    })
}

fn workload_variants(w: &Workload) -> Vec<(String, Workload)> {
    let mut out = Vec::new();
    for f in [0.5, 1.5] {
        let mut v = w.clone();
        v.arrival = w.arrival.scaled(f);
        out.push((format!("arrival rate ×{f}"), v));
    }
    let has_outages = !w.failures.broker_outages.is_empty() || !w.failures.db_outages.is_empty();
    if has_outages {
        for f in [0.5, 2.0] {
            let mut v = w.clone();
            let scale = |ws: &[Window]| -> Vec<Window> {
                ws.iter()
                    .map(|x| Window {
                        start_s: x.start_s,
                        end_s: (x.start_s + (x.end_s - x.start_s) * f).min(w.end_s()),
                    })
                    .collect()
            };
            v.failures.broker_outages = scale(&w.failures.broker_outages);
            v.failures.db_outages = scale(&w.failures.db_outages);
            out.push((format!("outage durations ×{f}"), v));
        }
        let mut v = w.clone();
        v.failures.broker_outages.clear();
        v.failures.db_outages.clear();
        out.push(("no outages".into(), v));
    }
    out
}
