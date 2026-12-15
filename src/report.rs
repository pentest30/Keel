//! Plain-text rendering of verification results.

use crate::RunReport;
use crate::explore::TraceStep;
use crate::verify::{CandidateReport, Counterexample, Verdict};
use std::fmt::Write;

pub struct TextOptions {
    pub traces: bool,
    pub assumptions: bool,
}

pub fn render_run(r: &RunReport, opt: &TextOptions) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Problem : {}", r.problem.name);
    let _ = writeln!(out, "Engine  : {}", r.engine_version);
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "{:<30} {:<24} {:>8}  FIRST REASON",
        "CANDIDATE", "VERDICT", "STATES"
    );
    for c in &r.candidates {
        let reason = c.reasons.first().map(String::as_str).unwrap_or("");
        let states = if c.exploration.complete {
            c.exploration.states.to_string()
        } else {
            format!("{}+", c.exploration.states)
        };
        let _ = writeln!(
            out,
            "{:<30} {:<24} {:>8}  {}",
            c.protocol.id,
            c.verdict.label(),
            states,
            truncate(reason, 90)
        );
    }
    let _ = writeln!(out);
    if r.admissible.is_empty() {
        let _ = writeln!(out, "No valid solution among these candidates.");
    } else {
        let _ = writeln!(
            out,
            "Admissible (verified within model scope): {}",
            r.admissible.join(", ")
        );
    }
    for c in &r.candidates {
        let _ = writeln!(out, "\n{}", "=".repeat(100));
        out.push_str(&render_candidate(c, opt));
    }
    out
}

pub fn render_candidate(c: &CandidateReport, opt: &TextOptions) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "{} — {}", c.protocol.id, c.protocol.name);
    if let Some(p) = &c.protocol.pattern {
        let _ = writeln!(out, "Pattern label : {p}");
    }
    let _ = writeln!(out, "Structure     : {}", c.signature);
    let _ = writeln!(out, "Verdict       : {}", c.verdict.label());
    let x = &c.exploration;
    let _ = writeln!(
        out,
        "Explored      : {} states, {} transitions, {} (budget {}{}), {} ops, ≤{} crash(es){}",
        x.states,
        x.transitions,
        if x.complete {
            "exhaustive"
        } else {
            "BUDGET REACHED"
        },
        x.max_states,
        if x.groups > 1 { " per group" } else { "" },
        x.operations,
        x.max_crashes,
        if x.groups > 1 {
            format!(
                ", {} independent aggregate groups explored separately",
                x.groups
            )
        } else {
            String::new()
        }
    );
    for r in &c.reasons {
        let _ = writeln!(out, "  - {r}");
    }
    let _ = writeln!(out, "Properties:");
    for p in &c.properties {
        let _ = writeln!(
            out,
            "  {:<7} {:<24} {:<40} {}",
            p.id.code(),
            p.verdict.label(),
            p.formula,
            if p.origin == "spec v0.1" {
                ""
            } else {
                "[proposed v0.2]"
            }
        );
    }
    if c.properties.iter().any(|p| p.verdict == Verdict::Verified) {
        let _ = writeln!(out, "Verified properties depend on:");
        for p in c
            .properties
            .iter()
            .filter(|p| p.verdict == Verdict::Verified)
        {
            let deps = if p.depends_on.is_empty() {
                "nothing beyond the model's bounds".to_string()
            } else {
                p.depends_on.join(", ")
            };
            let _ = writeln!(out, "  {:<7} {deps}", p.id.code());
        }
        if let Some(b) = c.depends_on.last() {
            let _ = writeln!(out, "  and the model's {b}");
        }
    }
    for p in c
        .properties
        .iter()
        .filter(|p| p.verdict == Verdict::Unknown)
    {
        let _ = writeln!(out, "  {} UNKNOWN: {}", p.id.code(), p.detail);
    }
    if opt.traces {
        for p in &c.properties {
            if p.verdict != Verdict::Rejected {
                continue;
            }
            match &p.counterexample {
                Some(Counterexample::Safety { violation, trace }) => {
                    let _ = writeln!(out, "\n  Counterexample for {} ({violation}):", p.id.code());
                    write_trace(&mut out, trace, "    ");
                }
                Some(Counterexample::Liveness {
                    op,
                    prefix,
                    cycle,
                    stutters,
                    until,
                }) => {
                    let _ = writeln!(
                        out,
                        "\n  Liveness counterexample for {} ({op}):",
                        p.id.code()
                    );
                    write_trace(&mut out, prefix, "    ");
                    if *stutters {
                        let _ = writeln!(
                            out,
                            "    … then no fair step is enabled: the obligation stays outstanding forever"
                        );
                    } else {
                        let _ = writeln!(out, "    … then repeats forever:");
                        write_trace(&mut out, cycle, "      ↻ ");
                    }
                    for u in until {
                        let _ = writeln!(
                            out,
                            "    … in the real system, only until an excepted behavior ends it: {u}"
                        );
                    }
                }
                None => {}
            }
        }
    }
    if let Some(e) = &c.evidence {
        write_evidence(&mut out, e);
    }
    if opt.assumptions {
        let _ = writeln!(out, "\n  Assumptions:");
        for a in &c.assumptions {
            let _ = writeln!(out, "    * {a}");
        }
    }
    out
}

