//! Where the facts of a model come from.
//!
//! A model written from code or documents can say, fact by fact, what supports it: a file
//! and its lines, a document, a person who confirmed it. Evidence never changes a verdict:
//! reports list the facts that cite evidence and the claims about the system that none
//! supports.
//!
//! Facts are named as in `keel unknowns`: `design.authority`, `design.steps[i]`,
//! `design.workers[i]` (`design.workers` when there is none), `design.dedup` (the
//! consumer's deduplication) and `design.acks_failures` (whether the consumer
//! acknowledges a delivery whose handler failed) and `design.outside_model[i]` in a
//! design; `allowed_authorities`, `capability.<name>`, `requirements.<name>`,
//! `failures.<name>` and `assumes.<name>` (a hypothesis) in a problem.

use crate::hypotheses::Hypothesis;
use crate::protocol::Protocol;
use crate::spec::{Capability, FailureModel, Problem, Tri};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// What supports one fact.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    /// A repository path, a document, or who confirmed the fact.
    pub source: String,
    /// First line cited in `source`, counted from 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    /// Last line cited, when the excerpt spans several lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_line: Option<u32>,
    /// A short excerpt of `source` at those lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
    /// Why the source supports the fact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Evidence by fact name.
pub type EvidenceMap = BTreeMap<String, Vec<Evidence>>;

/// Requirement names, as in the problem's `requirements`.
pub const REQUIREMENTS: [&str; 8] = [
    "db_first_visibility",
    "at_most_once_effect",
    "eventual_publication",
    "eventual_materialization",
    "eventual_consumer_effect",
    "per_key_order",
    "per_key_convergence",
    "broker_holds_confirmed",
];

/// Failure names, as in the problem's `failures`.
pub const FAILURES: [&str; 8] = [
    "max_crashes",
    "client_retries",
    "lost_acks",
    "db_rollback",
    "broker_unavailable",
    "journal_unavailable",
    "dedup_expiry",
    "append_dedup_window",
];

/// A capability's name in the problem JSON, such as `atomic_deduplication`.
pub fn capability_key(c: Capability) -> String {
    serde_json::to_value(c)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// The facts of a design, in the order reports list them. A design without workers
/// claims that nothing works in the background: that is `design.workers`.
pub fn design_facts(p: &Protocol) -> Vec<String> {
    let mut out = vec!["design.authority".to_string()];
    out.extend((0..p.steps.len()).map(|i| format!("design.steps[{i}]")));
    if p.workers.is_empty() {
        out.push("design.workers".into());
    } else {
        out.extend((0..p.workers.len()).map(|i| format!("design.workers[{i}]")));
    }
    out.push("design.dedup".into());
    out.push("design.acks_failures".into());
    if !p.batched.is_empty() {
        out.push("design.batched".into());
    }
    out.extend((0..p.outside_model.len()).map(|i| format!("design.outside_model[{i}]")));
    out
}

/// The facts of a problem, in the order reports list them.
pub fn problem_facts() -> Vec<String> {
    let mut out = vec!["allowed_authorities".to_string()];
    out.extend(
        Capability::ALL
            .iter()
            .map(|&c| format!("capability.{}", capability_key(c))),
    );
    out.extend(REQUIREMENTS.iter().map(|r| format!("requirements.{r}")));
    out.extend(FAILURES.iter().map(|f| format!("failures.{f}")));
    out.extend(
        Hypothesis::ALL
            .iter()
            .map(|h| format!("assumes.{}", h.key())),
    );
    out
}

/// Input errors in a design's evidence.
pub fn check_design(p: &Protocol) -> Vec<String> {
    let problem = problem_facts();
    check(&p.evidence, &design_facts(p), "design", |k| {
        problem.iter().any(|f| f == k)
    })
}

/// Input errors in a problem's evidence.
pub fn check_problem(p: &Problem) -> Vec<String> {
    check(&p.evidence, &problem_facts(), "problem", |k| {
        k.starts_with("design.")
    })
}

/// Facts that `facts` does not name (with a hint when `elsewhere` says the fact belongs
/// to the other document), empty lists, empty sources and impossible lines.
fn check(
    map: &EvidenceMap,
    facts: &[String],
    what: &str,
    elsewhere: impl Fn(&str) -> bool,
) -> Vec<String> {
    let other = if what == "design" {
        "problem"
    } else {
        "design"
    };
    let mut errors = Vec::new();
    for (key, items) in map {
        if let Some(why) = key
            .strip_prefix("assumes.")
            .and_then(crate::hypotheses::retired)
        {
            errors.push(format!("evidence: {why}"));
            continue;
        }
        if !facts.contains(key) {
            errors.push(if elsewhere(key) {
                format!("evidence: '{key}' is a fact of the {other}; cite it in the {other}")
            } else {
                format!(
                    "evidence: '{key}' is not a fact of the {what}; facts: {}",
                    facts.join(", ")
                )
            });
            continue;
        }
        if items.is_empty() {
            errors.push(format!("evidence: '{key}' lists no evidence"));
        }
        for (i, e) in items.iter().enumerate() {
            if e.source.trim().is_empty() {
                errors.push(format!("evidence: {key}[{i}].source is empty"));
            }
            match (e.line, e.end_line) {
                (Some(0), _) => errors.push(format!("evidence: {key}[{i}].line counts from 1")),
                (None, Some(_)) => {
                    errors.push(format!("evidence: {key}[{i}].end_line needs a line"))
                }
                (Some(a), Some(b)) if b < a => errors.push(format!(
                    "evidence: {key}[{i}].end_line ({b}) is before line ({a})"
                )),
                _ => {}
            }
        }
    }
    errors
}

/// One fact in a report: its name, its value in the model and what supports it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FactEvidence {
    pub fact: String,
    pub value: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<Evidence>,
}

