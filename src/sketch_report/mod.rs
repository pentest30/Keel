//! The run report (`"schema": 1`): one document per run of a sketch's matrix, the same
//! for every sketch. The web interface reads it, and so can any tool; it never computes
//! a verdict from it.
//!
//! A report holds:
//! - the identity of the run: the sketch and a digest of its definition, the design as
//!   built, the bounds, the state budget, the Keel that computed it, the command, and the
//!   digest of the sources file;
//! - the hypotheses, by key, with their statement, how the run used them (assumed,
//!   withdrawn, explored both ways) and their citations;
//! - the scenarios (the columns, by name) and the designs (the rows, as built first);
//! - one matrix per set of values of the hypotheses that was explored, then the verdicts:
//!   the same every way, or CONDITIONAL when they differ, computed here;
//! - each counterexample in the `Export` format, referenced from its cell by id;
//! - the minimal designs per scenario.
//!
//! The engine explores one set of values at a time and keeps only its verdicts and
//! counterexamples: the graph of each check is released before the next.
//!
//! The JSON schema is `schema/report.schema.json` (`keel schema report`). A field added
//! here and not there fails the tests that validate the fixtures against it.

pub mod presence;

use crate::sourcing::{Export, Sources, StateField, Support, Use};
use serde::Serialize;
use std::collections::BTreeMap;

/// The version of the report's format.
pub const SCHEMA_VERSION: u32 = 1;

