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
//!
//! The main verdict (`judge`) rests on the ablation: a property that holds with every
//! hypothesis is VERIFIED when every hypothesis it may need has a source, CONDITIONAL
//! while one has none, and REJECTED when the sources contradict one it needs. The worst
//! case, every hypothesis withdrawn, is reported beside it as information.

use crate::evidence::Evidence;
use crate::hypotheses::Hypothesis;
use crate::protocol::Protocol;
use crate::spec::{Problem, Tri};
use crate::verify::{
    CandidateReport, CapabilityFinding, Counterexample, Exploration, PropId, Verdict, verify,
};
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
    /// The documented exceptions applied in every run, such as `LIV-01 except
    /// relay_gives_up`: each property is checked without the behaviors its own name.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub exceptions: Vec<String>,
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
    ablate_with(p, design, pairs, &[]).0
}

/// The ablation, the baseline report, and the reports of `extra` problems verified in
/// the same parallel batch.
fn ablate_with(
    p: &Problem,
    design: &Protocol,
    pairs: bool,
    extra: &[Problem],
) -> (AblationReport, CandidateReport, Vec<CandidateReport>) {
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
    let mut problems: Vec<Problem> = withouts
        .iter()
        .map(|w| {
            let mut q = base.clone();
            for h in w {
                q.assumes.remove(h);
            }
            q
        })
        .collect();
    problems.extend(extra.iter().cloned());
    let mut reports = verify_all(&problems, design);
    let extra_reports = reports.split_off(withouts.len());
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

    let report = AblationReport {
        design: design.id.clone(),
        problem: p.name.clone(),
        hypotheses,
        not_applicable,
        exceptions: p
            .exceptions
            .iter()
            .filter(|x| x.behavior.in_design(design))
            .map(|x| x.name())
            .collect(),
        rows,
        pairs_checked: pairs,
        joint,
        runs,
    };
    let baseline = reports.swap_remove(0);
    (report, baseline, extra_reports)
}

// ------------------------------------------------------------------------- judgement

/// What the sources say about a hypothesis a property may need.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Support {
    /// The problem cites a source for it (`evidence["assumes.<name>"]`).
    Sourced,
    /// Neither a source nor a contradiction.
    Unsourced,
    /// The problem cites what contradicts it (`contradicted_by`).
    Contradicted,
}

/// A hypothesis a property may need, and what supports it.
#[derive(Clone, Debug, Serialize)]
pub struct Premise {
    /// One hypothesis, or two when the property needs either of them (a joint violation).
    pub hypotheses: Vec<Hypothesis>,
    /// Why it may be needed: `needed` (a counterexample without it), `inconclusive` (the
    /// run without it reached its budget) or `unmodeled` (Keel cannot tell).
    pub need: Need,
    pub support: Support,
    /// The sources when sourced, what contradicts it when contradicted.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<Evidence>,
    /// For a joint premise: the hypotheses of the pair that the sources contradict, and so
    /// no longer exclude the trace; `hypotheses` keeps the one left.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub contradicted: Vec<Hypothesis>,
    /// For a needed premise: the violation without it, and its trace.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub violation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counterexample: Option<Counterexample>,
}

impl Premise {
    /// `assumes.a`, or `assumes.a or assumes.b`.
    pub fn name(&self) -> String {
        self.hypotheses
            .iter()
            .map(|h| format!("assumes.{}", h.key()))
            .collect::<Vec<_>>()
            .join(" or ")
    }
}

/// What decides a property's main verdict.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Cause {
    /// Every premise has a source (or there is none).
    Sourced,
    /// The verdict with every hypothesis asserted: it is not verified even then.
    EveryHypothesis,
    /// A premise has no source.
    UnsourcedPremise,
    /// The sources contradict a premise: REJECTED when it is needed, UNKNOWN when Keel
    /// does not model it, INCONCLUSIVE when the run without it reached its budget.
    ContradictedPremise,
}