/// What a report says about evidence.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EvidenceSummary {
    /// Facts that cite evidence.
    pub supported: Vec<FactEvidence>,
    /// Claims about the system that no evidence supports.
    ///
    /// A design that cites evidence describes a system, so each of its facts is a claim.
    /// In a problem that cites evidence, the claims are the capabilities declared "yes"
    /// or "no", the failures declared less likely than Keel's defaults (a fault turned
    /// off, fewer crashes) and the hypotheses it asserts. An unknown capability claims nothing; requirements, allowed
    /// authorities and failures at their defaults or worse are the question, not claims.
    pub unsupported: Vec<FactEvidence>,
}

/// The evidence of `design` under `problem`, or `None` when neither cites any.
pub fn summarize(problem: &Problem, design: &Protocol) -> Option<EvidenceSummary> {
    if problem.evidence.is_empty() && design.evidence.is_empty() {
        return None;
    }
    let design_side = design_facts(design).into_iter().map(|f| {
        let claim = !design.evidence.is_empty();
        (design_value(design, &f), claim, design.evidence.get(&f), f)
    });
    let values = problem_values(problem);
    let problem_side = problem_facts().into_iter().map(|f| {
        let claim = !problem.evidence.is_empty() && is_claim(problem, &f);
        let value = values.get(&f).cloned().unwrap_or_default();
        (value, claim, problem.evidence.get(&f), f)
    });
    let mut summary = EvidenceSummary {
        supported: Vec::new(),
        unsupported: Vec::new(),
    };
    for (value, claim, cited, fact) in design_side.chain(problem_side) {
        let entry = FactEvidence {
            fact,
            value,
            evidence: cited.cloned().unwrap_or_default(),
        };
        if !entry.evidence.is_empty() {
            summary.supported.push(entry);
        } else if claim {
            summary.unsupported.push(entry);
        }
    }
    Some(summary)
}

