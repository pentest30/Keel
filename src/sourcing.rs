//! Sources for a sketch's facts, in the catalogue's format (`evidence::Evidence`).
//!
//! A sketch names each kind of step it takes and each hypothesis it makes. A sources file,
//! kept with the code base it describes, cites:
//! - for a kind of step, the code it models (`step.<key>`);
//! - for a hypothesis, what supports it (`assumes.<key>`), or what contradicts it
//!   (`contradicted_by`).
//!
//! A hypothesis is assumed when a source supports it, withdrawn when one contradicts it,
//! and explored both ways when it has neither: the verdict is then given for each, so a
//! verdict that depends on it shows. An explicit choice on the command line wins.
//!
//! Sources never change a verdict otherwise. A step kind without a source is listed: the
//! model claims it without saying where it comes from. A kind that a proposed design adds
//! has no code yet, so no source.
//!
//! A citation's source is a path in the code base, read at the sources' `commit`, or
//! `<name>@<revision>:<path>` in another repository. `check_citations` reads each cited
//! file at its revision and looks for the quote within the cited lines.

use crate::evidence::{Evidence, EvidenceMap, cite};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A kind of step of a sketch: a stable key (cited as `step.<key>`) and what it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct StepKind {
    pub key: &'static str,
    pub text: &'static str,
}

/// A hypothesis of a sketch: what the model excludes when it is assumed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Hypothesis {
    pub key: &'static str,
    pub statement: &'static str,
}

/// The sources of one code base for one sketch.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sources {
    /// The code base and its version, free text.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub about: String,
    /// The revision of the code base the paths are read at: a commit or a tag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// Evidence by fact: `step.<key>` or `assumes.<key>`.
    #[serde(default)]
    pub evidence: EvidenceMap,
    /// What contradicts each hypothesis, by its key.
    #[serde(default)]
    pub contradicted_by: BTreeMap<String, Vec<Evidence>>,
}

/// What the sources say about a hypothesis.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "support", content = "by")]
pub enum Support {
    /// Supported, with the citations.
    Sourced(Vec<String>),
    /// Contradicted, with the citations.
    Contradicted(Vec<String>),
    Unsourced,
}

/// How a sketch runs a hypothesis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Use {
    Assumed,
    Withdrawn,
    /// No source either way: once without it, once with it.
    BothWays,
}

impl Use {
    /// The values of the hypothesis to run, without it first.
    pub fn runs(self) -> &'static [bool] {
        match self {
            Use::Assumed => &[true],
            Use::Withdrawn => &[false],
            Use::BothWays => &[false, true],
        }
    }
}

/// One hypothesis as a run used it: its key, its statement, its support, and why it was
/// assumed or withdrawn.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HypothesisUse {
    pub key: &'static str,
    pub statement: &'static str,
    pub support: Support,
    #[serde(rename = "use")]
    pub how: Use,
    /// True when the command line chose, over the sources.
    pub chosen: bool,
}

impl HypothesisUse {
    /// One line: `key: assumed (supported by a.cs:3)`.
    pub fn line(&self) -> String {
        let how = match self.how {
            Use::Assumed => "assumed",
            Use::Withdrawn => "withdrawn",
            Use::BothWays => "explored both ways",
        };
        let why = match (&self.support, self.chosen) {
            (_, true) => "chosen on the command line".to_string(),
            (Support::Sourced(by), false) => format!("supported by {}", by.join(", ")),
            (Support::Contradicted(by), false) => format!("contradicted by {}", by.join(", ")),
            (Support::Unsourced, false) => "no source either way".to_string(),
        };
        format!("{}: {how} ({why})", self.key)
    }
}

