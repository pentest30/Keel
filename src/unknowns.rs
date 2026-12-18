//! Unknowns: which facts nobody knows yet decide the verdict.
//!
//! A model of a running system mixes facts that were checked (in the code, the
//! configuration, the documentation) with facts nobody knows yet: does the consumer
//! deduplicate, does it acknowledge a delivery whose handler failed, can an
//! acknowledgement be lost after the effect, is a capability available. Keel never invents an answer. Instead of stopping at CONDITIONAL, it
//! verifies the design under every combination of answers and reports which unknowns
//! change the verdict, as the shortest tree of questions to ask, and which never change
//! it, so nobody needs to ask them.
//!
//! Capabilities the problem declares unknown are included automatically when the design
//! needs them under some answer. Every combination is verified, at most
//! [`MAX_COMBINATIONS`] of them; the tree only splits on verdicts (VERIFIED, REJECTED,
//! CONDITIONAL, INCONCLUSIVE, UNKNOWN) and lists the reasons of each leaf. A hypothesis
//! (`assumes.<name>`) can be asked too: "does not hold" is the worst case.

use crate::ENGINE_VERSION;
use crate::hypotheses::Hypothesis;
use crate::protocol::{Dedup, Protocol};
use crate::spec::{Capability, Problem, Tri};
use crate::verify::{CandidateReport, Verdict, short_reasons, verify};
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Every combination of answers is verified: 2^n designs for n two-answer facts.
pub const MAX_COMBINATIONS: usize = 256;

/// A fact the team may not know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fact {
    Capability(Capability),
    ClientRetries,
    LostAcks,
    DbRollback,
    BrokerUnavailable,
    JournalUnavailable,
    DedupExpiry,
    AppendDedupWindow,
    MaxCrashes,
    Dedup,
    AcksFailures,
    /// Does a hypothesis hold? "does not hold" is the worst case.
    Assumes(Hypothesis),
}

const FAILURES: [(&str, Fact, &str); 7] = [
    (
        "client_retries",
        Fact::ClientRetries,
        "can a client retry a request after a failure or a crash?",
    ),
    (
        "lost_acks",
        Fact::LostAcks,
        "can a send succeed without its sender recording it, with no crash (a lost acknowledgement, or a failed write of the record)?",
    ),
    (
        "db_rollback",
        Fact::DbRollback,
        "can a local transaction fail and roll back?",
    ),
    (
        "broker_unavailable",
        Fact::BrokerUnavailable,
        "can the broker be unavailable for a while (to the request path, or to a relay)?",
    ),
    (
        "journal_unavailable",
        Fact::JournalUnavailable,
        "can the journal be unavailable to the request path?",
    ),
    (
        "dedup_expiry",
        Fact::DedupExpiry,
        "can a dedup record expire while copies of its event can still arrive?",
    ),
    (
        "append_dedup_window",
        Fact::AppendDedupWindow,
        "is append deduplication limited to a time window?",
    ),
];

fn capability_name(c: Capability) -> String {
    serde_json::to_value(c)
        .ok()
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_default()
}

/// Crashes per run when the answer is "yes": the declared bound, at least one.
fn crash_bound(p: &Problem) -> u8 {
    p.failures.max_crashes.max(1)
}

impl Fact {
    /// `design.dedup`, `design.acks_failures`, `failures.<name>` (including
    /// `failures.max_crashes`) or `capability.<name>`, with the names of the JSON.
    pub fn parse(s: &str) -> Result<Fact, String> {
        match s {
            "design.dedup" => return Ok(Fact::Dedup),
            "design.acks_failures" => return Ok(Fact::AcksFailures),
            "failures.max_crashes" => return Ok(Fact::MaxCrashes),
            _ => {}
        }
        if let Some(name) = s.strip_prefix("failures.") {
            return FAILURES
                .iter()
                .find(|(n, _, _)| *n == name)
                .map(|(_, f, _)| *f)
                .ok_or_else(|| format!("unknown failure '{name}'"));
        }
        if let Some(name) = s.strip_prefix("assumes.") {
            if let Some(why) = crate::hypotheses::retired(name) {
                return Err(why.to_string());
            }
            return Hypothesis::parse(name)
                .map(Fact::Assumes)
                .ok_or_else(|| format!("unknown hypothesis '{name}'"));
        }
        if let Some(name) = s.strip_prefix("capability.") {
            return serde_json::from_value::<Capability>(serde_json::Value::String(name.into()))
                .map(Fact::Capability)
                .map_err(|_| format!("unknown capability '{name}'"));
        }
        Err(format!(
            "unknown fact '{s}': use design.dedup, design.acks_failures, failures.<name>, \
             capability.<name> or assumes.<name>"
        ))
    }

