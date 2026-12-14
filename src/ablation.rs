//! Hypothesis ablation: which hypotheses does each property of a design need?
//!
//! The baseline asserts every hypothesis. Each applicable hypothesis is then withdrawn on
//! its own, the others still asserted, and the design verified again. Withdrawing one
//! hypothesis changes nothing else, so a property that was VERIFIED and is now REJECTED
//! needs that hypothesis, and the counterexample shows the trace it excluded.
//!
//! A hypothesis Keel does not model (`Hypothesis::modeled` is false) has no worst case to
//! explore: without it, the properties it can affect are UNKNOWN by construction. Such a
//! cell is reported as `unmodeled`, neither shown necessary nor shown unnecessary.

use crate::hypotheses::Hypothesis;
use crate::protocol::Protocol;
use crate::spec::Problem;
use crate::verify::{Counterexample, PropId, Verdict, verify};
use serde::Serialize;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};

/// What withdrawing one hypothesis does to one property.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Need {
    /// REJECTED without the hypothesis: the counterexample is the trace it excluded.
    Needed,
    /// Still VERIFIED without it.
    NotNeeded,
    /// The exploration reached its budget without a counterexample.
    Inconclusive,
    /// UNKNOWN: the hypothesis is not modeled, so Keel cannot tell.
    Unmodeled,
    /// The property does not hold even with every hypothesis: there is nothing to ablate.
    FailsAnyway,
}