#[derive(Clone, Debug, Serialize)]
pub struct JudgedProperty {
    pub property: PropId,
    pub title: String,
    pub verdict: Verdict,
    pub cause: Cause,
    pub detail: String,
    /// The hypotheses the property may need, with their support.
    pub premises: Vec<Premise>,
    /// For a VERIFIED property: its sourced premises, and the capabilities and failures
    /// it holds under.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counterexample: Option<Counterexample>,
    /// The documented exceptions applied: the property was checked without the behaviors
    /// they name. One without a source is a premise without a source.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub exceptions: Vec<AppliedException>,
}

/// A documented exception applied to a property, and what supports it.
#[derive(Clone, Debug, Serialize)]
pub struct AppliedException {
    /// The behavior set aside, such as `relay_gives_up`.
    pub behavior: String,
    /// The traces it accepts.
    pub accepts: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// `sourced` or `unsourced` (an exception is never contradicted: it is a choice).
    pub support: Support,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<Evidence>,
}

impl AppliedException {
    pub fn name(&self) -> String {
        format!("exception.{}", self.behavior)
    }
}

fn applied_exceptions(p: &Problem, design: &Protocol, id: PropId) -> Vec<AppliedException> {
    crate::exceptions::applied(p, design, id)
        .into_iter()
        .map(|x| AppliedException {
            behavior: x.behavior.key().into(),
            accepts: x.behavior.statement().into(),
            description: x.description.clone(),
            support: if x.sources.is_empty() {
                Support::Unsourced
            } else {
                Support::Sourced
            },
            sources: x.sources.clone(),
        })
        .collect()
}