    pub fn id(self) -> String {
        match self {
            Fact::Dedup => "design.dedup".into(),
            Fact::AcksFailures => "design.acks_failures".into(),
            Fact::MaxCrashes => "failures.max_crashes".into(),
            Fact::Capability(c) => format!("capability.{}", capability_name(c)),
            Fact::Assumes(h) => format!("assumes.{}", h.key()),
            f => format!(
                "failures.{}",
                FAILURES
                    .iter()
                    .find(|(_, x, _)| *x == f)
                    .map_or("?", |(n, _, _)| *n)
            ),
        }
    }

    fn question(self, p: &Problem) -> String {
        match self {
            Fact::Dedup => {
                "does the consumer record the operation id with its business effect, atomically?"
                    .into()
            }
            Fact::AcksFailures => {
                "does the consumer acknowledge a delivery even when its handler fails, so the delivery is dropped?"
                    .into()
            }
            Fact::MaxCrashes => format!(
                "can the application, a relay or a consumer crash during a run (up to {} time(s))?",
                crash_bound(p)
            ),
            Fact::Capability(c) => format!("is {} available?", c.label()),
            Fact::Assumes(h) => format!("does this hold? {}", h.statement()),
            f => FAILURES
                .iter()
                .find(|(_, x, _)| *x == f)
                .map_or(String::new(), |(_, _, q)| (*q).into()),
        }
    }

    fn answers(self) -> Vec<String> {
        match self {
            Fact::Capability(_) => vec!["available".into(), "unavailable".into()],
            Fact::Assumes(_) => vec!["holds".into(), "does not hold".into()],
            _ => vec!["no".into(), "yes".into()],
        }
    }

    fn set(self, answer: usize, p: &mut Problem, d: &mut Protocol) {
        let yes = answer == 1;
        let bound = crash_bound(p);
        let f = &mut p.failures;
        match self {
            Fact::Capability(c) => {
                p.capabilities
                    .insert(c, if yes { Tri::No } else { Tri::Yes });
            }
            Fact::ClientRetries => f.client_retries = yes,
            Fact::LostAcks => f.lost_acks = yes,
            Fact::DbRollback => f.db_rollback = yes,
            Fact::BrokerUnavailable => f.broker_unavailable = yes,
            Fact::JournalUnavailable => f.journal_unavailable = yes,
            Fact::DedupExpiry => f.dedup_expiry = yes,
            Fact::AppendDedupWindow => f.append_dedup_window = yes,
            Fact::MaxCrashes => f.max_crashes = if yes { bound } else { 0 },
            Fact::Dedup => d.dedup = if yes { Dedup::Atomic } else { Dedup::None },
            Fact::AcksFailures => d.acks_failures = yes,
            Fact::Assumes(h) => {
                if yes {
                    p.assumes.remove(&h);
                } else {
                    p.assumes.insert(h);
                }
            }
        }
    }
}

/// Every fact that can be asked: the consumer's deduplication and acknowledgement, each
/// failure, each capability.
pub fn all_facts() -> Vec<Fact> {
    let mut out = vec![Fact::Dedup, Fact::AcksFailures, Fact::MaxCrashes];
    out.extend(FAILURES.iter().map(|(_, f, _)| *f));
    out.extend(Capability::ALL.into_iter().map(Fact::Capability));
    out.extend(Hypothesis::ALL.into_iter().map(Fact::Assumes));
    out
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Question {
    /// Letter used in the report.
    pub letter: char,
    pub fact: String,
    pub question: String,
    pub answers: Vec<String>,
    /// Included because the design needs a capability the problem declares unknown.
    pub automatic: bool,
    /// Pairs of combinations that differ only in this answer and get different verdicts.
    pub flips: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Combination {
    /// One answer index per question.
    pub answers: Vec<usize>,
    pub verdict: Verdict,
    /// Broken properties, unavailable capabilities, inconclusive properties.
    pub reasons: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "node", rename_all = "snake_case")]
pub enum Decision {
    /// Every remaining combination gets this verdict.
    Verdict {
        verdict: Verdict,
        reasons: Vec<String>,
        combinations: usize,
    },
    /// Ask this question (index into `questions`); one branch per answer, in order.
    Ask {
        question: usize,
        branches: Vec<Decision>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UnknownsOutcome {
    /// Verified whatever the answers.
    AlwaysVerified,
    /// The answers decide.
    DependsOnAnswers,
    /// Verified under no combination of answers.
    NeverVerified,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UnknownsReport {
    pub engine_version: String,
    pub problem: Problem,
    pub design: String,
    pub questions: Vec<Question>,
    pub combinations: Vec<Combination>,
    /// The shortest tree of questions that settles the verdict.
    pub decision: Decision,
    pub outcome: UnknownsOutcome,
}

/// Full verification of every (problem, design) case, on all cores, in input order.
fn verify_cases(cases: &[(Problem, Protocol)]) -> Vec<CandidateReport> {
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(16)
        .min(cases.len().max(1));
    let next = AtomicUsize::new(0);
    let mut out: Vec<Option<CandidateReport>> = (0..cases.len()).map(|_| None).collect();
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= cases.len() {
                            break done;
                        }
                        let (p, d) = &cases[i];
                        done.push((i, verify(p, d)));
                    }
                })
            })
            .collect();
        for h in handles {
            for (i, r) in h.join().expect("verification thread") {
                out[i] = Some(r);
            }
        }
    });
    out.into_iter()
        .map(|r| r.expect("every case verified"))
        .collect()
}