impl Need {
    pub fn label(self) -> &'static str {
        match self {
            Need::Needed => "needed",
            Need::NotNeeded => "-",
            Need::Inconclusive => "INCONCLUSIVE",
            Need::Unmodeled => "unmodeled",
            Need::FailsAnyway => "n/a",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Cell {
    pub hypothesis: Hypothesis,
    pub need: Need,
    /// The property's verdict without the hypothesis (`None`: not checked then).
    pub verdict: Option<Verdict>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counterexample: Option<Counterexample>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub violation: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Row {
    pub property: PropId,
    pub title: String,
    /// The verdict with every hypothesis asserted (`None`: not checked then, because
    /// nothing can violate it; it is checked once a hypothesis is withdrawn).
    pub baseline: Option<Verdict>,
    pub cells: Vec<Cell>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Run {
    /// The hypotheses withdrawn: none for the baseline, one, or a pair.
    pub without: Vec<Hypothesis>,
    pub verdict: Verdict,
    pub states: usize,
    pub complete: bool,
}

/// A property that holds without either hypothesis of a pair, but not without both: a
/// trace that needs the two exclusions lifted together (a commit whose response is lost
/// *and* that a retry commits again, for instance).
#[derive(Clone, Debug, Serialize)]
pub struct Joint {
    pub property: PropId,
    pub hypotheses: [Hypothesis; 2],
    pub violation: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counterexample: Option<Counterexample>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AblationReport {
    pub design: String,
    pub problem: String,
    /// The hypotheses that apply to this design, in the order of the columns.
    pub hypotheses: Vec<Hypothesis>,
    /// Hypotheses that do not apply to the design: withdrawing them changes nothing.
    pub not_applicable: Vec<Hypothesis>,
    pub rows: Vec<Row>,
    /// Whether pairs of modeled hypotheses were withdrawn too.
    pub pairs_checked: bool,
    /// Violations that need a pair withdrawn, neither hypothesis being needed alone.
    pub joint: Vec<Joint>,
    pub runs: Vec<Run>,
}

/// Verifies `design` with every hypothesis asserted, then once per applicable hypothesis
/// with that one withdrawn and, with `pairs`, once per pair of applicable modeled
/// hypotheses. The problem's own `assumes` is ignored; everything else in it (bounds,
/// failures, capabilities) is kept. Triples and beyond are not tried.
pub fn ablate(p: &Problem, design: &Protocol, pairs: bool) -> AblationReport {
    let mut base = p.clone();
    base.assumes = Hypothesis::ALL.into_iter().collect();
    let (hypotheses, not_applicable): (Vec<Hypothesis>, Vec<Hypothesis>) = Hypothesis::ALL
        .into_iter()
        .partition(|h| h.applies(&base, design));

    let mut withouts: Vec<Vec<Hypothesis>> = vec![Vec::new()];
    withouts.extend(hypotheses.iter().map(|h| vec![*h]));
    if pairs {
        let modeled: Vec<Hypothesis> = hypotheses.iter().copied().filter(|h| h.modeled()).collect();
        for (i, a) in modeled.iter().enumerate() {
            for b in &modeled[i + 1..] {
                withouts.push(vec![*a, *b]);
            }
        }
    }
    let problems: Vec<Problem> = withouts
        .iter()
        .map(|w| {
            let mut q = base.clone();
            for h in w {
                q.assumes.remove(h);
            }
            q
        })
        .collect();
    let reports = verify_all(&problems, design);
    let baseline = &reports[0];
    let singles = &reports[1..=hypotheses.len()];

    let mut ids: Vec<PropId> = Vec::new();
    for r in &reports {
        for x in &r.properties {
            if !ids.contains(&x.id) {
                ids.push(x.id);
            }
        }
    }
    ids.sort_by_key(|id| PropId::ALL.iter().position(|x| x == id));

    let verdict_of = |r: &crate::verify::CandidateReport, id: PropId| {
        r.properties.iter().find(|x| x.id == id).map(|x| x.verdict)
    };
    // Holds at baseline: VERIFIED, or not checked because nothing can violate it then.
    let holds = |id: PropId| matches!(verdict_of(baseline, id), None | Some(Verdict::Verified));

    let rows: Vec<Row> = ids
        .iter()
        .map(|&id| {
            let base_verdict = verdict_of(baseline, id);
            let title = reports
                .iter()
                .flat_map(|r| &r.properties)
                .find(|x| x.id == id)
                .map(|x| x.title.clone())
                .unwrap_or_default();
            let cells = hypotheses
                .iter()
                .zip(singles)
                .map(|(h, r)| {
                    let x = r.properties.iter().find(|x| x.id == id);
                    let verdict = x.map(|x| x.verdict);
                    let need = match (holds(id), base_verdict, verdict) {
                        (true, _, Some(Verdict::Rejected)) => Need::Needed,
                        (true, _, Some(Verdict::Unknown)) => Need::Unmodeled,
                        (true, _, Some(Verdict::Inconclusive)) => Need::Inconclusive,
                        (true, _, _) => Need::NotNeeded,
                        (false, Some(Verdict::Inconclusive), _) => Need::Inconclusive,
                        (false, _, _) => Need::FailsAnyway,
                    };
                    let (counterexample, violation) = match (need, x) {
                        (Need::Needed, Some(x)) => {
                            (x.counterexample.clone(), Some(x.detail.clone()))
                        }
                        _ => (None, None),
                    };
                    Cell {
                        hypothesis: *h,
                        need,
                        verdict,
                        counterexample,
                        violation,
                    }
                })
                .collect();
            Row {
                property: id,
                title,
                baseline: base_verdict,
                cells,
            }
        })
        .collect();

    let mut joint = Vec::new();
    for (w, r) in withouts.iter().zip(&reports).skip(1 + hypotheses.len()) {
        for row in &rows {
            if !holds(row.property) {
                continue;
            }
            let alone = |h: Hypothesis| {
                row.cells
                    .iter()
                    .find(|c| c.hypothesis == h)
                    .is_some_and(|c| c.need == Need::Needed)
            };
            if alone(w[0]) || alone(w[1]) {
                continue;
            }
            if let Some(x) = r
                .properties
                .iter()
                .find(|x| x.id == row.property && x.verdict == Verdict::Rejected)
            {
                joint.push(Joint {
                    property: row.property,
                    hypotheses: [w[0], w[1]],
                    violation: x.detail.clone(),
                    counterexample: x.counterexample.clone(),
                });
            }
        }
    }

    let runs = withouts
        .into_iter()
        .zip(&reports)
        .map(|(without, r)| Run {
            without,
            verdict: r.verdict,
            states: r.exploration.states,
            complete: r.exploration.complete,
        })
        .collect();

    AblationReport {
        design: design.id.clone(),
        problem: p.name.clone(),
        hypotheses,
        not_applicable,
        rows,
        pairs_checked: pairs,
        joint,
        runs,
    }
}

fn verify_all(problems: &[Problem], design: &Protocol) -> Vec<crate::verify::CandidateReport> {
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(16)
        .min(problems.len().max(1));
    let next = AtomicUsize::new(0);
    let mut all: Vec<_> = std::thread::scope(|scope| {
        let hs: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut local = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= problems.len() {
                            break;
                        }
                        local.push((i, verify(&problems[i], design)));
                    }
                    local
                })
            })
            .collect();
        hs.into_iter()
            .flat_map(|h| h.join().expect("verifier thread panicked"))
            .collect()
    });
    all.sort_by_key(|(i, _)| *i);
    all.into_iter().map(|(_, r)| r).collect()
}