impl Sources {
    /// Reads a sources file (JSON).
    pub fn read(path: &str) -> Result<Sources, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
        serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))
    }

    /// Input errors: facts the sketch does not have, empty sources, a hypothesis both
    /// supported and contradicted.
    pub fn validate(&self, steps: &[StepKind], hypotheses: &[Hypothesis]) -> Vec<String> {
        let mut errors = Vec::new();
        let is_step = |k: &str| steps.iter().any(|s| s.key == k);
        let is_hyp = |k: &str| hypotheses.iter().any(|h| h.key == k);
        for (fact, items) in &self.evidence {
            let known = match fact.split_once('.') {
                Some(("step", k)) => is_step(k),
                Some(("assumes", k)) => is_hyp(k),
                _ => false,
            };
            if !known {
                errors.push(format!(
                    "evidence: unknown fact '{fact}' (expected step.<kind> or assumes.<hypothesis>)"
                ));
            }
            check_items(&mut errors, &format!("evidence['{fact}']"), items);
        }
        for (key, items) in &self.contradicted_by {
            if !is_hyp(key) {
                errors.push(format!("contradicted_by: unknown hypothesis '{key}'"));
            }
            if self.evidence.contains_key(&format!("assumes.{key}")) {
                errors.push(format!(
                    "contradicted_by: {key} also has a source in evidence['assumes.{key}']; keep the one the sources support"
                ));
            }
            check_items(&mut errors, &format!("contradicted_by['{key}']"), items);
        }
        errors
    }

    pub fn support(&self, key: &str) -> Support {
        if let Some(items) = self.contradicted_by.get(key) {
            return Support::Contradicted(items.iter().map(cite).collect());
        }
        match self.evidence.get(&format!("assumes.{key}")) {
            Some(items) => Support::Sourced(items.iter().map(cite).collect()),
            None => Support::Unsourced,
        }
    }

    /// The citations of a kind of step; empty when it has no source.
    pub fn step(&self, key: &str) -> Vec<String> {
        self.evidence
            .get(&format!("step.{key}"))
            .map(|items| items.iter().map(cite).collect())
            .unwrap_or_default()
    }

    /// The kinds of step with no source, in the sketch's order.
    pub fn unsourced_steps(&self, steps: &[StepKind]) -> Vec<&'static str> {
        steps
            .iter()
            .filter(|s| !self.evidence.contains_key(&format!("step.{}", s.key)))
            .map(|s| s.key)
            .collect()
    }
}

/// One part of a state, by name: `row` is `offline`, `registry c1` is `fresh`. A step's
/// `fields` say the same as its `state` string, part by part, so that a reader can tell
/// what the step changed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StateField {
    pub name: String,
    pub value: String,
}

impl StateField {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> StateField {
        StateField {
            name: name.into(),
            value: value.into(),
        }
    }
}

/// One step of a counterexample, structured: who takes it, its kind, what it does, the
/// state after it, whether it is a fault, and the code its kind models.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ExportStep {
    pub actor: String,
    pub kind: String,
    pub text: String,
    pub state: String,
    /// The state after it, part by part; empty when the sketch does not give them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<StateField>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub fault: bool,
    /// Citations of its kind; empty when no source cites it.
    pub sources: Vec<String>,
}

/// A counterexample structured to write a test from it, or to review it against the
/// code: its actors, its steps with the code each models, and what it rests on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Export {
    pub sketch: String,
    pub design: String,
    pub property: String,
    pub faults: Vec<String>,
    pub verdict: String,
    /// Hypotheses assumed and withdrawn in this run.
    pub assumed: Vec<String>,
    pub withdrawn: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sources_about: String,
    /// Everyone who takes a step, in order of first appearance.
    pub actors: Vec<String>,
    pub steps: Vec<ExportStep>,
    /// Steps that repeat forever after `steps`; empty when the run stops there.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cycle: Vec<ExportStep>,
    /// Kinds of step of this counterexample that no source cites.
    pub unsourced: Vec<String>,
}

impl Export {
    /// Fills `actors` and `unsourced` from the steps.
    pub fn complete(mut self) -> Export {
        let mut actors: Vec<String> = Vec::new();
        let mut unsourced: Vec<String> = Vec::new();
        for s in self.steps.iter().chain(&self.cycle) {
            if !actors.contains(&s.actor) {
                actors.push(s.actor.clone());
            }
            if s.sources.is_empty() && !unsourced.contains(&s.kind) {
                unsourced.push(s.kind.clone());
            }
        }
        self.actors = actors;
        self.unsourced = unsourced;
        self
    }
}

/// Where a citation's file is: in the code base (`repo` is `None`) or in a named
/// repository, at a revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub repo: Option<String>,
    pub rev: String,
    pub path: String,
}

/// Reads `<name>@<revision>:<path>`, or a path of the code base at `commit`.
pub fn locate(source: &str, commit: Option<&str>) -> Result<Location, String> {
    if let Some((name, rest)) = source.split_once('@')
        && let Some((rev, path)) = rest.split_once(':')
        && !name.is_empty()
        && !name.contains(char::is_whitespace)
        && !rev.is_empty()
    {
        return Ok(Location {
            repo: Some(name.to_string()),
            rev: rev.to_string(),
            path: path.to_string(),
        });
    }
    match commit {
        Some(c) => Ok(Location {
            repo: None,
            rev: c.to_string(),
            path: source.to_string(),
        }),
        None => Err("the sources name no commit to read the code base at".into()),
    }
}