/// Facts that cite evidence, then the claims about the system that none supports.
pub fn write_evidence(out: &mut String, e: &crate::evidence::EvidenceSummary) {
    let _ = writeln!(out, "\n  Evidence:");
    if e.supported.is_empty() {
        let _ = writeln!(out, "    (no fact cites evidence)");
    }
    for f in &e.supported {
        let _ = writeln!(out, "    {:<40} {}", f.fact, f.value);
        for x in &f.evidence {
            let _ = writeln!(out, "      - {}", crate::evidence::describe(x));
        }
    }
    if !e.unsupported.is_empty() {
        let _ = writeln!(out, "  Claims without evidence:");
        for f in &e.unsupported {
            let _ = writeln!(out, "    {:<40} {}", f.fact, f.value);
        }
    }
}

fn write_trace(out: &mut String, trace: &[TraceStep], indent: &str) {
    for (i, s) in trace.iter().enumerate() {
        let _ = writeln!(out, "{indent}{i:>2}. {}", s.action);
        let _ = writeln!(out, "{indent}      {}", s.state);
    }
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(n - 1).collect();
        t.push('…');
        t
    }
}

pub fn render_synthesis(r: &crate::engine::SynthesisReport, opt: &TextOptions) -> String {
    use crate::engine::Outcome;
    let mut out = String::new();
    let s = &r.search;
    let _ = writeln!(out, "Problem : {}", r.problem.name);
    let _ = writeln!(out, "Engine  : {}", r.engine_version);
    let auth: Vec<&str> = s.authorities.iter().map(|a| a.label()).collect();
    let _ = writeln!(
        out,
        "Search  : authorities [{}], ≤{} request-path steps over {} step variants, all worker/dedup combinations",
        auth.join(", "),
        s.max_steps,
        s.step_variants
    );
    let _ = writeln!(
        out,
        "          {} request-path sequences ({} pruned); {} worker/dedup combinations of the rest ({} pruned);\n          {} candidates verified ({} distinct models, {} behavioural duplicates){}",
        s.sequences_considered,
        s.sequences_pruned,
        s.combinations_considered,
        s.combinations_pruned,
        s.verified_models,
        s.distinct_models,
        s.behavioural_duplicates,
        if s.truncated {
            ", TRUNCATED at max_candidates"
        } else {
            ""
        }
    );
    let c = &r.counts;
    let _ = writeln!(
        out,
        "Results : {} verified, {} conditional, {} inconclusive, {} unknown, {} rejected (distinct models)",
        c.verified, c.conditional, c.inconclusive, c.unknown, c.rejected
    );
    let _ = writeln!(
        out,
        "Outcome : {}",
        match r.outcome {
            Outcome::Solutions => "admissible designs found",
            Outcome::ConditionalOnly =>
                "only CONDITIONAL designs (unknown capabilities must be confirmed)",
            Outcome::NoValidSolution => "NO VALID SOLUTION",
            Outcome::Inconclusive =>
                "INCONCLUSIVE (budget reached, or designs UNKNOWN: hypotheses not asserted)",
        }
    );

    for (title, designs) in [
        ("Minimal verified designs", &r.minimal_verified),
        ("Minimal conditional designs", &r.minimal_conditional),
    ] {
        if designs.is_empty() {
            continue;
        }
        let _ = writeln!(
            out,
            "\n{title} (no admissible design is a strict sub-structure of these):"
        );
        for d in designs {
            let _ = writeln!(out, "  {}", d.report.protocol.id);
            let _ = writeln!(out, "      structure : {}", d.report.signature);
            let _ = writeln!(out, "      recognized: {}", d.recognition.label());
            if !d.recognition.tactics.is_empty() {
                let _ = writeln!(
                    out,
                    "      tactics   : {}",
                    d.recognition.tactics.join("; ")
                );
            }
            let _ = writeln!(
                out,
                "      evidence  : {} states, {} transitions; {} verified extension(s); {} equivalent model(s)",
                d.report.exploration.states,
                d.report.exploration.transitions,
                d.extensions,
                d.equivalents.len()
            );
            if d.report.verdict == Verdict::Conditional {
                for reason in &d.report.reasons {
                    let _ = writeln!(out, "      condition : {reason}");
                }
            }
        }
    }

    if !r.conflicts.is_empty() {
        let _ = writeln!(
            out,
            "\nConflicting requirements — minimal relaxations that would admit a design:"
        );
        for x in &r.conflicts {
            let _ = writeln!(out, "  - {}", x.relax.join(" AND "));
            let _ = writeln!(out, "      e.g. {} ({})", x.example, x.label);
        }
        if r.conflicts_bounded {
            let _ = writeln!(
                out,
                "  (analysis effort budget reached: relaxations are sufficient but may not be minimal)"
            );
        }
    }

    if !r.rejections.is_empty() {
        let _ = writeln!(
            out,
            "\nRejected designs, grouped by first violated property:"
        );
        for g in &r.rejections {
            let _ = writeln!(
                out,
                "  {:<7} {:<45} {:>6} model(s)   e.g. {}",
                g.property, g.title, g.count, g.example.protocol.id
            );
        }
        if opt.traces {
            for g in &r.rejections {
                let _ = writeln!(out, "\n{}", "-".repeat(100));
                let _ = writeln!(out, "Example for {}:", g.property);
                out.push_str(&render_candidate(
                    &g.example,
                    &TextOptions {
                        traces: true,
                        assumptions: false,
                    },
                ));
            }
        }
    }

    let _ = writeln!(out, "\nPruning rules applied:");
    for p in &r.pruning {
        let _ = writeln!(
            out,
            "  {:<13} {:<36} {:>7}  {}  (e.g. {})",
            p.level,
            p.rule,
            p.count,
            truncate(&p.reason, 70),
            p.example
        );
    }
    if opt.assumptions
        && let Some(d) = r.minimal_verified.first()
    {
        let _ = writeln!(out, "\nAssumptions (shared by all candidates):");
        for a in &d.report.assumptions {
            let _ = writeln!(out, "  * {a}");
        }
    }
    out
}