type Memo = HashMap<Vec<Option<usize>>, (usize, usize, Decision)>;

/// Shortest decision tree (fewest leaves, then least depth, then earliest question) for
/// the combinations matching `partial`.
fn decide(
    partial: &mut Vec<Option<usize>>,
    combos: &[Combination],
    radix: &[usize],
    memo: &mut Memo,
) -> (usize, usize, Decision) {
    if let Some(hit) = memo.get(partial) {
        return hit.clone();
    }
    let members: Vec<&Combination> = combos
        .iter()
        .filter(|c| {
            partial
                .iter()
                .zip(&c.answers)
                .all(|(p, a)| p.is_none_or(|x| x == *a))
        })
        .collect();
    let first = members[0].verdict;
    let result = if members.iter().all(|c| c.verdict == first) {
        let reasons: BTreeSet<String> = members
            .iter()
            .flat_map(|c| c.reasons.iter().cloned())
            .collect();
        (
            1,
            0,
            Decision::Verdict {
                verdict: first,
                reasons: reasons.into_iter().collect(),
                combinations: members.len(),
            },
        )
    } else {
        let mut best: Option<(usize, usize, Decision)> = None;
        for q in 0..radix.len() {
            if partial[q].is_some() {
                continue;
            }
            let mut leaves = 0;
            let mut depth = 0;
            let mut branches = Vec::new();
            for a in 0..radix[q] {
                partial[q] = Some(a);
                let (l, d, tree) = decide(partial, combos, radix, memo);
                partial[q] = None;
                leaves += l;
                depth = depth.max(d + 1);
                branches.push(tree);
            }
            if best
                .as_ref()
                .is_none_or(|(bl, bd, _)| (leaves, depth) < (*bl, *bd))
            {
                best = Some((
                    leaves,
                    depth,
                    Decision::Ask {
                        question: q,
                        branches,
                    },
                ));
            }
        }
        best.expect("a question splits combinations with different verdicts")
    };
    memo.insert(partial.clone(), result.clone());
    result
}

/// Verifies `design` under every combination of answers to `asked` (plus the unknown
/// capabilities it needs) and reports which answers decide the verdict.
pub fn unknowns(p: &Problem, design: &Protocol, asked: &[Fact]) -> Result<UnknownsReport, String> {
    let mut facts: Vec<(Fact, bool)> = Vec::new();
    for f in asked {
        if !facts.iter().any(|(x, _)| x == f) {
            facts.push((*f, false));
        }
    }
    // Capabilities declared unknown that the design needs under some answer.
    let mut variants = vec![design.clone()];
    if asked.contains(&Fact::Dedup) {
        for dedup in [Dedup::None, Dedup::Atomic] {
            let mut d = design.clone();
            d.dedup = dedup;
            variants.push(d);
        }
    }
    let needed: BTreeSet<Capability> = variants
        .iter()
        .flat_map(|d| d.required_capabilities().into_keys())
        .collect();
    for c in needed {
        let fact = Fact::Capability(c);
        if p.capability(c) == Tri::Unknown && !facts.iter().any(|(x, _)| *x == fact) {
            facts.push((fact, true));
        }
    }
    if facts.is_empty() {
        return Err(
            "nothing is unknown: the design needs no capability the problem declares \
                    unknown, and no fact was given with --unknown"
                .into(),
        );
    }
    let radix: Vec<usize> = facts.iter().map(|(f, _)| f.answers().len()).collect();
    let total: usize = radix.iter().product();
    if total > MAX_COMBINATIONS {
        return Err(format!(
            "{total} combinations of answers; at most {MAX_COMBINATIONS} are verified: \
             ask fewer questions at once"
        ));
    }
    // Mixed radix, first question fastest.
    let answers: Vec<Vec<usize>> = (0..total)
        .map(|mut i| {
            radix
                .iter()
                .map(|r| {
                    let a = i % r;
                    i /= r;
                    a
                })
                .collect()
        })
        .collect();
    let cases: Vec<(Problem, Protocol)> = answers
        .iter()
        .map(|ans| {
            let (mut q, mut d) = (p.clone(), design.clone());
            for ((f, _), a) in facts.iter().zip(ans) {
                f.set(*a, &mut q, &mut d);
            }
            (q, d)
        })
        .collect();
    let reports = verify_cases(&cases);
    let combos: Vec<Combination> = answers
        .into_iter()
        .zip(cases.iter().zip(&reports))
        .map(|(answers, ((q, _), r))| Combination {
            answers,
            verdict: r.verdict,
            reasons: short_reasons(q, r),
        })
        .collect();

    let mut stride = vec![1usize; radix.len()];
    for q in 1..radix.len() {
        stride[q] = stride[q - 1] * radix[q - 1];
    }
    let questions: Vec<Question> = facts
        .iter()
        .enumerate()
        .map(|(q, (f, automatic))| {
            let mut flips = 0;
            for (i, c) in combos.iter().enumerate() {
                for other in (c.answers[q] + 1)..radix[q] {
                    let j = i + (other - c.answers[q]) * stride[q];
                    flips += usize::from(combos[j].verdict != c.verdict);
                }
            }
            Question {
                letter: char::from(b'A' + q as u8),
                fact: f.id(),
                question: f.question(p),
                answers: f.answers(),
                automatic: *automatic,
                flips,
            }
        })
        .collect();
    let (_, _, decision) = decide(
        &mut vec![None; radix.len()],
        &combos,
        &radix,
        &mut HashMap::new(),
    );
    let verified = combos
        .iter()
        .filter(|c| c.verdict == Verdict::Verified)
        .count();
    let outcome = if verified == combos.len() {
        UnknownsOutcome::AlwaysVerified
    } else if verified == 0 {
        UnknownsOutcome::NeverVerified
    } else {
        UnknownsOutcome::DependsOnAnswers
    };
    Ok(UnknownsReport {
        engine_version: ENGINE_VERSION.into(),
        problem: p.clone(),
        design: design.signature(),
        questions,
        combinations: combos,
        decision,
        outcome,
    })
}

