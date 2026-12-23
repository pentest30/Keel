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
pub struct KindOfStep<'a> {
    pub key: &'a str,
    pub text: &'a str,
}

/// A kind of step of a native sketch, whose texts are constants.
pub type StepKind = KindOfStep<'static>;

/// A hypothesis of a sketch: what the model excludes when it is assumed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Hypothesis<'a> {
    pub key: &'a str,
    pub statement: &'a str,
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
pub struct HypothesisUse<'a> {
    pub key: &'a str,
    pub statement: &'a str,
    pub support: Support,
    #[serde(rename = "use")]
    pub how: Use,
    /// True when the command line chose, over the sources.
    pub chosen: bool,
}

impl HypothesisUse<'_> {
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
    pub fn validate(&self, steps: &[KindOfStep], hypotheses: &[Hypothesis]) -> Vec<String> {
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
    pub fn unsourced_steps<'a>(&self, steps: &[KindOfStep<'a>]) -> Vec<&'a str> {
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

/// Where a citation's quote is, in its file at its revision.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CitationState {
    /// Within the cited lines.
    Found,
    /// In the file, not within the cited lines.
    Elsewhere,
    /// Not in the file.
    Missing,
    /// Not checked: the citation names no line or quote, or its file could not be read.
    Unreadable,
}

/// Why a cited file could not be read. The reasons name no directory: the same citation
/// reads the same from the command line and from a dossier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadFailure {
    /// No clone of the repository is given.
    NoClone,
    /// The clone given is not a git repository.
    NotAClone,
    /// The revision is not in the clone.
    UnknownRevision,
    /// The path is not in the revision.
    NotAtRevision,
    /// Git could not be run.
    Git(String),
}

impl ReadFailure {
    /// The reason, for a citation read at `at`.
    pub fn reason(&self, at: &Location) -> String {
        let clone = match &at.repo {
            None => "the code base".to_string(),
            Some(r) => format!("repository '{r}'"),
        };
        match self {
            ReadFailure::NoClone => format!("no clone of {clone} is given"),
            ReadFailure::NotAClone => format!("the clone of {clone} is not a git repository"),
            ReadFailure::UnknownRevision => {
                format!("revision '{}' is not in the clone of {clone}", at.rev)
            }
            ReadFailure::NotAtRevision => {
                format!("{} is not in revision '{}' of {clone}", at.path, at.rev)
            }
            ReadFailure::Git(e) => format!("git could not be run: {e}"),
        }
    }
}

/// One citation checked against the cited file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CitationCheck {
    /// `<fact>/<n>`: the `n`-th citation of the fact, from 0.
    pub id: String,
    /// `step.<key>`, `assumes.<key>` or `contradicted_by.<key>`.
    pub fact: String,
    /// As the text outputs write it: `src/a.ts:12-14`.
    pub citation: String,
    pub state: CitationState,
    /// The lines the quote starts at when it is elsewhere, three at most.
    pub lines: Vec<u32>,
    /// Why it is not found, or why it could not be checked.
    pub detail: String,
}

impl CitationCheck {
    /// Found within its lines: what `keel sources check` prints as `ok`.
    pub fn ok(&self) -> bool {
        self.state == CitationState::Found
    }
}

/// The lines the quote of a check starts at, at most this many.
const LINES_SHOWN: usize = 3;