fn fmt_value(m: crate::sim::stats::MetricId, v: f64) -> String {
    match m.unit() {
        "fraction" => format!("{:.2}%", v * 100.0),
        "ms" => {
            if v >= 10_000.0 {
                format!("{:.1} s", v / 1000.0)
            } else {
                format!("{v:.1} ms")
            }
        }
        "bytes" => {
            if v >= 1e9 {
                format!("{:.2} GB", v / 1e9)
            } else if v >= 1e6 {
                format!("{:.2} MB", v / 1e6)
            } else if v >= 1e3 {
                format!("{:.1} kB", v / 1e3)
            } else {
                format!("{v:.0} B")
            }
        }
        "s" => format!("{v:.2} s"),
        "ops/s" => format!("{v:.1}/s"),
        "cost units" => format!("{v:.4}"),
        _ => {
            if v.fract() == 0.0 {
                format!("{v:.0}")
            } else {
                format!("{v:.2}")
            }
        }
    }
}

fn fmt_stat(m: crate::sim::stats::MetricId, s: &crate::sim::stats::Stat) -> String {
    use crate::sim::stats::Obs;
    match s.summary_obs() {
        Obs::Infinite => "∞ (not recovered)".into(),
        Obs::Missing(_) => "n/a".into(),
        Obs::Value(v) => match s.std_dev {
            Some(sd) if sd > 0.0 => format!("{} ±{}", fmt_value(m, v), fmt_value(m, sd)),
            _ => fmt_value(m, v),
        },
    }
}