fn verdict_line(verdict: Verdict, reasons: &[String]) -> String {
    if reasons.is_empty() {
        verdict.label().into()
    } else {
        format!("{}: {}", verdict.label(), reasons.join(", "))
    }
}

fn render_decision(out: &mut String, r: &UnknownsReport, d: &Decision, indent: usize) {
    match d {
        Decision::Verdict {
            verdict, reasons, ..
        } => {
            let _ = writeln!(out, "{}", verdict_line(*verdict, reasons));
        }
        Decision::Ask { question, branches } => {
            let q = &r.questions[*question];
            let _ = writeln!(out, "{}. {}", q.letter, q.question);
            let width = q.answers.iter().map(String::len).max().unwrap_or(0);
            for (answer, branch) in q.answers.iter().zip(branches) {
                let _ = write!(out, "{:indent$}   {answer:width$} -> ", "", indent = indent);
                render_decision(out, r, branch, indent + width + 7);
            }
        }
    }
}

/// Plain-text report.
pub fn render_text(r: &UnknownsReport) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Problem : {}", r.problem.name);
    let _ = writeln!(out, "Engine  : {}", r.engine_version);
    let _ = writeln!(out, "Design  : {}", r.design);
    let _ = writeln!(
        out,
        "Unknowns: {} ({} combinations of answers verified)",
        r.questions.len(),
        r.combinations.len()
    );
    for q in &r.questions {
        let _ = writeln!(
            out,
            "  {}. {}  [{}{}]",
            q.letter,
            q.question,
            q.fact,
            if q.automatic {
                ", declared unknown in the problem"
            } else {
                ""
            }
        );
    }
    let _ = write!(out, "\nWhat decides the verdict:\n  ");
    render_decision(&mut out, r, &r.decision, 2);
    let idle: Vec<String> = r
        .questions
        .iter()
        .filter(|q| q.flips == 0)
        .map(|q| format!("{}. {}", q.letter, q.fact))
        .collect();
    if !idle.is_empty() {
        let _ = writeln!(
            out,
            "\nNever changes the verdict (no need to ask): {}",
            idle.join(", ")
        );
    }
    let count = |v: Verdict| r.combinations.iter().filter(|c| c.verdict == v).count();
    let _ = writeln!(
        out,
        "\nOutcome : {} ({} verified, {} rejected, {} conditional, {} inconclusive, {} unknown)",
        match r.outcome {
            UnknownsOutcome::AlwaysVerified => "verified whatever the answers",
            UnknownsOutcome::DependsOnAnswers => "the answers decide",
            UnknownsOutcome::NeverVerified => "verified under no combination of answers",
        },
        count(Verdict::Verified),
        count(Verdict::Rejected),
        count(Verdict::Conditional),
        count(Verdict::Inconclusive),
        count(Verdict::Unknown)
    );
    out
}