fn squeeze(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn lines_text(line: u32, end: u32) -> String {
    if line == end {
        format!("line {line}")
    } else {
        format!("lines {line}-{end}")
    }
}

/// Where a quote is in the text of its file, whitespace aside: within lines
/// `line..=end_line`, elsewhere (with the lines it starts at), or nowhere. A citation
/// with no line or no quote is unreadable.
pub fn quote_state(e: &Evidence, text: &str) -> (CitationState, Vec<u32>, String) {
    if let Some(reason) = unchecked(e) {
        return (CitationState::Unreadable, Vec::new(), reason);
    }
    let (line, quote) = (e.line.unwrap_or(0), e.quote.as_deref().unwrap_or(""));
    let end = e.end_line.unwrap_or(line);
    let want = squeeze(quote);
    let lines: Vec<&str> = text.lines().collect();
    let cited = lines_text(line, end);
    let in_file = line >= 1 && end >= line && end as usize <= lines.len();
    if in_file && squeeze(&lines[line as usize - 1..end as usize].join("\n")).contains(&want) {
        return (CitationState::Found, Vec::new(), String::new());
    }
    // The file squeezed, each word with the line it is on: a quote starts on the line of
    // the word its first character falls in.
    let mut squeezed = String::new();
    let mut starts: Vec<(usize, u32)> = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        for word in l.split_whitespace() {
            if !squeezed.is_empty() {
                squeezed.push(' ');
            }
            starts.push((squeezed.len(), i as u32 + 1));
            squeezed.push_str(word);
        }
    }
    let mut at: Vec<u32> = Vec::new();
    for (offset, _) in squeezed.match_indices(want.as_str()) {
        let n = match starts.partition_point(|(o, _)| *o <= offset) {
            0 => 1,
            i => starts[i - 1].1,
        };
        if !at.contains(&n) {
            at.push(n);
        }
        if at.len() == LINES_SHOWN {
            break;
        }
    }
    let not_there = if in_file {
        format!("the quote is not in {cited}")
    } else {
        let are = if line == end { "is" } else { "are" };
        format!("{cited} {are} not in the file ({} lines)", lines.len())
    };
    if at.is_empty() {
        let detail = if in_file {
            format!("{not_there}, nor elsewhere in the file")
        } else {
            format!("{not_there}, nor is the quote")
        };
        return (CitationState::Missing, at, detail);
    }
    let list = at.iter().map(u32::to_string).collect::<Vec<_>>().join(", ");
    let plural = if at.len() == 1 { "" } else { "s" };
    let detail = format!("{not_there}; the file holds it starting at line{plural} {list}");
    (CitationState::Elsewhere, at, detail)
}

/// Why a citation cannot be checked whatever its file says: it names no line, no quote,
/// or an empty one.
fn unchecked(e: &Evidence) -> Option<String> {
    if e.line.is_none() {
        return Some("the citation names no line".into());
    }
    match e.quote.as_deref() {
        None => Some("the citation quotes no code to look for".into()),
        Some(q) if squeeze(q).is_empty() => Some("the quote is empty".into()),
        Some(_) => None,
    }
}

/// Checks one citation, the `index`-th of `fact`, reading its file with `read`
/// (`repo` being `None` for the code base). Nothing is read for a citation that cannot be
/// checked.
pub fn check_citation(
    fact: &str,
    index: usize,
    e: &Evidence,
    commit: Option<&str>,
    read: &mut impl FnMut(Option<&str>, &str, &str) -> Result<String, ReadFailure>,
) -> CitationCheck {
    let (state, lines, detail) = match unchecked(e) {
        Some(reason) => (CitationState::Unreadable, Vec::new(), reason),
        None => match locate(&e.source, commit) {
            Err(reason) => (CitationState::Unreadable, Vec::new(), reason),
            Ok(at) => match read(at.repo.as_deref(), &at.rev, &at.path) {
                Ok(text) => quote_state(e, &text),
                Err(f) => (CitationState::Unreadable, Vec::new(), f.reason(&at)),
            },
        },
    };
    CitationCheck {
        id: format!("{fact}/{index}"),
        fact: fact.to_string(),
        citation: cite(e),
        state,
        lines,
        detail,
    }
}