/// One citation checked against the cited file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CitationCheck {
    /// `step.<key>`, `assumes.<key>` or `contradicted_by.<key>`.
    pub fact: String,
    pub citation: String,
    pub ok: bool,
    /// Why it failed, or where else the quote is.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

fn squeeze(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Checks one citation against the text of its file: the quote, whitespace aside, must
/// lie within lines `line..=end_line`.
pub fn check_quote(e: &Evidence, text: &str) -> Result<(), String> {
    let (Some(line), Some(quote)) = (e.line, e.quote.as_deref()) else {
        return Err("a citation to check needs a line and a quote".into());
    };
    let end = e.end_line.unwrap_or(line);
    let lines: Vec<&str> = text.lines().collect();
    if line == 0 || end < line || end as usize > lines.len() {
        return Err(format!(
            "lines {line}-{end} are not in the file ({} lines)",
            lines.len()
        ));
    }
    let want = squeeze(quote);
    if want.is_empty() {
        return Err("the quote is empty".into());
    }
    let window = |a: usize, b: usize| squeeze(&lines[a..b].join("\n"));
    if window(line as usize - 1, end as usize).contains(&want) {
        return Ok(());
    }
    // Where it is, if it is elsewhere: the first window of the same height.
    let height = (end - line + 1) as usize;
    let found: Vec<String> = (0..lines.len())
        .filter(|&a| window(a, (a + height).min(lines.len())).contains(&want))
        .take(3)
        .map(|a| (a + 1).to_string())
        .collect();
    Err(if found.is_empty() {
        format!("the quote is not in lines {line}-{end}, nor elsewhere in the file")
    } else {
        format!(
            "the quote is not in lines {line}-{end}; a window of {height} line(s) starting at line {} holds it",
            found.join(", ")
        )
    })
}

/// Reads a file at a revision: `(repo, rev, path)`, `repo` being `None` for the code base.
pub type ReadAt<'a> = dyn FnMut(Option<&str>, &str, &str) -> Result<String, String> + 'a;

/// Checks every citation of the sources, reading each cited file with `read`.
pub fn check_citations(s: &Sources, read: &mut ReadAt) -> Vec<CitationCheck> {
    let mut items: Vec<(String, &Evidence)> = Vec::new();
    for (fact, es) in &s.evidence {
        items.extend(es.iter().map(|e| (fact.clone(), e)));
    }
    for (key, es) in &s.contradicted_by {
        items.extend(es.iter().map(|e| (format!("contradicted_by.{key}"), e)));
    }
    items
        .into_iter()
        .map(|(fact, e)| {
            let outcome = locate(&e.source, s.commit.as_deref()).and_then(|at| {
                let text = read(at.repo.as_deref(), &at.rev, &at.path)?;
                check_quote(e, &text)
            });
            CitationCheck {
                fact,
                citation: cite(e),
                ok: outcome.is_ok(),
                detail: outcome.err().unwrap_or_default(),
            }
        })
        .collect()
}

fn check_items(errors: &mut Vec<String>, at: &str, items: &[Evidence]) {
    if items.is_empty() {
        errors.push(format!("{at}: no item"));
    }
    for (i, e) in items.iter().enumerate() {
        if e.source.trim().is_empty() {
            errors.push(format!("{at}[{i}].source is empty"));
        }
    }
}

/// How each hypothesis is run: an explicit choice (`Some(true)` assumes, `Some(false)`
/// withdraws) wins; otherwise a supported one is assumed, a contradicted one withdrawn,
/// and one with no source explored both ways.
pub fn resolve(
    hypotheses: &[Hypothesis],
    sources: &Sources,
    chosen: &BTreeMap<String, bool>,
) -> Vec<HypothesisUse> {
    hypotheses
        .iter()
        .map(|h| {
            let support = sources.support(h.key);
            let (how, chosen) = match chosen.get(h.key) {
                Some(true) => (Use::Assumed, true),
                Some(false) => (Use::Withdrawn, true),
                None => (
                    match support {
                        Support::Sourced(_) => Use::Assumed,
                        Support::Contradicted(_) => Use::Withdrawn,
                        Support::Unsourced => Use::BothWays,
                    },
                    false,
                ),
            };
            HypothesisUse {
                key: h.key,
                statement: h.statement,
                support,
                how,
                chosen,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEPS: [StepKind; 2] = [
        StepKind {
            key: "close.remove",
            text: "the close handler removes the entry",
        },
        StepKind {
            key: "close.read",
            text: "the close handler reads the registry",
        },
    ];
    const HYPS: [Hypothesis; 1] = [Hypothesis {
        key: "calls_end_before_close",
        statement: "a call on a connection ends before its close handler starts",
    }];

    fn item(source: &str, line: u32) -> Evidence {
        Evidence {
            source: source.into(),
            line: Some(line),
            end_line: None,
            quote: None,
            note: None,
        }
    }

    fn quoted(source: &str, line: u32, end: Option<u32>, quote: &str) -> Evidence {
        Evidence {
            source: source.into(),
            line: Some(line),
            end_line: end,
            quote: Some(quote.into()),
            note: None,
        }
    }

    #[test]
    fn a_citation_is_found_in_its_lines_whitespace_aside() {
        let text = "class Hub {\n    if (x)\n        return;\n    Save();\n}\n";
        assert_eq!(
            check_quote(&quoted("hub.cs", 2, Some(3), "if (x) return;"), text),
            Ok(())
        );
        assert_eq!(
            check_quote(&quoted("hub.cs", 4, None, "Save();"), text),
            Ok(())
        );
        let moved = check_quote(&quoted("hub.cs", 2, None, "Save();"), text).unwrap_err();
        assert!(moved.contains("starting at line 4"), "{moved}");
        let past = check_quote(&quoted("hub.cs", 5, Some(9), "}"), text).unwrap_err();
        assert!(past.contains("not in the file"), "{past}");
        assert!(check_quote(&item("hub.cs", 2), text).is_err());
    }

    #[test]
    fn citations_are_read_at_their_revision() {
        assert_eq!(
            locate("dotnet/aspnetcore@v8.0.34:src/Hub.cs", Some("abc")),
            Ok(Location {
                repo: Some("dotnet/aspnetcore".into()),
                rev: "v8.0.34".into(),
                path: "src/Hub.cs".into(),
            })
        );
        assert_eq!(locate("src/Hub.cs", Some("abc")).unwrap().rev, "abc");
        assert!(locate("src/Hub.cs", None).is_err());
        let mut s = Sources {
            commit: Some("abc".into()),
            ..Sources::default()
        };
        s.evidence.insert(
            "step.close.read".into(),
            vec![quoted("src/Hub.cs", 1, None, "Read();")],
        );
        s.contradicted_by.insert(
            "calls_end_before_close".into(),
            vec![quoted("other@v1:Lib.cs", 2, None, "Run();")],
        );
        let mut seen = Vec::new();
        let rows = check_citations(&s, &mut |repo, rev, path| {
            seen.push(format!("{repo:?} {rev} {path}"));
            Ok("Read();\nWait();\n".to_string())
        });
        assert_eq!(seen, ["None abc src/Hub.cs", "Some(\"other\") v1 Lib.cs"]);
        assert!(rows[0].ok);
        assert!(!rows[1].ok);
        assert_eq!(rows[1].fact, "contradicted_by.calls_end_before_close");
    }

    #[test]
    fn a_hypothesis_without_source_is_explored_both_ways() {
        let s = Sources::default();
        let u = resolve(&HYPS, &s, &BTreeMap::new());
        assert_eq!(u[0].how, Use::BothWays);
        assert_eq!(u[0].how.runs(), &[false, true]);
    }

    #[test]
    fn the_sources_decide_unless_the_command_line_chose() {
        let mut s = Sources::default();
        s.contradicted_by
            .insert("calls_end_before_close".into(), vec![item("hub.cs", 12)]);
        let u = resolve(&HYPS, &s, &BTreeMap::new());
        assert_eq!(u[0].how, Use::Withdrawn);
        assert_eq!(
            u[0].support,
            Support::Contradicted(vec!["hub.cs:12".into()])
        );
        let chosen = BTreeMap::from([("calls_end_before_close".to_string(), true)]);
        let u = resolve(&HYPS, &s, &chosen);
        assert_eq!((u[0].how, u[0].chosen), (Use::Assumed, true));
    }

    #[test]
    fn unknown_facts_and_empty_sources_are_errors() {
        let mut s = Sources::default();
        s.evidence
            .insert("step.close.remove".into(), vec![item("hub.cs", 40)]);
        s.evidence
            .insert("step.open.load".into(), vec![item("", 1)]);
        s.evidence
            .insert("assumes.calls_end_before_close".into(), vec![item("x", 1)]);
        s.contradicted_by
            .insert("calls_end_before_close".into(), vec![item("y", 2)]);
        let errors = s.validate(&STEPS, &HYPS);
        assert_eq!(errors.len(), 3, "{errors:?}");
        assert_eq!(s.step("close.remove"), vec!["hub.cs:40".to_string()]);
        assert_eq!(s.unsourced_steps(&STEPS), vec!["close.read"]);
    }
}