fn sparkline(values: &[u64], width: usize) -> String {
    const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    if values.is_empty() {
        return String::new();
    }
    let max = *values.iter().max().unwrap();
    let chunk = values.len().div_ceil(width).max(1);
    values
        .chunks(chunk)
        .map(|c| {
            let v = *c.iter().max().unwrap();
            if max == 0 || v == 0 {
                ' '
            } else {
                BARS[((v as f64 / max as f64) * 7.0).round() as usize]
            }
        })
        .collect()
}

pub fn render_comparison(r: &crate::compare::ComparisonReport) -> String {
    use crate::sim::stats::MetricId;
    let mut out = String::new();
    let w = &r.request.workload;
    let _ = writeln!(out, "Problem  : {}", r.request.problem.name);
    let _ = writeln!(
        out,
        "Workload : {} (seed {}, {} repetition(s), common random numbers)",
        w.name, w.seed, w.repetitions
    );
    let _ = writeln!(out, "Engine   : {}", r.engine_version);
    let _ = writeln!(
        out,
        "Note     : modeled estimates under the declared workload, not production benchmarks."
    );
    let letters: Vec<String> = (0..r.designs.len())
        .map(|i| ((b'A' + i as u8) as char).to_string())
        .collect();
    let _ = writeln!(out, "\nSimulated designs (verified only):");
    for (l, d) in letters.iter().zip(&r.designs) {
        let _ = writeln!(out, "  [{l}] {:<34} {} — {}", d.id, d.label, d.role);
    }
    for s in &r.skipped {
        let _ = writeln!(out, "  [-] {:<34} not simulated: {}", s.id, s.reason);
    }

    let objective_metrics: Vec<MetricId> = r.pareto.objectives.iter().map(|o| o.metric).collect();
    let mut rows: Vec<MetricId> = objective_metrics.clone();
    for m in MetricId::ALL {
        if !rows.contains(&m) {
            rows.push(m);
        }
    }
    let colw = 20;
    let _ = write!(out, "\n{:<28}", "metric (★ = objective)");
    for l in &letters {
        let _ = write!(out, "{:>colw$}", format!("[{l}]"));
    }
    let _ = writeln!(out);
    for m in rows {
        let star = if objective_metrics.contains(&m) {
            "★ "
        } else {
            "  "
        };
        let _ = write!(out, "{star}{:<26}", m.key());
        for d in &r.designs {
            let _ = write!(out, "{:>colw$}", fmt_stat(m, &d.simulation.summary[&m]));
        }
        let _ = writeln!(out);
    }

    let _ = writeln!(out, "\nOutages and recovery (first repetition):");
    for (l, d) in letters.iter().zip(&r.designs) {
        let run = &d.simulation.runs[0];
        let _ = writeln!(
            out,
            "  [{l}] offered {}, accepted {}, rejected {} (unavailable {}, timeout {}, storage {}), unfinished {}",
            run.offered,
            run.accepted,
            run.rejected.total(),
            run.rejected.unavailable,
            run.rejected.timeout,
            run.rejected.storage_full,
            run.unfinished.not_converged
        );
        for rec in &run.recoveries {
            let _ = writeln!(
                out,
                "      {} outage {:.0}–{:.0} s: accepted {} during it, backlog peak {}, {}",
                rec.resource,
                rec.start_s,
                rec.end_s,
                rec.accepted_during_outage,
                rec.peak_backlog,
                match (rec.status, rec.recovery_s) {
                    (crate::sim::stats::RecoveryStatus::Recovered, Some(s)) =>
                        format!("recovered {s:.2} s after the outage"),
                    (crate::sim::stats::RecoveryStatus::RecoveredAfterArrivalsStopped, Some(s)) =>
                        format!(
                            "NON-DRAINING under continuing arrivals (cleared {s:.2} s after the outage, only once arrivals stopped)"
                        ),
                    _ => "NOT RECOVERED by the end of the simulation".into(),
                }
            );
        }
        let series: Vec<u64> = run
            .series
            .iter()
            .map(|s| s.publication_backlog + s.materialization_backlog)
            .collect();
        if series.iter().any(|&v| v > 0) {
            let _ = writeln!(
                out,
                "      backlog |{}| peak {} over {:.0} s",
                sparkline(&series, 60),
                series.iter().max().unwrap(),
                w.end_s()
            );
        }
        if let Some(a) = &d.simulation.analytic {
            let _ = writeln!(
                out,
                "      analytic: backlog λ·d = {:.0} (simulated peak {}); clearance {} (simulated {})",
                a.expected_backlog,
                a.simulated_backlog,
                a.expected_clearance_s.map_or(
                    "∞: μ ≤ λ, cannot drain under continuing arrivals".into(),
                    |c| format!("{c:.2} s")
                ),
                a.simulated_recovery_s
                    .map_or("not recovered".into(), |s| format!("{s:.2} s"))
            );
        }
    }

    let id_letter = |id: &str| -> String {
        r.designs
            .iter()
            .position(|d| d.id == id)
            .map_or(id.to_string(), |i| format!("[{}]", letters[i]))
    };
    let _ = writeln!(out, "\nPareto frontier over the ★ objectives:");
    for (m, why) in &r.pareto.not_applicable {
        let _ = writeln!(out, "  not applicable here, left out: {} ({why})", m.key());
    }
    for f in &r.pareto.frontier {
        let _ = writeln!(out, "  {} {f}", id_letter(f));
    }
    for d in &r.pareto.dominated {
        let by: Vec<String> = d.dominated_by.iter().map(|b| id_letter(b)).collect();
        let _ = writeln!(
            out,
            "  dominated: {} {} (by {})",
            id_letter(&d.id),
            d.id,
            by.join(", ")
        );
    }
    let mut seen = Vec::new();
    for i in &r.pareto.incomparable {
        let key = (i.metric, i.reason.clone());
        if !seen.contains(&key) {
            let _ = writeln!(
                out,
                "  incomparable on {}: {} (so no dominance is claimed through it)",
                i.metric.key(),
                i.reason
            );
            seen.push(key);
        }
    }
    if let Some(rk) = &r.ranking {
        let _ = writeln!(
            out,
            "\nWeighted ranking of the frontier ({})",
            rk.normalization
        );
        let ws: Vec<String> = rk
            .weights
            .iter()
            .map(|(m, w)| format!("{} {:.0}%", m.key(), w * 100.0))
            .collect();
        let _ = writeln!(out, "  weights: {}", ws.join(", "));
        for s in &rk.scores {
            match s.score {
                Some(v) => {
                    let _ = writeln!(out, "  {:.3}  {} {}", v, id_letter(&s.id), s.id);
                }
                None => {
                    let _ = writeln!(
                        out,
                        "  —      {} {} not scored: {}",
                        id_letter(&s.id),
                        s.id,
                        s.excluded_reason.as_deref().unwrap_or("")
                    );
                }
            }
        }
    }
    let _ = writeln!(
        out,
        "\nSensitivity to priorities (winner among the frontier):"
    );
    for p in &r.priority_sensitivity {
        let names: Vec<String> = p
            .winners
            .iter()
            .map(|w| format!("{} {w}", id_letter(w)))
            .collect();
        let _ = writeln!(
            out,
            "  {:<40} {}{}",
            p.emphasis,
            if names.is_empty() {
                "none".into()
            } else {
                names.join(" = ")
            },
            if names.len() > 1 { "  (tie)" } else { "" }
        );
    }
    if !r.workload_sensitivity.is_empty() {
        let _ = writeln!(out, "\nSensitivity to workload and outages:");
        for v in &r.workload_sensitivity {
            let f: Vec<String> = v.frontier.iter().map(|x| id_letter(x)).collect();
            let _ = writeln!(
                out,
                "  {:<44} frontier {}{}   equal-weight winner {}",
                v.variant,
                f.join(" "),
                if v.frontier_changed { " (CHANGED)" } else { "" },
                if v.equal_weight_winners.is_empty() {
                    "none".into()
                } else {
                    v.equal_weight_winners
                        .iter()
                        .map(|w| id_letter(w))
                        .collect::<Vec<_>>()
                        .join(" = ")
                }
            );
        }
    }
    out
}