/// The design with every hypothesis withdrawn: information, not the verdict.
#[derive(Clone, Debug, Serialize)]
pub struct WorstCase {
    pub verdict: Verdict,
    pub rejected: Vec<PropId>,
    pub states: usize,
    pub complete: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Judgement {
    pub design: String,
    pub problem: String,
    /// The main verdict, computed on the ablation.
    pub verdict: Verdict,
    pub reasons: Vec<String>,
    pub properties: Vec<JudgedProperty>,
    /// The union of the verified properties' `depends_on`, then the model's bounds.
    pub depends_on: Vec<String>,
    pub worst_case: WorstCase,
    pub capabilities: Vec<CapabilityFinding>,
    /// The baseline exploration (every hypothesis asserted).
    pub exploration: Exploration,
    pub assumptions: Vec<String>,
    pub ablation: AblationReport,
}

fn support(p: &Problem, h: Hypothesis) -> (Support, Vec<Evidence>) {
    if let Some(items) = p.contradicted_by.get(&h).filter(|e| !e.is_empty()) {
        return (Support::Contradicted, items.clone());
    }
    match p
        .evidence
        .get(&format!("assumes.{}", h.key()))
        .filter(|e| !e.is_empty())
    {
        Some(items) => (Support::Sourced, items.clone()),
        None => (Support::Unsourced, Vec::new()),
    }
}

fn rank(v: Verdict) -> u8 {
    match v {
        Verdict::Verified | Verdict::NotEvaluated => 0,
        Verdict::Conditional => 1,
        Verdict::Inconclusive => 2,
        Verdict::Unknown => 3,
        Verdict::Rejected => 4,
    }
}

/// The main verdict of `design`: the ablation (pairs included) decides what each property
/// needs, and the problem's sources (`evidence["assumes.<name>"]`, `contradicted_by`)
/// decide whether it may rest on it. The problem's own `assumes` plays no part.
pub fn judge(p: &Problem, design: &Protocol) -> Judgement {
    let mut worst = p.clone();
    worst.assumes.clear();
    let (ablation, baseline, extra) = ablate_with(p, design, true, &[worst]);
    let worst = &extra[0];
    let worst_case = WorstCase {
        verdict: worst.verdict,
        rejected: worst
            .properties
            .iter()
            .filter(|x| x.verdict == Verdict::Rejected)
            .map(|x| x.id)
            .collect(),
        states: worst.exploration.states,
        complete: worst.exploration.complete,
    };

    let mut properties = Vec::new();
    for row in &ablation.rows {
        let base = baseline.properties.iter().find(|x| x.id == row.property);
        let exceptions = applied_exceptions(p, design, row.property);
        let excepting = if exceptions.is_empty() {
            String::new()
        } else {
            format!(
                " (checked without its exceptions: {})",
                exceptions
                    .iter()
                    .map(|x| x.behavior.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        if let Some(x) = base.filter(|x| x.verdict != Verdict::Verified) {
            properties.push(JudgedProperty {
                property: x.id,
                title: x.title.clone(),
                verdict: x.verdict,
                cause: Cause::EveryHypothesis,
                detail: format!("with every hypothesis asserted{excepting}: {}", x.detail),
                premises: Vec::new(),
                depends_on: Vec::new(),
                counterexample: x.counterexample.clone(),
                exceptions,
            });
            continue;
        }
        let mut premises: Vec<Premise> = row
            .cells
            .iter()
            .filter(|c| matches!(c.need, Need::Needed | Need::Inconclusive | Need::Unmodeled))
            .map(|c| {
                let (support, evidence) = support(p, c.hypothesis);
                Premise {
                    hypotheses: vec![c.hypothesis],
                    need: c.need,
                    support,
                    evidence,
                    contradicted: Vec::new(),
                    violation: c.violation.clone(),
                    counterexample: c.counterexample.clone(),
                }
            })
            .collect();
        for j in ablation.joint.iter().filter(|j| j.property == row.property) {
            // Either hypothesis excludes the trace. A contradicted one no longer does: the
            // premise is the one left, with its own support; both contradicted, it fails.
            let sides: Vec<(Hypothesis, Support, Vec<Evidence>)> = j
                .hypotheses
                .iter()
                .map(|&h| {
                    let (s, e) = support(p, h);
                    (h, s, e)
                })
                .collect();
            let contradicted: Vec<Hypothesis> = sides
                .iter()
                .filter(|x| x.1 == Support::Contradicted)
                .map(|x| x.0)
                .collect();
            let left: Vec<&(Hypothesis, Support, Vec<Evidence>)> = sides
                .iter()
                .filter(|x| x.1 != Support::Contradicted)
                .collect();
            let (hypotheses, support, evidence, contradicted) = if left.is_empty() {
                (
                    j.hypotheses.to_vec(),
                    Support::Contradicted,
                    sides.iter().flat_map(|x| x.2.clone()).collect(),
                    Vec::new(),
                )
            } else if let Some(x) = left.iter().find(|x| x.1 == Support::Sourced) {
                let kept = if contradicted.is_empty() {
                    j.hypotheses.to_vec()
                } else {
                    vec![x.0]
                };
                (kept, Support::Sourced, x.2.clone(), contradicted)
            } else {
                (
                    left.iter().map(|x| x.0).collect(),
                    Support::Unsourced,
                    Vec::new(),
                    contradicted,
                )
            };
            premises.push(Premise {
                hypotheses,
                need: Need::Needed,
                support,
                evidence,
                contradicted,
                violation: Some(j.violation.clone()),
                counterexample: j.counterexample.clone(),
            });
        }
        if base.is_none() && premises.is_empty() {
            continue;
        }

        let contradicted = |need: Need| {
            premises
                .iter()
                .find(|x| x.support == Support::Contradicted && x.need == need)
        };
        let cite = |x: &Premise| {
            x.evidence
                .iter()
                .map(crate::evidence::describe)
                .collect::<Vec<_>>()
                .join("; ")
        };
        let unsourced: Vec<String> = premises
            .iter()
            .filter(|x| x.support == Support::Unsourced)
            .map(Premise::name)
            .chain(
                exceptions
                    .iter()
                    .filter(|x| x.support == Support::Unsourced)
                    .map(AppliedException::name),
            )
            .collect();
        let (verdict, cause, detail, counterexample) = if let Some(x) = contradicted(Need::Needed) {
            (
                Verdict::Rejected,
                Cause::ContradictedPremise,
                format!(
                    "needs {}, which the sources contradict ({}); without it{excepting}: {}",
                    x.name(),
                    cite(x),
                    x.violation.as_deref().unwrap_or("")
                ),
                x.counterexample.clone(),
            )
        } else if let Some(x) = contradicted(Need::Unmodeled) {
            (
                Verdict::Unknown,
                Cause::ContradictedPremise,
                format!(
                    "contradicted premise: may need {}, which the sources contradict ({}); Keel does not model what happens without it, so it cannot show the violation",
                    x.name(),
                    cite(x)
                ),
                None,
            )
        } else if let Some(x) = contradicted(Need::Inconclusive) {
            (
                Verdict::Inconclusive,
                Cause::ContradictedPremise,
                format!(
                    "may need {}, which the sources contradict ({}); the run without it reached its budget",
                    x.name(),
                    cite(x)
                ),
                None,
            )
        } else if !unsourced.is_empty() {
            (
                Verdict::Conditional,
                Cause::UnsourcedPremise,
                format!(
                    "holds with every hypothesis{excepting}; rests on premises without a source: {}",
                    unsourced.join(", ")
                ),
                None,
            )
        } else {
            (
                Verdict::Verified,
                Cause::Sourced,
                if premises.is_empty() {
                    format!(
                        "holds with every hypothesis withdrawn one at a time (and in pairs){excepting}"
                    )
                } else {
                    format!("holds with every hypothesis{excepting}; each premise has a source")
                },
                None,
            )
        };
        let mut depends_on = Vec::new();
        if verdict == Verdict::Verified {
            depends_on.extend(premises.iter().map(Premise::name));
            if let Some(x) = base {
                depends_on.extend(
                    x.depends_on
                        .iter()
                        .filter(|d| !d.starts_with("assumes."))
                        .cloned(),
                );
            }
        }
        properties.push(JudgedProperty {
            property: row.property,
            title: row.title.clone(),
            verdict,
            cause,
            detail,
            premises,
            depends_on,
            counterexample,
            exceptions,
        });
    }

    let mut verdict = Verdict::Verified;
    let mut reasons = Vec::new();
    let mut demote = |v: Verdict, why: String| {
        if rank(v) > rank(verdict) {
            verdict = v;
        }
        reasons.push(why);
    };
    if !p.allowed_authorities.contains(&design.authority) {
        demote(
            Verdict::Rejected,
            format!(
                "authority '{}' is not allowed by the problem",
                design.authority.label()
            ),
        );
    }
    for f in &baseline.capabilities {
        match f.declared {
            Tri::No => demote(
                Verdict::Rejected,
                format!(
                    "requires {} (for {}), declared unavailable",
                    f.capability.label(),
                    f.needed_for
                ),
            ),
            Tri::Unknown => demote(
                Verdict::Conditional,
                format!(
                    "requires {} (for {}), availability unknown",
                    f.capability.label(),
                    f.needed_for
                ),
            ),
            Tri::Yes => {}
        }
    }
    for x in &properties {
        if !matches!(x.verdict, Verdict::Verified | Verdict::NotEvaluated) {
            let tag = match x.cause {
                Cause::ContradictedPremise => " (contradicted premise)",
                Cause::UnsourcedPremise => " (premise without a source)",
                _ => "",
            };
            demote(
                x.verdict,
                format!(
                    "{} {} {}{tag}: {}",
                    x.property.code(),
                    x.title,
                    x.verdict.label(),
                    x.detail
                ),
            );
        }
    }
    let mut depends_on: Vec<String> = Vec::new();
    for x in properties.iter().filter(|x| x.verdict == Verdict::Verified) {
        for d in &x.depends_on {
            if !depends_on.contains(d) {
                depends_on.push(d.clone());
            }
        }
    }
    depends_on.sort();
    if let Some(b) = baseline.depends_on.last() {
        depends_on.push(b.clone());
    }

    Judgement {
        design: design.id.clone(),
        problem: p.name.clone(),
        verdict,
        reasons,
        properties,
        depends_on,
        worst_case,
        capabilities: baseline.capabilities.clone(),
        exploration: baseline.exploration.clone(),
        assumptions: baseline.assumptions.clone(),
        ablation,
    }
}

/// Plain-text main verdict: each property with what it rests on, then the worst case.
pub fn render_judgement(j: &Judgement, traces: bool) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Design  : {}", j.design);
    let _ = writeln!(out, "Problem : {}", j.problem);
    let _ = writeln!(out, "Verdict : {}", j.verdict.label());
    // Property reasons are shown with each property below.
    for r in j
        .reasons
        .iter()
        .filter(|r| !PropId::ALL.iter().any(|id| r.starts_with(id.code())))
    {
        let _ = writeln!(out, "  - {r}");
    }
    let _ = writeln!(
        out,
        "\nFrom the ablation: a property that holds with every hypothesis is VERIFIED when\n\
         each hypothesis it may need has a source, CONDITIONAL while one has none, and\n\
         REJECTED when the sources contradict one it needs.\n"
    );
    for x in &j.properties {
        let _ = writeln!(
            out,
            "{} {:<13} {}{}",
            x.property.code(),
            short(x.verdict),
            x.title,
            if x.cause == Cause::ContradictedPremise {
                "  [contradicted premise]"
            } else {
                ""
            }
        );
        if x.verdict != Verdict::Verified || x.premises.is_empty() {
            let _ = writeln!(out, "    {}", x.detail);
        }
        for m in &x.premises {
            let support = match m.support {
                Support::Sourced => "source",
                Support::Unsourced => "NO SOURCE",
                Support::Contradicted => "CONTRADICTED",
            };
            let _ = writeln!(
                out,
                "    rests on {} [{}, {}]",
                m.name(),
                m.need.label(),
                support
            );
            if !m.contradicted.is_empty() {
                let keys: Vec<String> = m.contradicted.iter().map(|h| h.key()).collect();
                let _ = writeln!(
                    out,
                    "        (its pair's {} is contradicted)",
                    keys.join(", ")
                );
            }
            for e in &m.evidence {
                let _ = writeln!(out, "        {}", crate::evidence::describe(e));
            }
        }
        for m in &x.exceptions {
            let support = match m.support {
                Support::Sourced => "source",
                _ => "NO SOURCE",
            };
            let _ = writeln!(
                out,
                "    exception {} [{}]: accepts that {}",
                m.behavior, support, m.accepts
            );
            if let Some(d) = &m.description {
                let _ = writeln!(out, "        {d}");
            }
            for e in &m.sources {
                let _ = writeln!(out, "        {}", crate::evidence::describe(e));
            }
        }
        if traces && x.verdict == Verdict::Rejected {
            render_trace(&mut out, x.counterexample.as_ref());
        }
    }
    let _ = writeln!(out, "\nDepends on: {}", j.depends_on.join(", "));
    let rejected: Vec<&str> = j.worst_case.rejected.iter().map(|id| id.code()).collect();
    let _ = writeln!(
        out,
        "\nWorst case (every hypothesis withdrawn; information, not the verdict): {}{}, {} states{}",
        j.worst_case.verdict.label(),
        if rejected.is_empty() {
            String::new()
        } else {
            format!(" ({})", rejected.join(", "))
        },
        j.worst_case.states,
        if j.worst_case.complete {
            ""
        } else {
            " (budget reached)"
        }
    );
    let _ = writeln!(
        out,
        "Baseline (every hypothesis asserted): {} states{}; {} ablation runs.",
        j.exploration.states,
        if j.exploration.complete {
            ""
        } else {
            " (budget reached)"
        },
        j.ablation.runs.len()
    );
    out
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
    if !r.exceptions.is_empty() {
        let _ = writeln!(
            out,
            "Documented exceptions (each property checked without them): {}",
            r.exceptions.join(", ")
        );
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
        Some(Counterexample::Liveness {
            prefix,
            cycle,
            until,
            ..
        }) => {
            for s in prefix.iter().skip(1) {
                let _ = writeln!(out, "      - {}", s.action);
            }
            for s in cycle {
                let _ = writeln!(out, "      ↻ {}", s.action);
            }
            for u in until {
                let _ = writeln!(
                    out,
                    "      … in the real system, only until an excepted behavior ends it: {u}"
                );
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
