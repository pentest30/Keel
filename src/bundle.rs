//! Decision runs, decision records and exports (FR-08, FR-09).
//!
//! A run is identified by the hash of its canonical input and the engine version. Its
//! inputs and results are immutable; decisions are appended (the history is kept). A
//! bundle holds everything needed to audit and to reproduce the run; re-running its
//! request on the same engine version must give identical results.

use crate::ENGINE_VERSION;
use crate::compare::{ComparisonRequest, compare_designs, validate_request};
use crate::control::Control;
use crate::engine::synthesize_ctl;
use crate::explore::Fnv;
use crate::sim::config::Workload;
use crate::spec::Problem;
use crate::verify::properties_for;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::hash::Hasher;

pub const BUNDLE_SCHEMA: &str = "keel.bundle/0.1";

/// Everything that determines a run's results.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunRequest {
    pub problem: Problem,
    /// Without a workload the run stops after synthesis and verification.
    #[serde(default)]
    pub workload: Option<Workload>,
    #[serde(default)]
    pub objectives: Vec<String>,
    #[serde(default)]
    pub weights: Vec<(String, f64)>,
    #[serde(default)]
    pub workload_sensitivity: bool,
    /// Catalog protocols to simulate alongside the synthesized designs (must verify).
    #[serde(default)]
    pub include: Vec<String>,
}

impl RunRequest {
    pub fn comparison(&self) -> Option<ComparisonRequest> {
        self.workload.as_ref().map(|w| ComparisonRequest {
            problem: self.problem.clone(),
            workload: w.clone(),
            objectives: self.objectives.clone(),
            weights: self.weights.clone(),
            workload_sensitivity: self.workload_sensitivity,
            extra_protocols: self.include.clone(),
        })
    }

    pub fn validate(&self) -> Result<(), Vec<String>> {
        match self.comparison() {
            Some(c) => validate_request(&c).map(|_| ()),
            None => self.problem.validate(),
        }
    }

    /// FNV-1a over the canonical JSON of the request and the engine version.
    pub fn input_hash(&self) -> String {
        let mut h = Fnv::default();
        h.write(ENGINE_VERSION.as_bytes());
        h.write(&[0]);
        h.write(serde_json::to_string(self).unwrap().as_bytes());
        format!("{:016x}", h.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Queued,
    Running,
    Completed,
    Failed,
    /// Cancelled by the user; partial results (if any) are kept and marked as such.
    Cancelled,
    /// The server stopped while the run was in progress.
    Interrupted,
}

impl Status {
    pub fn finished(self) -> bool {
        !matches!(self, Status::Queued | Status::Running)
    }
}

/// Results of a run, as JSON values (persisted and exported verbatim).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Results {
    pub synthesis: Option<Value>,
    pub comparison: Option<Value>,
    /// Why the comparison is absent or failed (no workload, cancelled, invalid ...).
    #[serde(default)]
    pub comparison_errors: Vec<String>,
    /// True if the results cover only part of the work (cancelled run).
    #[serde(default)]
    pub partial: bool,
}

/// Runs synthesis and, with a workload, the comparison. Honours cancellation: a cancelled
/// run returns what was finished, with `partial` set.
pub fn execute(req: &RunRequest, ctl: &Control) -> Results {
    let syn = synthesize_ctl(&req.problem, ctl);
    let mut out = Results {
        synthesis: Some(serde_json::to_value(&syn).unwrap()),
        partial: syn.search.cancelled,
        ..Results::default()
    };
    if syn.search.cancelled {
        out.comparison_errors
            .push("cancelled during verification: no simulation was run".into());
        return out;
    }
    match req.comparison() {
        None => out
            .comparison_errors
            .push("no workload given: simulation and Pareto comparison not requested".into()),
        Some(c) => match compare_designs(&c, &syn, ctl) {
            Ok(r) => out.comparison = Some(serde_json::to_value(&r).unwrap()),
            Err(e) => {
                if ctl.cancelled() {
                    out.partial = true;
                    out.comparison_errors
                        .push("cancelled during simulation: no comparison results".into());
                } else {
                    out.comparison_errors = e;
                }
            }
        },
    }
    out
}

/// One option not chosen, with the reason.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rejected {
    pub id: String,
    pub rationale: String,
}