/// Checks every citation of the sources, by fact then position as `citations` lists them,
/// reading each cited file once with `read`.
pub fn check_citations(
    s: &Sources,
    read: &mut impl FnMut(Option<&str>, &str, &str) -> Result<String, ReadFailure>,
) -> Vec<CitationCheck> {
    type Key = (Option<String>, String, String);
    let mut cache: BTreeMap<Key, Result<String, ReadFailure>> = BTreeMap::new();
    let mut once = |repo: Option<&str>, rev: &str, path: &str| {
        let key = (repo.map(str::to_string), rev.to_string(), path.to_string());
        cache
            .entry(key)
            .or_insert_with(|| read(repo, rev, path))
            .clone()
    };
    let contradicted = s
        .contradicted_by
        .iter()
        .map(|(key, es)| (format!("contradicted_by.{key}"), es));
    s.evidence
        .iter()
        .map(|(fact, es)| (fact.clone(), es))
        .chain(contradicted)
        .flat_map(|(fact, es)| {
            es.iter()
                .enumerate()
                .map(|(i, e)| check_citation(&fact, i, e, s.commit.as_deref(), &mut once))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Reads a file at a revision of a clone with `git show`. A failure says which of the
/// clone, the revision or the path is missing, without git's own words, which may name
/// the directory.
pub fn git_show(dir: &std::path::Path, rev: &str, path: &str) -> Result<String, ReadFailure> {
    if !dir.is_dir() {
        return Err(ReadFailure::NotAClone);
    }
    if rev.starts_with('-') {
        return Err(ReadFailure::UnknownRevision);
    }
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .map_err(|e| ReadFailure::Git(e.kind().to_string()))
    };
    let out = git(&["show", &format!("{rev}:{path}")])?;
    if out.status.success() {
        let text = String::from_utf8_lossy(&out.stdout);
        return Ok(text.strip_prefix('\u{feff}').unwrap_or(&text).to_string());
    }
    if !git(&["rev-parse", "--git-dir"])?.status.success() {
        return Err(ReadFailure::NotAClone);
    }
    let tree = format!("{rev}^{{tree}}");
    if !git(&["rev-parse", "--verify", "--quiet", &tree])?
        .status
        .success()
    {
        return Err(ReadFailure::UnknownRevision);
    }
    Err(ReadFailure::NotAtRevision)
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
pub fn resolve<'a>(
    hypotheses: &[Hypothesis<'a>],
    sources: &Sources,
    chosen: &BTreeMap<String, bool>,
) -> Vec<HypothesisUse<'a>> {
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

    const HUB: &str = "class Hub {\n    if (x)\n        return;\n    Save();\n}\n    Save();\n";

    fn state(e: &Evidence, text: &str) -> (CitationState, Vec<u32>) {
        let (state, lines, _) = quote_state(e, text);
        (state, lines)
    }

    #[test]
    fn a_quote_in_its_lines_is_found_whitespace_aside() {
        let found = (CitationState::Found, vec![]);
        assert_eq!(
            state(&quoted("hub.cs", 2, Some(3), "if (x) return;"), HUB),
            found
        );
        assert_eq!(state(&quoted("hub.cs", 4, None, "Save();"), HUB), found);
        assert_eq!(
            quote_state(&quoted("hub.cs", 4, None, "Save();"), HUB).2,
            ""
        );
    }

    #[test]
    fn a_quote_elsewhere_gives_each_line_it_starts_at() {
        let (s, lines, detail) = quote_state(&quoted("hub.cs", 2, None, "Save();"), HUB);
        assert_eq!((s, lines), (CitationState::Elsewhere, vec![4, 6]));
        assert!(detail.contains("starting at lines 4, 6"), "{detail}");
        // Written on one line, the quote spans two lines of the file: one cited line does
        // not hold it, the file does, from line 2.
        assert_eq!(
            state(&quoted("hub.cs", 2, None, "if (x) return;"), HUB),
            (CitationState::Elsewhere, vec![2])
        );
        assert_eq!(
            state(&quoted("hub.cs", 5, None, "if (x) return;"), HUB),
            (CitationState::Elsewhere, vec![2])
        );
    }

    #[test]
    fn a_quote_the_file_does_not_hold_is_missing() {
        let (s, lines, detail) = quote_state(&quoted("hub.cs", 4, None, "Flush();"), HUB);
        assert_eq!((s, lines), (CitationState::Missing, vec![]));
        assert!(detail.contains("nor elsewhere"), "{detail}");
    }

    #[test]
    fn lines_past_the_end_of_the_file_never_hold_the_quote() {
        let (s, lines, detail) = quote_state(&quoted("hub.cs", 5, Some(9), "}"), HUB);
        assert_eq!((s, lines), (CitationState::Elsewhere, vec![5]));
        assert!(detail.contains("not in the file (6 lines)"), "{detail}");
        assert_eq!(
            state(&quoted("hub.cs", 0, None, "class Hub {"), HUB),
            (CitationState::Elsewhere, vec![1])
        );
    }

    fn check(e: &Evidence, commit: Option<&str>, read: Result<&str, ReadFailure>) -> CitationCheck {
        let mut reads = 0;
        let row = check_citation(
            "step.close.read",
            0,
            e,
            commit,
            &mut |_: Option<&str>, _: &str, _: &str| {
                reads += 1;
                read.clone().map(str::to_string)
            },
        );
        assert!(reads <= 1);
        row
    }

    #[test]
    fn a_citation_that_cannot_be_read_is_unreadable_with_its_reason() {
        let unreadable = |row: CitationCheck| {
            assert_eq!(row.state, CitationState::Unreadable);
            assert!(row.lines.is_empty());
            row.detail
        };
        let no_line = Evidence {
            line: None,
            ..quoted("other@v1:Lib.cs", 1, None, "Run();")
        };
        // What the citation lacks comes first: a document or a person is cited without
        // a line, and nothing is read for it.
        assert_eq!(
            unreadable(check(&no_line, None, Ok(""))),
            "the citation names no line"
        );
        assert_eq!(
            unreadable(check(&item("hub.cs", 2), Some("v1"), Ok(HUB))),
            "the citation quotes no code to look for"
        );
        assert_eq!(
            unreadable(check(&quoted("hub.cs", 2, None, " "), Some("v1"), Ok(HUB))),
            "the quote is empty"
        );
        assert_eq!(
            unreadable(check(&quoted("hub.cs", 2, None, "x"), None, Ok(HUB))),
            "the sources name no commit to read the code base at"
        );
        let lib = quoted("other@v1:Lib.cs", 2, None, "Run();");
        for (failure, reason) in [
            (
                ReadFailure::NoClone,
                "no clone of repository 'other' is given",
            ),
            (
                ReadFailure::NotAClone,
                "the clone of repository 'other' is not a git repository",
            ),
            (
                ReadFailure::UnknownRevision,
                "revision 'v1' is not in the clone of repository 'other'",
            ),
            (
                ReadFailure::NotAtRevision,
                "Lib.cs is not in revision 'v1' of repository 'other'",
            ),
        ] {
            assert_eq!(unreadable(check(&lib, None, Err(failure))), reason);
        }
        assert_eq!(
            unreadable(check(
                &quoted("src/Hub.cs", 2, None, "x"),
                Some("v1"),
                Err(ReadFailure::NoClone)
            )),
            "no clone of the code base is given"
        );
    }

    #[test]
    fn each_cited_file_is_read_once_at_its_revision() {
        let mut s = Sources {
            commit: Some("abc".into()),
            ..Sources::default()
        };
        s.evidence.insert(
            "step.close.read".into(),
            vec![
                quoted("src/Hub.cs", 1, None, "Read();"),
                quoted("src/Hub.cs", 1, None, "Wait();"),
            ],
        );
        s.contradicted_by.insert(
            "calls_end_before_close".into(),
            vec![quoted("other@v1:Lib.cs", 2, None, "Run();")],
        );
        let mut seen = Vec::new();
        let rows = check_citations(&s, &mut |repo: Option<&str>, rev: &str, path: &str| {
            seen.push(format!("{repo:?} {rev} {path}"));
            Ok("Read();\nWait();\n".to_string())
        });
        assert_eq!(seen, ["None abc src/Hub.cs", "Some(\"other\") v1 Lib.cs"]);
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "step.close.read/0",
                "step.close.read/1",
                "contradicted_by.calls_end_before_close/0"
            ]
        );
        let states: Vec<CitationState> = rows.iter().map(|r| r.state).collect();
        assert_eq!(
            states,
            [
                CitationState::Found,
                CitationState::Elsewhere,
                CitationState::Missing
            ]
        );
        assert_eq!(rows[1].lines, [2]);
        assert_eq!(rows[2].fact, "contradicted_by.calls_end_before_close");
        assert_eq!(rows[0].citation, "src/Hub.cs:1");
        assert!(rows[0].ok() && !rows[1].ok());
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