fn design_value(p: &Protocol, fact: &str) -> String {
    let index = |prefix: &str| {
        fact.strip_prefix(prefix)
            .and_then(|r| r.strip_suffix(']'))
            .and_then(|i| i.parse::<usize>().ok())
    };
    if fact == "design.authority" {
        p.authority.label().to_string()
    } else if fact == "design.dedup" {
        shown(serde_json::to_value(p.dedup).ok().as_ref())
    } else if fact == "design.acks_failures" {
        p.acks_failures.to_string()
    } else if fact == "design.workers" {
        "none".into()
    } else if fact == "design.batched" {
        p.batched
            .iter()
            .map(|c| c.key())
            .collect::<Vec<_>>()
            .join(", ")
    } else if let Some(i) = index("design.steps[") {
        p.steps.get(i).map(|s| s.describe()).unwrap_or_default()
    } else if let Some(i) = index("design.workers[") {
        p.workers.get(i).map(|w| w.describe()).unwrap_or_default()
    } else if let Some(i) = index("design.outside_model[") {
        p.outside_model
            .get(i)
            .map(|o| o.mechanism.clone())
            .unwrap_or_default()
    } else {
        String::new()
    }
}

/// The value of every problem fact, as reports show it.
fn problem_values(p: &Problem) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let authorities: Vec<&str> = p.allowed_authorities.iter().map(|a| a.label()).collect();
    out.insert("allowed_authorities".into(), authorities.join(", "));
    for c in Capability::ALL {
        let v = match p.capabilities.get(&c) {
            Some(Tri::Yes) => "yes",
            Some(Tri::No) => "no",
            Some(Tri::Unknown) => "unknown",
            None => "unknown (not declared)",
        };
        out.insert(format!("capability.{}", capability_key(c)), v.into());
    }
    let requirements = serde_json::to_value(&p.requirements).unwrap_or(Value::Null);
    for r in REQUIREMENTS {
        out.insert(format!("requirements.{r}"), shown(requirements.get(r)));
    }
    let failures = serde_json::to_value(&p.failures).unwrap_or(Value::Null);
    for f in FAILURES {
        out.insert(format!("failures.{f}"), shown(failures.get(f)));
    }
    for h in Hypothesis::ALL {
        let v = if p.assumes(h) {
            "asserted"
        } else {
            "not asserted"
        };
        out.insert(format!("assumes.{}", h.key()), v.into());
    }
    out
}

/// A field as reports show it; a boolean the JSON leaves out is false.
fn shown(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
        None => "false".into(),
    }
}

fn is_claim(p: &Problem, fact: &str) -> bool {
    if let Some(name) = fact.strip_prefix("capability.") {
        return Capability::ALL
            .into_iter()
            .find(|&c| capability_key(c) == name)
            .is_some_and(|c| matches!(p.capabilities.get(&c), Some(Tri::Yes | Tri::No)));
    }
    // An asserted hypothesis excludes traces: it is a claim about the system.
    if let Some(name) = fact.strip_prefix("assumes.") {
        return Hypothesis::parse(name).is_some_and(|h| p.assumes(h));
    }
    let Some(name) = fact.strip_prefix("failures.") else {
        return false;
    };
    let declared = serde_json::to_value(&p.failures).unwrap_or(Value::Null);
    let default = serde_json::to_value(FailureModel::default()).unwrap_or(Value::Null);
    let flag = |v: &Value| v.get(name).and_then(Value::as_bool).unwrap_or(false);
    match (declared.get(name), default.get(name)) {
        (Some(Value::Number(d)), Some(Value::Number(k))) => d.as_u64() < k.as_u64(),
        _ => flag(&default) && !flag(&declared),
    }
}

/// Where an evidence item points: `source:line-end_line`.
pub fn cite(e: &Evidence) -> String {
    let mut s = e.source.clone();
    match (e.line, e.end_line) {
        (Some(a), Some(b)) if b > a => s.push_str(&format!(":{a}-{b}")),
        (Some(a), _) => s.push_str(&format!(":{a}")),
        _ => {}
    }
    s
}

/// One line per evidence item: `source:line-end_line — "quote" (note)`.
pub fn describe(e: &Evidence) -> String {
    let mut s = cite(e);
    if let Some(q) = &e.quote {
        let q = q.split_whitespace().collect::<Vec<_>>().join(" ");
        let q = if q.chars().count() > 100 {
            let mut t: String = q.chars().take(99).collect();
            t.push('…');
            t
        } else {
            q
        };
        s.push_str(&format!(" — \"{q}\""));
    }
    if let Some(n) = &e.note {
        s.push_str(&format!(" ({n})"));
    }
    s
}