/// A recorded decision. Decisions are appended; a later one supersedes earlier ones.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionInput {
    pub chosen: String,
    pub rationale: String,
    #[serde(default)]
    pub rejected: Vec<Rejected>,
    #[serde(default)]
    pub unresolved: Vec<String>,
    #[serde(default)]
    pub decided_by: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decision {
    pub seq: usize,
    pub recorded_at_unix_s: u64,
    #[serde(flatten)]
    pub input: DecisionInput,
}

/// Designs that may be chosen: the compared designs if a comparison exists, otherwise the
/// minimal verified designs. Returns (id, label, on_frontier).
pub fn choosable(r: &Results) -> Vec<(String, String, bool)> {
    if let Some(c) = &r.comparison {
        let frontier = strs(&c["pareto"]["frontier"]);
        return arr(&c["designs"])
            .iter()
            .map(|d| {
                let id = s(&d["id"]);
                let on = frontier.contains(&id);
                (id, s(&d["label"]), on)
            })
            .collect();
    }
    let Some(syn) = &r.synthesis else {
        return Vec::new();
    };
    arr(&syn["minimal_verified"])
        .iter()
        .map(|d| {
            (
                s(&d["report"]["protocol"]["id"]),
                label(&d["recognition"]),
                true,
            )
        })
        .collect()
}