/// Plain-text report: the table, then the counterexample of each needed cell.
pub fn render_text(r: &AblationReport) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Design  : {}", r.design);
    let _ = writeln!(out, "Problem : {}", r.problem);
    let _ = writeln!(
        out,
        "Baseline: every hypothesis asserted; each column withdraws one, the others asserted.\n\
         needed: REJECTED without it (counterexample below); -: still VERIFIED;\n\
         unmodeled: UNKNOWN, Keel cannot tell; n/a: fails even with every hypothesis.\n"
    );
    let _ = writeln!(out, "Columns:");
    for (i, h) in r.hypotheses.iter().enumerate() {
        let _ = writeln!(
            out,
            "  H{:<2} {}{}",
            i + 1,
            h.key(),
            if h.modeled() { "" } else { " (not modeled)" }
        );
    }
    if !r.not_applicable.is_empty() {
        let keys: Vec<String> = r.not_applicable.iter().map(|h| h.key()).collect();
        let _ = writeln!(out, "Not applicable to this design: {}", keys.join(", "));
    }
    let _ = writeln!(out);

    let w = 12;
    let _ = write!(out, "{:<7} {:<13}", "", "baseline");
    for i in 0..r.hypotheses.len() {
        let _ = write!(out, " {:<w$}", format!("H{}", i + 1));
    }
    let _ = writeln!(out);
    for row in &r.rows {
        let base = row.baseline.map_or("not checked", short);
        let _ = write!(out, "{:<7} {:<13}", row.property.code(), base);
        for c in &row.cells {
            let _ = write!(out, " {:<w$}", c.need.label());
        }
        let _ = writeln!(out);
    }

    let _ = writeln!(out, "\nStates explored:");
    for run in &r.runs {
        let name = if run.without.is_empty() {
            "baseline".to_string()
        } else {
            let keys: Vec<String> = run.without.iter().map(|h| h.key()).collect();
            format!("without {}", keys.join(" + "))
        };
        let _ = writeln!(
            out,
            "  {:<62} {:>9}{}  {}",
            name,
            run.states,
            if run.complete {
                ""
            } else {
                " (budget reached)"
            },
            short(run.verdict)
        );
    }

    let needed: Vec<(PropId, String, &str, Option<&Counterexample>)> = r
        .rows
        .iter()
        .flat_map(|row| row.cells.iter().map(move |c| (row, c)))
        .filter(|(_, c)| c.need == Need::Needed)
        .map(|(row, c)| {
            (
                row.property,
                c.hypothesis.key(),
                c.violation.as_deref().unwrap_or(""),
                c.counterexample.as_ref(),
            )
        })
        .collect();
    if !needed.is_empty() {
        let _ = writeln!(
            out,
            "\nCounterexamples (what each needed hypothesis excludes):"
        );
        for (id, h, violation, cx) in needed {
            let _ = writeln!(out, "\n  {} needs {}: {}", id.code(), h, violation);
            render_trace(&mut out, cx);
        }
    }
    if r.pairs_checked {
        if r.joint.is_empty() {
            let _ = writeln!(
                out,
                "\nPairs of modeled hypotheses: no violation needs two withdrawn together."
            );
        } else {
            let _ = writeln!(
                out,
                "\nNeeded together (holds without either, not without both):"
            );
            for j in &r.joint {
                let _ = writeln!(
                    out,
                    "\n  {} needs {} or {}: {}",
                    j.property.code(),
                    j.hypotheses[0].key(),
                    j.hypotheses[1].key(),
                    j.violation
                );
                render_trace(&mut out, j.counterexample.as_ref());
            }
        }
    } else {
        let _ = writeln!(out, "\nPairs of hypotheses not checked.");
    }
    out
}

fn render_trace(out: &mut String, cx: Option<&Counterexample>) {
    match cx {
        Some(Counterexample::Safety { trace, .. }) => {
            for s in trace.iter().skip(1) {
                let _ = writeln!(out, "      - {}", s.action);
            }
        }
        Some(Counterexample::Liveness { prefix, cycle, .. }) => {
            for s in prefix.iter().skip(1) {
                let _ = writeln!(out, "      - {}", s.action);
            }
            for s in cycle {
                let _ = writeln!(out, "      ↻ {}", s.action);
            }
        }
        None => {}
    }
}

/// Verdict names without the qualifier, to keep the table's columns aligned.
fn short(v: Verdict) -> &'static str {
    match v {
        Verdict::Verified => "VERIFIED",
        other => other.label(),
    }
}