/// The published JSON schema of the report.
pub const SCHEMA_JSON: &str = include_str!("../../schema/report.schema.json");

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub schema: u32,
    pub identity: Identity,
    pub properties: Vec<Property>,
    /// The columns of the matrix.
    pub scenarios: Vec<Scenario>,
    /// The rows of the matrix, in the engine's order: the fewest changes from the design
    /// as built first.
    pub designs: Vec<Row>,
    pub step_kinds: Vec<Kind>,
    /// The kinds of step no source cites; `None` without a sources file.
    pub unsourced_kinds: Option<Vec<String>>,
    pub hypotheses: Vec<HypothesisEntry>,
    /// Every citation of the sources file, by id (`<fact>/<n>`).
    pub citations: Vec<Citation>,
    /// One matrix per set of values explored, the weakest first.
    pub sets: Vec<ValueSet>,
    /// The set every hypothesis is settled to (by the sources or the command line);
    /// `None` when one is explored both ways.
    pub reference: Option<String>,
    /// The run's verdicts, over the sets in play (`reference` and `in_play`): the same
    /// every way, or CONDITIONAL. The text output of the same command shows these.
    pub verdicts: Vec<Combined>,
    /// The verdicts over every set explored, `compared` ones included: which cells would
    /// rest on the hypotheses if no source or choice settled them. The same as `verdicts`
    /// when no set is `compared`.
    pub combined: Vec<Combined>,
    /// Per scenario, the designs whose verdict holds with no smaller design holding.
    pub minimal: Vec<Minimal>,
    pub counterexamples: Vec<ReportCounterexample>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Identity {
    pub sketch: String,
    /// `sha256:<hex>` of the sketch's definition: its file, or for a sketch written in
    /// Rust, its source module.
    pub sketch_digest: String,
    pub as_built: String,
    pub bounds: Vec<Bound>,
    pub max_states: u64,
    /// The Keel that computed it: version, and the commit it was built from
    /// (`+modified` when the tree differed).
    pub keel_version: String,
    pub keel_commit: String,
    pub created_at: String,
    /// The arguments after `keel`, to run it again.
    pub command: Vec<String>,
    pub sources: Option<SourcesIdentity>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Bound {
    pub name: String,
    pub value: u64,
    pub text: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct SourcesIdentity {
    /// `sha256:<hex>` of the sources file as read.
    pub digest: String,
    pub about: String,
    /// The revision of the code base its paths are read at.
    pub commit: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Property {
    pub name: String,
    pub statement: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Scenario {
    pub name: String,
    pub property: String,
    /// The faults allowed, each within its bound.
    pub faults: Vec<String>,
    /// The optional actors present.
    pub actors: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Row {
    pub code: String,
    /// Changes from the design as built.
    pub changes: u32,
    pub as_built: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Kind {
    pub key: String,
    pub text: String,
    pub role: StepRole,
}

/// Who takes a kind of step: the environment (a client, the cache, the user), a run of
/// the system (a handler, the keep-alive, the reconciler), or a fault.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepRole {
    Environment,
    Run,
    Fault,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SupportKind {
    Supported,
    Contradicted,
    Unsourced,
}

#[derive(Clone, Debug, Serialize)]
pub struct HypothesisEntry {
    pub key: String,
    pub statement: String,
    #[serde(rename = "use")]
    pub how: Use,
    /// The command line chose, over the sources.
    pub chosen: bool,
    pub support: SupportKind,
    /// The ids of the citations that support or contradict it.
    pub citations: Vec<String>,
    /// The hypotheses it implies, by key.
    pub implies: Vec<String>,
}

/// One citation of the sources file.
#[derive(Clone, Debug, Serialize)]
pub struct Citation {
    /// `<fact>/<n>`: the `n`-th citation of the fact, from 0.
    pub id: String,
    /// `step.<kind>`, `assumes.<hypothesis>` or `contradicted_by.<hypothesis>`.
    pub fact: String,
    pub index: u32,
    /// A path of the code base, or `<name>@<revision>:<path>`.
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// As the text outputs write it: `src/a.ts:12-14`.
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// The values the sources or the command line settle every hypothesis to.
    Reference,
    /// One of the values of a hypothesis explored both ways.
    InPlay,
    /// Values the sources or the command line rule out, explored for comparison only
    /// (`--every-value`).
    Compared,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Verdict {
    Holds,
    Fails,
    /// The state budget ran out first.
    Inconclusive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Overall {
    Holds,
    Fails,
    /// Holds under some values of the hypotheses, fails under others.
    Conditional,
    /// The state budget ran out under some values, and the others do not decide.
    Inconclusive,
}

/// One set of values of the hypotheses, and the matrix under it.
#[derive(Clone, Debug, Serialize)]
pub struct ValueSet {
    /// The keys assumed, joined by `+`, or `none`.
    pub id: String,
    /// What the sketch calls these values.
    pub label: String,
    pub values: BTreeMap<String, bool>,
    pub role: Role,
    pub cells: Vec<Cell>,
    pub minimal: Vec<Minimal>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Cell {
    pub design: String,
    pub scenario: String,
    pub verdict: Verdict,
    /// States explored.
    pub states: u64,
    /// The id of its counterexample, when it fails.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counterexample: Option<String>,
    /// Steps of the counterexample to the wrong state, then of the cycle that repeats.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steps: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cycle: Option<u32>,
}

/// A verdict over several sets, with the verdict under each.
#[derive(Clone, Debug, Serialize)]
pub struct Combined {
    pub design: String,
    pub scenario: String,
    pub verdict: Overall,
    pub each: Vec<SetVerdict>,
    /// For CONDITIONAL: the hypotheses whose value alone changes the verdict.
    pub rests_on: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SetVerdict {
    pub set: String,
    pub verdict: Verdict,
    pub states: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counterexample: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Minimal {
    pub scenario: String,
    pub designs: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ReportCounterexample {
    pub id: String,
    pub set: String,
    pub design: String,
    pub scenario: String,
    /// What the property expects where the steps end, part by part.
    pub expected: Vec<StateField>,
    pub export: Export,
}

/// The verdict over the values of hypotheses no source settles, one verdict per set: the
/// same every way, or CONDITIONAL when it holds one way and fails another. A set that ran
/// out of states leaves it INCONCLUSIVE unless every set agrees.
pub fn overall(each: &[Verdict]) -> Overall {
    match each.first() {
        None => Overall::Inconclusive,
        Some(&v) if each.iter().all(|x| *x == v) => match v {
            Verdict::Holds => Overall::Holds,
            Verdict::Fails => Overall::Fails,
            Verdict::Inconclusive => Overall::Inconclusive,
        },
        _ if each.contains(&Verdict::Inconclusive) => Overall::Inconclusive,
        _ => Overall::Conditional,
    }
}

/// A set's id: the keys it assumes, joined by `+`, in the order given, or `none`.
pub fn set_id(keys: &[&str], values: &BTreeMap<String, bool>) -> String {
    let on: Vec<&str> = keys
        .iter()
        .copied()
        .filter(|k| values.get(*k) == Some(&true))
        .collect();
    if on.is_empty() {
        "none".into()
    } else {
        on.join("+")
    }
}

/// Combines the cells of `sets` into one verdict per design and scenario, in the order of
/// the first set's cells. `rests_on` names, for a CONDITIONAL verdict, each hypothesis
/// whose value alone changes the verdict between two sets; when no two sets differ in one
/// hypothesis only, every hypothesis on which the sets differ.
pub fn combine(sets: &[&ValueSet]) -> Vec<Combined> {
    let Some(first) = sets.first() else {
        return Vec::new();
    };
    first
        .cells
        .iter()
        .filter_map(|a| {
            let each: Option<Vec<(&ValueSet, &Cell)>> = sets
                .iter()
                .map(|s| {
                    s.cells
                        .iter()
                        .find(|b| b.design == a.design && b.scenario == a.scenario)
                        .map(|b| (*s, b))
                })
                .collect();
            let each = each?;
            let verdict = overall(&each.iter().map(|(_, c)| c.verdict).collect::<Vec<_>>());
            let rests_on = if verdict == Overall::Conditional {
                rests_on(&each)
            } else {
                Vec::new()
            };
            Some(Combined {
                design: a.design.clone(),
                scenario: a.scenario.clone(),
                verdict,
                each: each
                    .iter()
                    .map(|(s, c)| SetVerdict {
                        set: s.id.clone(),
                        verdict: c.verdict,
                        states: c.states,
                        counterexample: c.counterexample.clone(),
                    })
                    .collect(),
                rests_on,
            })
        })
        .collect()
}

fn rests_on(each: &[(&ValueSet, &Cell)]) -> Vec<String> {
    let differ = |a: &ValueSet, b: &ValueSet| -> Vec<String> {
        a.values
            .iter()
            .filter(|(k, v)| b.values.get(*k) != Some(v))
            .map(|(k, _)| k.clone())
            .collect()
    };
    let mut single: Vec<String> = Vec::new();
    let mut any: Vec<String> = Vec::new();
    for (i, (a, ca)) in each.iter().enumerate() {
        for (b, cb) in &each[i + 1..] {
            if ca.verdict == cb.verdict
                || ca.verdict == Verdict::Inconclusive
                || cb.verdict == Verdict::Inconclusive
            {
                continue;
            }
            let keys = differ(a, b);
            if keys.len() == 1 && !single.contains(&keys[0]) {
                single.push(keys[0].clone());
            }
            for k in keys {
                if !any.contains(&k) {
                    any.push(k);
                }
            }
        }
    }
    // In the order of the hypotheses (the sets' keys are sorted; keep the first set's).
    let order: Vec<&String> = each[0].0.values.keys().collect();
    let mut out = if single.is_empty() { any } else { single };
    out.sort_by_key(|k| order.iter().position(|o| *o == k));
    out
}

/// `sha256:<hex>` of some bytes.
pub fn digest(bytes: &[u8]) -> String {
    format!(
        "sha256:{}",
        crate::predictions::hex(&crate::predictions::sha256(bytes))
    )
}

/// `sha256:<hex>` of a text, its line ends taken as `\n`: the same on a checkout with
/// CRLF line ends.
pub fn text_digest(text: &str) -> String {
    digest(text.replace("\r\n", "\n").as_bytes())
}

/// Every citation of `sources`, by fact then position: `evidence` (steps and supports),
/// then `contradicted_by`, as `keel sources check` lists them.
pub fn citations(sources: &Sources) -> Vec<Citation> {
    let mut out = Vec::new();
    let mut add = |fact: String, items: &[crate::evidence::Evidence]| {
        for (i, e) in items.iter().enumerate() {
            out.push(Citation {
                id: format!("{fact}/{i}"),
                fact: fact.clone(),
                index: i as u32,
                source: e.source.clone(),
                line: e.line,
                end_line: e.end_line,
                note: e.note.clone(),
                text: crate::evidence::cite(e),
            });
        }
    };
    for (fact, items) in &sources.evidence {
        add(fact.clone(), items);
    }
    for (key, items) in &sources.contradicted_by {
        add(format!("contradicted_by.{key}"), items);
    }
    out
}

/// The citation a request names (`<fact>/<n>`), from the sources file.
pub fn find_citation<'a>(
    sources: &'a Sources,
    id: &str,
) -> Option<(String, &'a crate::evidence::Evidence)> {
    let (fact, digits) = id.rsplit_once('/')?;
    let n: usize = digits.parse().ok()?;
    // Only the ids `citations` writes: `0` names a citation, `00` and `+0` none.
    if n.to_string() != digits {
        return None;
    }
    let items = match fact.strip_prefix("contradicted_by.") {
        Some(key) => sources.contradicted_by.get(key)?,
        None => sources.evidence.get(fact)?,
    };
    items.get(n).map(|e| (fact.to_string(), e))
}

/// A hypothesis's support, its kind and the ids of its citations.
pub fn support_of(sources: Option<&Sources>, key: &str) -> (SupportKind, Vec<String>) {
    let Some(s) = sources else {
        return (SupportKind::Unsourced, Vec::new());
    };
    let ids = |fact: String, n: usize| (0..n).map(|i| format!("{fact}/{i}")).collect();
    match s.support(key) {
        Support::Sourced(by) => (
            SupportKind::Supported,
            ids(format!("assumes.{key}"), by.len()),
        ),
        Support::Contradicted(by) => (
            SupportKind::Contradicted,
            ids(format!("contradicted_by.{key}"), by.len()),
        ),
        Support::Unsourced => (SupportKind::Unsourced, Vec::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(id: &str, values: &[(&str, bool)], verdict: Verdict) -> ValueSet {
        ValueSet {
            id: id.into(),
            label: id.into(),
            values: values.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
            role: Role::InPlay,
            cells: vec![Cell {
                design: "d".into(),
                scenario: "s".into(),
                verdict,
                states: 1,
                counterexample: None,
                steps: None,
                cycle: None,
            }],
            minimal: Vec::new(),
        }
    }

    #[test]
    fn a_verdict_that_differs_between_sets_is_conditional_and_names_its_hypothesis() {
        let a = set("none", &[("w", false), ("h", false)], Verdict::Fails);
        let b = set("w", &[("w", true), ("h", false)], Verdict::Fails);
        let c = set("w+h", &[("w", true), ("h", true)], Verdict::Holds);
        let out = combine(&[&a, &b, &c]);
        assert_eq!(out[0].verdict, Overall::Conditional);
        assert_eq!(out[0].rests_on, vec!["h".to_string()]);
        let out = combine(&[&a, &c]);
        assert_eq!(out[0].rests_on, vec!["h".to_string(), "w".to_string()]);
        let out = combine(&[&a, &b]);
        assert_eq!(out[0].verdict, Overall::Fails);
        assert!(out[0].rests_on.is_empty());
    }

    #[test]
    fn a_set_out_of_states_leaves_the_verdict_inconclusive() {
        let a = set("none", &[("w", false)], Verdict::Inconclusive);
        let b = set("w", &[("w", true)], Verdict::Holds);
        assert_eq!(combine(&[&a, &b])[0].verdict, Overall::Inconclusive);
    }

    #[test]
    fn citations_are_named_by_fact_and_position() {
        let s: Sources = serde_json::from_str(
            r#"{"commit": "v1",
                "evidence": {"step.close.read": [{"source": "a.ts", "line": 3}, {"source": "b.ts", "line": 4, "end_line": 6}]},
                "contradicted_by": {"h": [{"source": "lib@v2:c.ts", "line": 9, "note": "why"}]}}"#,
        )
        .unwrap();
        let c = citations(&s);
        let ids: Vec<&str> = c.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "step.close.read/0",
                "step.close.read/1",
                "contradicted_by.h/0"
            ]
        );
        assert_eq!(c[1].text, "b.ts:4-6");
        assert_eq!(
            find_citation(&s, "step.close.read/1").unwrap().1.source,
            "b.ts"
        );
        assert_eq!(
            find_citation(&s, "contradicted_by.h/0").unwrap().1.source,
            "lib@v2:c.ts"
        );
        assert!(find_citation(&s, "step.close.read/2").is_none());
        assert!(find_citation(&s, "step.close.read").is_none());
        assert_eq!(
            support_of(Some(&s), "h"),
            (
                SupportKind::Contradicted,
                vec!["contradicted_by.h/0".to_string()]
            )
        );
    }
}