pub fn check_decision(r: &Results, d: &DecisionInput) -> Result<(), Vec<String>> {
    let mut e = Vec::new();
    let options = choosable(r);
    match options.iter().find(|(id, _, _)| *id == d.chosen) {
        None => e.push(format!(
            "'{}' is not a verified design of this run (choose one of: {})",
            d.chosen,
            options
                .iter()
                .map(|o| o.0.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
        Some((_, _, false)) if d.rationale.trim().len() < 20 => e.push(
            "the chosen design is dominated on the selected objectives: explain why in the \
             rationale (at least 20 characters)"
                .into(),
        ),
        _ => {}
    }
    if d.rationale.trim().is_empty() {
        e.push("a rationale is required".into());
    }
    if d.rationale.len() > 20_000 || d.unresolved.iter().any(|u| u.len() > 2_000) {
        e.push("text is too long".into());
    }
    if d.rejected.iter().any(|x| x.id == d.chosen) {
        e.push("the chosen design is also listed as rejected".into());
    }
    if e.is_empty() { Ok(()) } else { Err(e) }
}

/// Persisted run record.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Run {
    pub id: String,
    pub engine_version: String,
    pub input_hash: String,
    pub created_at_unix_s: u64,
    pub status: Status,
    #[serde(default)]
    pub error: Option<String>,
    pub request: RunRequest,
    #[serde(default)]
    pub results: Results,
    #[serde(default)]
    pub decisions: Vec<Decision>,
    /// Wall-clock duration; informational, not part of the reproducible result.
    #[serde(default)]
    pub elapsed_ms: Option<u64>,
    /// Set for a run created by importing a bundle.
    #[serde(default)]
    pub reproduction: Option<Reproduction>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reproduction {
    pub source_input_hash: String,
    pub source_engine_version: String,
    /// None until the run finished; then whether every result is identical.
    pub identical: Option<bool>,
    pub differences: Vec<String>,
}

/// Self-contained export (FR-09).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bundle {
    pub bundle_schema: String,
    pub engine_version: String,
    pub input_hash: String,
    pub run_id: String,
    pub status: Status,
    /// Problem, failure model, limits, workload with seed, objectives and priorities.
    pub request: RunRequest,
    /// The correctness properties checked (invariants and liveness), with formulas.
    pub properties: Vec<Value>,
    /// Candidate definitions, per-property verification status, bounds, counterexamples
    /// and assumptions; metrics, Pareto result, ranking and sensitivity.
    pub results: Results,
    pub decisions: Vec<Decision>,
    pub limitations: Vec<String>,
}

pub fn limitations(run: &Run) -> Vec<String> {
    let p = &run.request.problem;
    let mut v = vec![
        format!(
            "Verification is exhaustive only within model scope: {} operation(s), quantities {:?}, \
             stock {}, at most {} crash(es), counters saturating at 2; it is not a proof for \
             unbounded executions.",
            p.domain.quantities.len(),
            p.domain.quantities,
            p.domain.stock,
            p.failures.max_crashes
        ),
        "Verdicts depend on the declared platform capabilities; a capability declared as \
         available is assumed, not checked against a real product."
            .into(),
        "Liveness assumes strong fairness for progress steps (relays, projectors, consumers \
         eventually run); crashes, retries and outages are not assumed to stop."
            .into(),
        "Simulated metrics come from an abstract queueing model with the stated service \
         times and capacities; they rank designs under that workload, not production \
         performance."
            .into(),
    ];
    if run.results.partial {
        v.push(
            "The run was cancelled: results are partial and must not be read as complete.".into(),
        );
    }
    if let Some(syn) = &run.results.synthesis {
        if syn["search"]["truncated"].as_bool() == Some(true) {
            v.push("The candidate enumeration was truncated by max_candidates.".into());
        }
        if syn["conflicts_bounded"].as_bool() == Some(true) {
            v.push(
                "The conflict analysis reached its budget; relaxations may not be minimal.".into(),
            );
        }
    }
    v
}

pub fn bundle(run: &Run) -> Bundle {
    Bundle {
        bundle_schema: BUNDLE_SCHEMA.into(),
        engine_version: run.engine_version.clone(),
        input_hash: run.input_hash.clone(),
        run_id: run.id.clone(),
        status: run.status,
        request: run.request.clone(),
        properties: properties_for(&run.request.problem)
            .into_iter()
            .map(|p| {
                serde_json::json!({
                    "code": p.code(), "title": p.title(), "formula": p.formula(),
                    "origin": p.origin(), "liveness": p.is_liveness(),
                })
            })
            .collect(),
        results: run.results.clone(),
        decisions: run.decisions.clone(),
        limitations: limitations(run),
    }
}

/// Paths where two results differ (at most `limit`).
pub fn diff(a: &Value, b: &Value, path: &str, out: &mut Vec<String>, limit: usize) {
    if out.len() >= limit || a == b {
        return;
    }
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for k in x.keys().chain(y.keys().filter(|k| !x.contains_key(*k))) {
                diff(
                    x.get(k).unwrap_or(&Value::Null),
                    y.get(k).unwrap_or(&Value::Null),
                    &format!("{path}/{k}"),
                    out,
                    limit,
                );
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (i, (p, q)) in x.iter().zip(y).enumerate() {
                diff(p, q, &format!("{path}/{i}"), out, limit);
            }
        }
        _ => out.push(if path.is_empty() {
            "/".into()
        } else {
            path.into()
        }),
    }
}

/// Compares fresh results with the expected ones of a bundle.
pub fn reproduction_differences(expected: &Results, actual: &Results) -> Vec<String> {
    let mut d = Vec::new();
    let null = Value::Null;
    diff(
        expected.synthesis.as_ref().unwrap_or(&null),
        actual.synthesis.as_ref().unwrap_or(&null),
        "/synthesis",
        &mut d,
        20,
    );
    diff(
        expected.comparison.as_ref().unwrap_or(&null),
        actual.comparison.as_ref().unwrap_or(&null),
        "/comparison",
        &mut d,
        20,
    );
    d
}

// ----------------------------------------------------------------- ADR (Markdown)

fn arr(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}
fn s(v: &Value) -> String {
    match v {
        Value::String(x) => x.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}
fn strs(v: &Value) -> Vec<String> {
    arr(v).iter().map(s).collect()
}
fn label(rec: &Value) -> String {
    let p = strs(&rec["patterns"]);
    if p.is_empty() {
        "unnamed design".into()
    } else {
        p.join(" + ")
    }
}
/// Escapes text for a Markdown table cell.
fn cell(t: &str) -> String {
    t.replace('|', "\\|").replace('\n', " ")
}
fn code(t: &str) -> String {
    format!("`{}`", t.replace('`', "'"))
}
/// A code span inside a table cell ('|' escaped, which GFM honours inside code spans).
fn tcode(t: &str) -> String {
    cell(&code(t))
}

fn fmt_num(v: f64) -> String {
    if v == v.trunc() && v.abs() < 1e15 {
        format!("{v:.0}")
    } else if v.abs() >= 100.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.3}")
    }
}

fn fmt_stat(st: &Value) -> String {
    if st.is_null() {
        return "–".into();
    }
    let n = st["n"].as_u64().unwrap_or(0);
    let inf = st["infinite_runs"].as_u64().unwrap_or(0);
    let miss = st["missing_runs"].as_u64().unwrap_or(0);
    if miss > 0 && n == 0 && inf == 0 {
        return "n/a".into();
    }
    if inf > 0 {
        return format!("∞ ({inf} run(s))");
    }
    match st["mean"].as_f64() {
        Some(m) => {
            let sd = st["std_dev"].as_f64().unwrap_or(0.0);
            if n > 1 && sd > 0.0 {
                format!("{} ± {}", fmt_num(m), fmt_num(sd))
            } else {
                fmt_num(m)
            }
        }
        None => "–".into(),
    }
}

pub fn render_adr(b: &Bundle) -> String {
    let mut o = String::new();
    let p = &b.request.problem;
    let decision = b.decisions.last();
    let syn = b.results.synthesis.as_ref();
    let cmp = b.results.comparison.as_ref();
    let design_label = |id: &str| -> String {
        if let Some(c) = cmp
            && let Some(d) = arr(&c["designs"]).iter().find(|d| d["id"] == id)
        {
            return s(&d["label"]);
        }
        if let Some(syn) = syn
            && let Some(d) = arr(&syn["minimal_verified"])
                .iter()
                .find(|d| d["report"]["protocol"]["id"] == id)
        {
            return label(&d["recognition"]);
        }
        String::new()
    };

    let title = match decision {
        Some(d) => format!("{} for {}", design_label(&d.input.chosen), p.name),
        None => format!("Reliable messaging design for {}", p.name),
    };
    o += &format!("# ADR: {title}\n\n");
    let status = match (decision, b.status) {
        (_, Status::Cancelled) | (_, Status::Interrupted) => "Draft (run incomplete)",
        (Some(_), _) => "Accepted",
        (None, _) => "Proposed (no decision recorded)",
    };
    o += &format!("- **Status:** {status}\n");
    o += &format!(
        "- **Run:** {} (run status: {:?})\n",
        code(&b.run_id),
        b.status
    );
    o += &format!("- **Engine:** {}\n", code(&b.engine_version));
    o += &format!("- **Input hash:** {}\n", code(&b.input_hash));
    if let Some(w) = &b.request.workload {
        o += &format!(
            "- **Workload:** {} (seed {}, {} repetition(s))\n",
            cell(&w.name),
            w.seed,
            w.repetitions
        );
    }
    if let Some(d) = decision {
        if let Some(by) = &d.input.decided_by {
            o += &format!("- **Decided by:** {}\n", cell(by));
        }
        o += &format!(
            "- **Decision record:** #{} of {}\n",
            d.seq,
            b.decisions.len()
        );
    }

    o += "\n## Context\n\n";
    o += &format!("Problem **{}**. ", p.name);
    let auth: Vec<String> = p
        .allowed_authorities
        .iter()
        .map(|a| format!("{a:?}").to_lowercase())
        .collect();
    o += &format!("Allowed source of truth: {}. ", auth.join(", "));
    let r = &p.requirements;
    let mut reqs = Vec::new();
    if r.db_first_visibility {
        reqs.push("the database is updated before the event is visible");
    }
    if r.at_most_once_effect {
        reqs.push("at most one consumer effect per operation");
    }
    if r.eventual_publication {
        reqs.push("every accepted operation is eventually published");
    }
    if r.eventual_materialization {
        reqs.push("every accepted operation is eventually materialized");
    }
    if r.eventual_consumer_effect {
        reqs.push("every published operation is eventually consumed");
    }
    if r.broker_holds_confirmed {
        reqs.push("the broker holds every confirmed message until it is consumed");
    }
    if !reqs.is_empty() {
        o += &format!("Requirements: {}.", reqs.join("; "));
    }
    o += "\n\n";
    let f = &p.failures;
    o += &format!(
        "Failure model: up to {} crash(es); client retries {}; lost acknowledgements {}; \
         database rollback {}; broker unavailability {}.\n\n",
        f.max_crashes,
        yn(f.client_retries),
        yn(f.lost_acks),
        yn(f.db_rollback),
        yn(f.broker_unavailable)
    );
    o += "Platform capabilities as declared:\n\n";
    for (c, t) in &p.capabilities {
        o += &format!("- {c:?}: {t:?}\n");
    }
    o += "\nCorrectness properties checked:\n\n| Code | Property | Formula | Origin |\n|---|---|---|---|\n";
    for pr in &b.properties {
        o += &format!(
            "| {} | {} | {} | {} |\n",
            s(&pr["code"]),
            cell(&s(&pr["title"])),
            code(&s(&pr["formula"])),
            cell(&s(&pr["origin"]))
        );
    }

    o += "\n## Decision\n\n";
    match decision {
        Some(d) => {
            o += &format!(
                "Chosen: **{}** ({}).\n\n{}\n",
                design_label(&d.input.chosen),
                code(&d.input.chosen),
                d.input.rationale.trim()
            );
            let signature = cmp
                .and_then(|c| {
                    arr(&c["designs"])
                        .iter()
                        .find(|x| x["id"] == d.input.chosen.as_str())
                })
                .map(|x| s(&x["signature"]))
                .or_else(|| {
                    syn.and_then(|syn| {
                        arr(&syn["minimal_verified"])
                            .iter()
                            .find(|x| x["report"]["protocol"]["id"] == d.input.chosen.as_str())
                            .map(|x| s(&x["report"]["signature"]))
                    })
                });
            if let Some(sig) = signature {
                o += &format!("\nSignature: {}\n", code(&sig));
            }
        }
        None => {
            o += "No decision has been recorded for this run. The candidates below are the \
                  options; record a decision to complete this ADR.\n";
        }
    }

    o += "\n## Verification evidence\n\n";
    if let Some(syn) = syn {
        let st = &syn["search"];
        let c = &syn["counts"];
        o += &format!(
            "Synthesis outcome: **{}**. {} candidate(s) verified ({} distinct models): \
             {} verified, {} conditional, {} inconclusive, {} rejected. \
             Search: request paths of at most {} steps; {} sequences and {} combinations \
             pruned by stated rules.{}\n\n",
            s(&syn["outcome"]),
            s(&st["verified_models"]),
            s(&st["distinct_models"]),
            s(&c["verified"]),
            s(&c["conditional"]),
            s(&c["inconclusive"]),
            s(&c["rejected"]),
            s(&st["max_steps"]),
            s(&st["sequences_pruned"]),
            s(&st["combinations_pruned"]),
            if st["cancelled"].as_bool() == Some(true) {
                " **The run was cancelled: only part of the candidates were verified.**"
            } else {
                ""
            }
        );
        let designs = arr(&syn["minimal_verified"]);
        let common: Vec<String> = designs
            .first()
            .map(|d| strs(&d["report"]["assumptions"]))
            .unwrap_or_default()
            .into_iter()
            .filter(|a| {
                designs
                    .iter()
                    .all(|d| strs(&d["report"]["assumptions"]).contains(a))
            })
            .collect();
        if !common.is_empty() {
            o += "Assumptions of every verified design:\n\n";
            for a in &common {
                o += &format!("- {a}\n");
            }
            o += "\n";
        }
        o += "Minimal verified designs (every property verified within model scope):\n\n\
              | Design | Id | States | Additional assumptions |\n|---|---|---|---|\n";
        for d in designs {
            let rep = &d["report"];
            let own: Vec<String> = strs(&rep["assumptions"])
                .into_iter()
                .filter(|a| !common.contains(a))
                .collect();
            o += &format!(
                "| {} | {} | {}{} | {} |\n",
                cell(&label(&d["recognition"])),
                tcode(&s(&rep["protocol"]["id"])),
                s(&rep["exploration"]["states"]),
                if rep["exploration"]["complete"].as_bool() == Some(true) {
                    ""
                } else {
                    " (incomplete)"
                },
                cell(&own.join("; "))
            );
        }
        if !arr(&syn["minimal_conditional"]).is_empty() {
            o += "\nConditional designs (hold only if an unknown capability is available):\n\n";
            for d in arr(&syn["minimal_conditional"]) {
                o += &format!(
                    "- {} {}: {}\n",
                    label(&d["recognition"]),
                    code(&s(&d["report"]["protocol"]["id"])),
                    strs(&d["report"]["reasons"]).join("; ")
                );
            }
        }
        if !arr(&syn["rejections"]).is_empty() {
            o += "\nRejected candidates, grouped by the first property they violate \
                  (shortest counterexample for one example each):\n\n";
            for g in arr(&syn["rejections"]) {
                let ex = &g["example"];
                o += &format!(
                    "- **{}** {} — {} candidate(s); e.g. {}",
                    s(&g["property"]),
                    s(&g["title"]),
                    s(&g["count"]),
                    code(&s(&ex["protocol"]["id"]))
                );
                if let Some(pr) = arr(&ex["properties"])
                    .iter()
                    .find(|x| x["verdict"] == "REJECTED" && !x["counterexample"].is_null())
                {
                    let ce = &pr["counterexample"];
                    let steps: Vec<String> = arr(&ce["trace"])
                        .iter()
                        .chain(arr(&ce["prefix"]))
                        .map(|t| s(&t["action"]))
                        .filter(|a| !a.is_empty())
                        .collect();
                    if !steps.is_empty() {
                        o += &format!(": {}", cell(&steps.join(" → ")));
                    }
                    if !arr(&ce["cycle"]).is_empty() {
                        let cyc: Vec<String> =
                            arr(&ce["cycle"]).iter().map(|t| s(&t["action"])).collect();
                        o += &format!(" ⟲ {}", cell(&cyc.join(" → ")));
                    }
                    if let Some(v) = ce["violation"].as_str() {
                        o += &format!(" ⇒ {}", cell(v));
                    }
                }
                o += "\n";
            }
        }
        if !arr(&syn["conflicts"]).is_empty() {
            o += "\nNo valid design exists under the stated constraints. Minimal relaxations:\n\n";
            for r in arr(&syn["conflicts"]) {
                o += &format!(
                    "- relax {} → admits {} ({})\n",
                    strs(&r["relax"]).join(" and "),
                    code(&s(&r["example"])),
                    s(&r["label"])
                );
            }
        }
    }

    o += "\n## Trade-offs (simulation)\n\n";
    match cmp {
        None => {
            o += "Not simulated";
            for e in &b.results.comparison_errors {
                o += &format!(": {e}");
            }
            o += ".\n";
        }
        Some(c) => {
            let objs: Vec<(String, String)> = arr(&c["pareto"]["objectives"])
                .iter()
                .map(|x| (s(&x["metric"]), s(&x["direction"])))
                .collect();
            o += &format!(
                "Each design was simulated with {} repetition(s) on the same arrival sequence \
                 (common random numbers). Differences within twice the combined standard \
                 error are treated as ties.\n\n",
                b.request.workload.as_ref().map_or(0, |w| w.repetitions)
            );
            o += "| Design | Pareto |";
            for (m, d) in &objs {
                o += &format!(" {} ({}) |", m, if d == "maximize" { "↑" } else { "↓" });
            }
            o += "\n|---|---|";
            for _ in &objs {
                o += "---|";
            }
            o += "\n";
            let frontier = strs(&c["pareto"]["frontier"]);
            for d in arr(&c["designs"]) {
                let id = s(&d["id"]);
                o += &format!(
                    "| {} {} | {} |",
                    cell(&s(&d["label"])),
                    tcode(&id),
                    if frontier.contains(&id) {
                        "frontier"
                    } else {
                        "dominated"
                    }
                );
                for (m, _) in &objs {
                    o += &format!(" {} |", fmt_stat(&d["simulation"]["summary"][m]));
                }
                o += "\n";
            }
            for (m, why) in arr(&c["pareto"]["not_applicable"])
                .iter()
                .filter_map(|x| x.as_array().map(|a| (s(&a[0]), s(&a[1]))))
            {
                o += &format!("\nObjective {m} not applicable to this workload: {why}.");
            }
            if let Some(rk) = c.get("ranking").filter(|r| !r.is_null()) {
                o += "\n\nWeighted ranking of the frontier (disclosed weights: ";
                let w: Vec<String> = arr(&rk["weights"])
                    .iter()
                    .map(|x| format!("{} {:.2}", s(&x[0]), x[1].as_f64().unwrap_or(0.0)))
                    .collect();
                o += &w.join(", ");
                o += "):\n\n";
                for sc in arr(&rk["scores"]) {
                    o += &format!(
                        "- {}: {}\n",
                        code(&s(&sc["id"])),
                        sc["score"]
                            .as_f64()
                            .map(|v| format!("{v:.3}"))
                            .unwrap_or_else(|| format!(
                                "not scored ({})",
                                s(&sc["excluded_reason"])
                            ))
                    );
                }
            }
            let sens = arr(&c["priority_sensitivity"]);
            if !sens.is_empty() {
                o += "\nPriority sensitivity (best design as the emphasis changes):\n\n";
                for x in sens {
                    o += &format!(
                        "- {}: {}\n",
                        s(&x["emphasis"]),
                        strs(&x["winners"]).join(", ")
                    );
                }
            }
            for v in arr(&c["workload_sensitivity"]) {
                o += &format!(
                    "- workload {}: frontier {}{}\n",
                    s(&v["variant"]),
                    strs(&v["frontier"]).join(", "),
                    if v["frontier_changed"].as_bool() == Some(true) {
                        " (changed)"
                    } else {
                        ""
                    }
                );
            }
            for sk in arr(&c["skipped"]) {
                o += &format!(
                    "- not simulated: {} — {}\n",
                    code(&s(&sk["id"])),
                    cell(&s(&sk["reason"]))
                );
            }
        }
    }

    o += "\n## Options not chosen\n\n";
    match decision {
        None => o += "No decision recorded.\n",
        Some(d) => {
            let mut any = false;
            let options = choosable(&b.results);
            for (id, lbl, on) in &options {
                if *id == d.input.chosen {
                    continue;
                }
                any = true;
                let why = d
                    .input
                    .rejected
                    .iter()
                    .find(|r| r.id == *id)
                    .map(|r| r.rationale.clone())
                    .unwrap_or_else(|| {
                        if let Some(dm) = cmp.and_then(|c| {
                            arr(&c["pareto"]["dominated"])
                                .iter()
                                .find(|x| x["id"] == id.as_str())
                        }) {
                            format!(
                                "dominated on the selected objectives by {}",
                                strs(&dm["dominated_by"]).join(", ")
                            )
                        } else if *on {
                            "on the Pareto frontier; not chosen given the stated priorities \
                             (no further rationale recorded)"
                                .into()
                        } else {
                            "no rationale recorded".into()
                        }
                    });
                o += &format!("- {} {}: {}\n", lbl, code(id), cell(&why));
            }
            for r in &d.input.rejected {
                if !options.iter().any(|(id, _, _)| *id == r.id) {
                    any = true;
                    o += &format!("- {}: {}\n", code(&r.id), cell(&r.rationale));
                }
            }
            if !any {
                o += "No other verified option.\n";
            }
            o += "\nUnsafe options were excluded by verification (see the rejected candidates \
                  above); they are not trade-off alternatives.\n";
        }
    }

    o += "\n## Consequences and limitations\n\n";
    for l in &b.limitations {
        o += &format!("- {l}\n");
    }
    if let Some(syn) = syn
        && let Some(d) = decision
        && let Some(rep) = arr(&syn["minimal_verified"])
            .iter()
            .find(|x| x["report"]["protocol"]["id"] == d.input.chosen.as_str())
    {
        for a in strs(&rep["report"]["assumptions"]) {
            o += &format!("- Assumption of the chosen design: {a}\n");
        }
    }

    o += "\n## Unresolved\n\n";
    match decision {
        Some(d) if !d.input.unresolved.is_empty() => {
            for u in &d.input.unresolved {
                o += &format!("- [ ] {}\n", cell(u));
            }
        }
        _ => o += "Nothing recorded.\n",
    }
    if b.decisions.len() > 1 {
        o += "\n## Decision history\n\n";
        for d in &b.decisions {
            o += &format!(
                "- #{} (unix {}): chose {}\n",
                d.seq,
                d.recorded_at_unix_s,
                code(&d.input.chosen)
            );
        }
    }
    o += "\n---\nReproduce: import the JSON bundle into the same engine version \
          (`keel reproduce bundle.json`); results must be identical.\n";
    o
}

fn yn(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}
