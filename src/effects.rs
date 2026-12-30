//! Inventory of effects: what does the code do outside that the sketch does not say?
//!
//! `sourcing` goes from the model to the code: a step cites lines that exist. This goes the
//! other way. A reader of the code (`tools/csharp-effects`) lists every call that leaves
//! it, from the entry methods of a flow; a catalogue says what each one does; a links file
//! ties each effect to steps of a sketch, or sets it aside with a reason
//! (docs/effects-format.md). An effect with neither is undecided, and shows.
//!
//! Keel never reads C#: the inventory file is the contract. Nothing here changes a verdict.

use crate::effect_order::Flow;
use crate::evidence::Evidence;
use crate::predictions::{hex, sha256};
use crate::sketch_file::{CheckError, Sketch};
use crate::sketch_replay::Model;
use crate::sourcing::{CitationState, ReadFailure, check_citation};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::LazyLock;

/// What an inventory with nothing undecided says, printed with every report.
pub const SCOPE: &str = "Nothing undecided does not prove that the model is complete: the inventory holds the calls the reader can see, and a link is a claim that nothing here checks. No verdict changes.";

/// A path of the inventory that is not a call: the entry itself, and a catch that can end
/// without rethrowing.
const ENTRY: &str = "entry";
const SWALLOW: &str = "swallow";
const UNKNOWN: &str = "unknown";
const NONE: &str = "none";
/// What the inventory itself can say of a call: a method declared as a request has a name of
/// the code, which no catalogue knows.
const HTTP: &str = "http";
/// A call that may run again the function it is given.
const RETRY: &str = "retry";

// ---------------------------------------------------------------- the inventory

/// What the reader read, and what it saw and only counted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadScope {
    pub projects: usize,
    pub files: usize,
    pub methods_reached: usize,
    pub properties: usize,
    pub operators: usize,
    pub compile_errors: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_references: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Form {
    Entry,
    Call,
    Catch,
    Recursion,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Call {
    pub(crate) id: String,
    /// The call in the code, whatever path leads to it. Its id when the reader gives none.
    #[serde(default)]
    pub(crate) place: String,
    pub(crate) form: Form,
    pub(crate) callee: String,
    #[serde(default)]
    overrides: Vec<String>,
    /// The request to another program that the method called is known to be: its verb and its route,
    /// or `WCF` and its contract.
    pub(crate) request: Option<String>,
    /// The database lock that it takes or gives back, when its text does nothing else.
    pub(crate) lock: Option<String>,
    pub(crate) source: String,
    pub(crate) line: u32,
    end_line: Option<u32>,
    quote: String,
    #[serde(default, rename = "loop")]
    in_loop: bool,
    pub(crate) unresolved: Option<String>,
    /// The places of the calls that receive the function this one is written in.
    #[serde(default)]
    given_to: Vec<String>,
    /// What it runs is a function written where the caller hands it over, and listed there.
    #[serde(default)]
    pub(crate) read_elsewhere: bool,
    /// Why the path may be wrong.
    approximate: Option<String>,
    /// The class that handles what a mediator is given is known, and followed.
    #[serde(default)]
    pub(crate) handled: bool,
    /// The methods that a person declares it to lead to.
    #[serde(default)]
    pub(crate) leads_to: Vec<String>,
    /// The places of the declared calls that the path goes through.
    #[serde(default)]
    through: Vec<String>,
}

/// Where a person declares that a call leads: the reader could not follow it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Declared {
    pub place: String,
    /// The method that a path must go through for the declaration to hold; any path without it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    pub to: Vec<String>,
    pub why: String,
    /// Why no call of the flow matches it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stale: Option<String>,
}

/// A method that a call of the flow would run if a class existed for it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotFollowed {
    pub member: String,
    pub source: String,
    pub line: u32,
    pub why: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawNotReached {
    member: String,
    source: String,
    line: u32,
    callees: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawInventory {
    format: u32,
    program: String,
    commit: String,
    entries: Vec<String>,
    read: ReadScope,
    #[serde(default)]
    declared: Vec<Declared>,
    calls: Vec<Call>,
    #[serde(default)]
    flows: Vec<Flow>,
    #[serde(default)]
    not_followed: Vec<NotFollowed>,
    #[serde(default)]
    not_reached: Vec<RawNotReached>,
}

/// An inventory as a reader wrote it.
#[derive(Clone, Debug)]
pub struct Inventory {
    pub program: String,
    pub commit: String,
    pub entries: Vec<String>,
    pub read: ReadScope,
    declared: Vec<Declared>,
    pub(crate) calls: Vec<Call>,
    /// The ways through each method, when the reader gives them.
    pub(crate) flows: Vec<Flow>,
    not_followed: Vec<NotFollowed>,
    not_reached: Vec<RawNotReached>,
    pub sha256: String,
}

impl Inventory {
    pub fn parse(json: &str) -> Result<Inventory, String> {
        let mut raw: RawInventory =
            serde_json::from_str(json.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
        if raw.format != 1 {
            return Err(format!("format: {} is not 1", raw.format));
        }
        let mut ids = HashSet::new();
        for (i, c) in raw.calls.iter().enumerate() {
            if !ids.insert(&c.id) {
                return Err(format!("calls[{i}].id: '{}' given twice", c.id));
            }
        }
        if !raw.calls.iter().any(|c| c.form == Form::Entry) {
            return Err("calls: no entry, so nothing was read".into());
        }
        for c in &mut raw.calls {
            if c.place.is_empty() {
                c.place.clone_from(&c.id);
            }
        }
        // Two calls under one place would be decided together, unseen.
        let mut lines: HashMap<&str, (&str, u32, &str)> = HashMap::new();
        for (i, c) in raw.calls.iter().enumerate() {
            let at = (c.source.as_str(), c.line, c.callee.as_str());
            if *lines.entry(&c.place).or_insert(at) != at {
                return Err(format!(
                    "calls[{i}].place: '{}' is given to two calls of the code",
                    c.place
                ));
            }
        }
        for (i, c) in raw.calls.iter().enumerate() {
            for (field, places) in [("given_to", &c.given_to), ("through", &c.through)] {
                if let Some(p) = places.iter().find(|p| !lines.contains_key(p.as_str())) {
                    return Err(format!("calls[{i}].{field}: no call has the place '{p}'"));
                }
            }
        }
        // A declared call that is not listed would hide what else it may lead to.
        for (i, d) in raw.declared.iter().enumerate() {
            if d.stale.is_none() && !lines.contains_key(d.place.as_str()) {
                let p = &d.place;
                return Err(format!("declared[{i}]: no call has the place '{p}'"));
            }
        }
        crate::effect_order::check(&raw.flows)?;
        Ok(Inventory {
            program: raw.program,
            commit: raw.commit,
            entries: raw.entries,
            read: raw.read,
            declared: raw.declared,
            calls: raw.calls,
            flows: raw.flows,
            not_followed: raw.not_followed,
            not_reached: raw.not_reached,
            sha256: hex(&sha256(json.as_bytes())),
        })
    }
}

// ---------------------------------------------------------------- the catalogue

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCatalogue {
    #[serde(rename = "format")]
    _format: u32,
    #[serde(rename = "note")]
    _note: String,
    kinds: BTreeMap<String, Vec<String>>,
    none: Vec<String>,
}

/// What a method does outside, by its full name: patterns with their kind.
struct Catalogue(Vec<(String, String)>);

static CATALOGUE: LazyLock<Catalogue> = LazyLock::new(|| {
    let raw: RawCatalogue = serde_json::from_str(include_str!("effects/catalogue.json"))
        .expect("the catalogue is valid");
    let none = raw.none.into_iter().map(|p| (p, NONE.to_string()));
    let kinds = raw.kinds.into_iter();
    let kinds = kinds.flat_map(|(k, ps)| ps.into_iter().map(move |p| (p, k.clone())));
    // On a tie, the last one wins: a kind, which shows, rather than `none`, which hides.
    Catalogue(none.chain(kinds).collect())
});

/// `*` stands for any text, dots included.
fn matches(pattern: &str, name: &str) -> bool {
    let Some((head, rest)) = pattern.split_once('*') else {
        return pattern == name;
    };
    let Some(mut left) = name.strip_prefix(head) else {
        return false;
    };
    let mut parts = rest.split('*').peekable();
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            return left.ends_with(part);
        }
        match left.find(part) {
            Some(at) => left = &left[at + part.len()..],
            None => return false,
        }
    }
    true
}

impl Catalogue {
    /// The kind of the pattern that says the most about a name: the one with the most text.
    fn find(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .filter(|(p, _)| matches(p, name))
            .max_by_key(|(p, _)| p.len() - p.matches('*').count())
            .map(|(_, kind)| kind.as_str())
    }

    fn kind(&self, c: &Call) -> &str {
        match c.form {
            Form::Entry => return ENTRY,
            Form::Catch => return SWALLOW,
            Form::Recursion => return NONE,
            Form::Call => {}
        }
        if c.read_elsewhere {
            return NONE;
        }
        if c.unresolved.is_some() {
            return UNKNOWN;
        }
        if c.request.is_some() {
            return HTTP;
        }
        if let Some(kind) = self.find(&c.callee) {
            return kind;
        }
        // A driver's command overrides the base library's: what is known of the one holds for
        // the other, but not that it does nothing.
        let known = c.overrides.iter().find_map(|o| self.find(o));
        known.filter(|k| *k != NONE).unwrap_or(UNKNOWN)
    }
}

/// What a call does outside, for the order of the effects.
pub(crate) fn kind_of(c: &Call) -> &str {
    CATALOGUE.kind(c)
}

/// The kind the catalogue gives a method, `None` when it does not know it.
pub fn catalogued(callee: &str) -> Option<&'static str> {
    CATALOGUE.find(callee)
}

/// The patterns that say a method does nothing outside.
pub fn none_patterns() -> Vec<&'static str> {
    let all = CATALOGUE.0.iter();
    all.filter(|(_, k)| k == NONE)
        .map(|(p, _)| p.as_str())
        .collect()
}

// ---------------------------------------------------------------- the links

/// What a decision is about: the effect of one path, or every path to one place, with their
/// number.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Target<'a> {
    Effect(&'a str),
    Place(&'a str, usize),
}

impl<'a> Target<'a> {
    fn new(
        effect: &'a Option<String>,
        place: &'a Option<String>,
        paths: Option<usize>,
    ) -> Option<Target<'a>> {
        match (effect, place, paths) {
            (Some(e), None, None) => Some(Target::Effect(e)),
            (None, Some(p), Some(n)) => Some(Target::Place(p, n)),
            _ => None,
        }
    }

    fn name(self) -> &'a str {
        match self {
            Target::Effect(s) | Target::Place(s, _) => s,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Link {
    effect: Option<String>,
    place: Option<String>,
    paths: Option<usize>,
    quote: String,
    steps: Vec<String>,
    #[serde(default, rename = "note")]
    _note: Value,
}

impl Link {
    fn target(&self) -> Option<Target<'_>> {
        Target::new(&self.effect, &self.place, self.paths)
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Aside {
    effect: Option<String>,
    place: Option<String>,
    paths: Option<usize>,
    quote: Option<String>,
    callee: Option<String>,
    why: String,
    #[serde(default, rename = "note")]
    _note: Value,
}

impl Aside {
    fn target(&self) -> Option<Target<'_>> {
        Target::new(&self.effect, &self.place, self.paths)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLinks {
    format: u32,
    sketch: String,
    #[serde(default)]
    links: Vec<Link>,
    #[serde(default)]
    outside: Vec<Aside>,
    #[serde(default, rename = "note")]
    _note: Value,
}

/// A links file, checked against its sketch.
#[derive(Clone, Debug)]
pub struct Links {
    links: Vec<Link>,
    outside: Vec<Aside>,
    pub sha256: String,
}

impl Links {
    pub fn parse(json: &str, sketch: &Sketch) -> Result<Links, Vec<CheckError>> {
        let error = |path: String, reason: String| CheckError { path, reason };
        let raw: RawLinks = serde_json::from_str(json.trim_start_matches('\u{feff}'))
            .map_err(|e| vec![error("links".into(), e.to_string())])?;
        let mut errs = Vec::new();
        if raw.format != 1 {
            errs.push(error("format".into(), format!("{} is not 1", raw.format)));
        }
        if raw.sketch != sketch.name() {
            let reason = format!("links for '{}', not for '{}'", raw.sketch, sketch.name());
            errs.push(error("sketch".into(), reason));
        }
        let kinds: Vec<String> = sketch.kinds().into_iter().map(|(k, _)| k).collect();
        // An effect or a place is decided once: two answers would hide that one is wrong.
        let mut once = HashSet::new();
        let mut decided = |errs: &mut Vec<CheckError>, path: &str, target: Target| {
            let (what, name) = match target {
                Target::Effect(e) => ("effect", e),
                Target::Place(p, _) => ("place", p),
            };
            if !once.insert((what, name.to_string())) {
                let reason = format!("{what} '{name}' decided twice");
                errs.push(error(format!("{path}.{what}"), reason));
            }
        };
        for (i, l) in raw.links.iter().enumerate() {
            match l.target() {
                Some(t) => decided(&mut errs, &format!("links[{i}]"), t),
                None => errs.push(error(
                    format!("links[{i}]"),
                    "takes an effect, or a place and its number of paths".into(),
                )),
            }
            if l.steps.is_empty() {
                let reason = "no step: put the effect in outside, with a reason".to_string();
                errs.push(error(format!("links[{i}].steps"), reason));
            }
            for (j, s) in l.steps.iter().enumerate() {
                let path = format!("links[{i}].steps[{j}]");
                if !kinds.contains(s) {
                    errs.push(error(path, format!("the sketch has no step '{s}'")));
                } else if l.steps[..j].contains(s) {
                    errs.push(error(path, format!("step '{s}' given twice")));
                }
            }
        }
        for (i, a) in raw.outside.iter().enumerate() {
            let path = format!("outside[{i}]");
            let bare = a.effect.is_none() && a.place.is_none() && a.paths.is_none();
            match (a.target(), &a.callee, &a.quote) {
                (Some(t), None, Some(_)) => decided(&mut errs, &path, t),
                (None, Some(_), None) if bare => {}
                _ => errs.push(error(
                    path.clone(),
                    "takes an effect and its quote, a place with its number of paths and its quote, or a callee alone".into(),
                )),
            }
            if a.why.trim().is_empty() {
                errs.push(error(format!("{path}.why"), "no reason given".into()));
            }
            // `*` alone would set every unknown call aside.
            if a.callee.as_ref().is_some_and(|c| c.starts_with('*')) {
                let reason = "a callee starts with a name, not with *".to_string();
                errs.push(error(format!("{path}.callee"), reason));
            }
        }
        if !errs.is_empty() {
            return Err(errs);
        }
        Ok(Links {
            links: raw.links,
            outside: raw.outside,
            sha256: hex(&sha256(json.as_bytes())),
        })
    }
}

// ---------------------------------------------------------------- the report

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Tied to steps of the sketch.
    Linked,
    /// Set aside with a reason.
    Outside,
    /// Decided for a call that no longer reads the same.
    Changed,
    Undecided,
}

/// One effect of the inventory and what the links say of it.
#[derive(Clone, Debug, Serialize)]
pub struct Effect {
    pub id: String,
    /// The call in the code: every path to it has the same place.
    pub place: String,
    pub kind: String,
    pub callee: String,
    /// The HTTP request it is declared to be.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
    pub source: String,
    pub line: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_line: Option<u32>,
    pub quote: String,
    /// On a path that a loop repeats.
    #[serde(rename = "loop", skip_serializing_if = "std::ops::Not::not")]
    pub in_loop: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unresolved: Option<String>,
    /// The retries that may repeat it: it is in a function given to them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub retried_by: Vec<String>,
    /// Why the path that leads here may be wrong.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approximate: Option<String>,
    /// The methods that a person declares it to lead to.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub leads_to: Vec<String>,
    /// The places of the declared calls that the path goes through.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub through: Vec<String>,
    pub state: State,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// The quote the links file holds, when the call reads otherwise now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub was: Option<String>,
    /// The number of paths the decision was taken for, when another number leads here now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub was_paths: Option<usize>,
    /// The events to record at these lines, with a map.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub record: Vec<String>,
    /// The quote read again at the inventory's commit, with a repository.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub citation: Option<CitationState>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub citation_detail: String,
}

impl Effect {
    fn lines(&self) -> String {
        match self.end_line {
            Some(end) => format!("{}:{}-{end}", self.source, self.line),
            None => format!("{}:{}", self.source, self.line),
        }
    }
}

/// What is undecided, in the form of the links file, ready to complete: a place when no path
/// to it is decided, an effect otherwise.
#[derive(Clone, Debug, Serialize)]
pub struct ToDecide {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effect: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paths: Option<usize>,
    pub quote: String,
    pub steps: Vec<String>,
}

/// A method that calls outside and that no entry reaches.
#[derive(Clone, Debug, Serialize)]
pub struct NotReached {
    pub member: String,
    pub source: String,
    pub line: u32,
    /// What it calls, with the kinds; the calls with no effect are left out.
    pub kinds: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub sketch: String,
    pub program: String,
    pub commit: String,
    pub entries: Vec<String>,
    pub sketch_sha256: String,
    pub links_sha256: String,
    pub inventory_sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub map_sha256: Option<String>,
    pub linked: usize,
    pub outside: usize,
    pub changed: usize,
    pub undecided: usize,
    /// The places in the code that the effects come from, and those with an undecided one.
    pub places: usize,
    pub places_undecided: usize,
    pub effects: Vec<Effect>,
    pub to_decide: Vec<ToDecide>,
    /// Decisions about effects the inventory no longer holds, callees that match no unknown
    /// call, and declared calls that match no call of the flow.
    pub stale: Vec<String>,
    /// Where calls that the reader could not follow lead, as a person declares it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub declared: Vec<Declared>,
    /// The steps no effect is tied to: a crash or a lapse has no code.
    pub steps_without_effect: Vec<String>,
    /// The events of the map that no effect gives, with a map.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub events_without_effect: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_followed: Vec<NotFollowed>,
    pub not_reached: Vec<NotReached>,
    /// Calls the catalogue says do nothing outside, by method.
    pub no_effect: BTreeMap<String, usize>,
    pub recursive: usize,
    pub citations_checked: bool,
    pub read: ReadScope,
    pub scope: &'static str,
}

impl Report {
    /// Every effect is decided, no decision is stale, and every quote read again is there.
    pub fn settled(&self) -> bool {
        self.undecided + self.changed == 0 && self.stale.is_empty() && self.misplaced() == 0
    }

    fn misplaced(&self) -> usize {
        let bad = |e: &&Effect| e.citation.is_some_and(|c| c != CitationState::Found);
        self.effects.iter().filter(bad).count()
    }
}

#[derive(Clone, Copy)]
enum Decision<'a> {
    Link(&'a Link),
    Aside(&'a Aside),
}

/// The effects by the place they come from.
struct Places<'a>(HashMap<&'a str, Vec<&'a Effect>>);

impl<'a> Places<'a> {
    fn new(effects: &'a [Effect]) -> Self {
        let mut at: HashMap<&str, Vec<&Effect>> = HashMap::new();
        for e in effects {
            at.entry(&e.place).or_default().push(e);
        }
        Places(at)
    }

    fn at(&self, e: &Effect) -> &[&'a Effect] {
        &self.0[e.place.as_str()]
    }
}

/// Reads a file at a revision of the code base.
pub type Read<'a> = &'a mut dyn FnMut(&str, &str) -> Result<String, ReadFailure>;

/// Joins an inventory, its links and the sketch; with a map, the events to record; with
/// `read`, the quotes read again at the inventory's commit.
pub fn report(
    sketch_text: &str,
    sketch: &Sketch,
    links: &Links,
    inventory: &Inventory,
    map: Option<&Model>,
    read: Option<Read>,
) -> Report {
    let kinds = sketch.kinds();
    let mut by_path: HashMap<&str, Decision> = HashMap::new();
    let mut by_place: HashMap<&str, (Decision, usize)> = HashMap::new();
    let decisions = links.links.iter().map(|l| (l.target(), Decision::Link(l)));
    let asides = links
        .outside
        .iter()
        .map(|a| (a.target(), Decision::Aside(a)));
    for (target, d) in decisions.chain(asides) {
        match target {
            Some(Target::Effect(e)) => drop(by_path.insert(e, d)),
            Some(Target::Place(p, n)) => drop(by_place.insert(p, (d, n))),
            None => {}
        }
    }
    // The paths to a place that a decision on it covers: those that need one, or all of them
    // when the catalogue says that none does.
    let mut paths_to: HashMap<&str, (usize, usize)> = HashMap::new();
    for c in inventory.calls.iter().filter(|c| c.form != Form::Recursion) {
        let (needed, all) = paths_to.entry(&c.place).or_default();
        *all += 1;
        *needed += usize::from(CATALOGUE.kind(c) != NONE || by_path.contains_key(c.id.as_str()));
    }
    let retries: HashMap<&str, String> = inventory
        .calls
        .iter()
        .filter(|c| CATALOGUE.kind(c) == RETRY)
        .map(|c| {
            let at = format!("{} at {}:{}", c.callee, c.source, c.line);
            (c.place.as_str(), at)
        })
        .collect();
    let mut used_callees = BTreeSet::new();
    let mut used_places = HashSet::new();
    let mut effects = Vec::new();
    let mut no_effect = BTreeMap::new();
    let mut recursive = 0;
    for c in &inventory.calls {
        let kind = CATALOGUE.kind(c);
        let (needed, all) = paths_to.get(c.place.as_str()).copied().unwrap_or_default();
        let paths = if needed > 0 { needed } else { all };
        // The decision on the path comes first. The person who decides may see more than the
        // catalogue: a decision on a call without an effect counts.
        let alone = by_path.get(c.id.as_str()).map(|d| (*d, paths));
        let covered = c.form != Form::Recursion && (kind != NONE || needed == 0);
        let decision = alone.or_else(|| {
            let found = by_place.get(c.place.as_str()).filter(|_| covered)?;
            used_places.insert(c.place.as_str());
            Some(*found)
        });
        if c.form == Form::Recursion {
            recursive += 1;
        }
        if kind == NONE && decision.is_none() {
            if c.form == Form::Call {
                *no_effect.entry(c.callee.clone()).or_insert(0) += 1;
            }
            continue;
        }
        let mut e = Effect {
            id: c.id.clone(),
            place: c.place.clone(),
            kind: kind.to_string(),
            callee: c.callee.clone(),
            request: c.request.clone(),
            source: c.source.clone(),
            line: c.line,
            end_line: c.end_line,
            quote: c.quote.clone(),
            in_loop: c.in_loop,
            unresolved: c.unresolved.clone(),
            retried_by: c
                .given_to
                .iter()
                .filter_map(|p| retries.get(p.as_str()).cloned())
                .collect(),
            approximate: c.approximate.clone(),
            leads_to: c.leads_to.clone(),
            through: c.through.clone(),
            state: State::Undecided,
            steps: Vec::new(),
            why: None,
            was: None,
            was_paths: None,
            record: Vec::new(),
            citation: None,
            citation_detail: String::new(),
        };
        if let Some((d, for_paths)) = decision {
            let quote = match d {
                Decision::Link(l) => {
                    e.state = State::Linked;
                    e.steps = l.steps.clone();
                    Some(&l.quote)
                }
                Decision::Aside(a) => {
                    e.state = State::Outside;
                    e.why = Some(a.why.clone());
                    a.quote.as_ref()
                }
            };
            if let Some(q) = quote.filter(|q| **q != c.quote) {
                e.state = State::Changed;
                e.was = Some(q.clone());
            }
            // A path more may be the call that nobody thought of.
            if for_paths != paths {
                e.state = State::Changed;
                e.was_paths = Some(for_paths);
            }
        } else if kind == UNKNOWN {
            let mut all = links.outside.iter().enumerate();
            let by_name = all.find(|(_, a)| {
                let callee = a.callee.as_deref();
                callee.is_some_and(|p| matches(p, &c.callee))
            });
            if let Some((i, a)) = by_name {
                used_callees.insert(i);
                e.state = State::Outside;
                e.why = Some(a.why.clone());
            }
        }
        if let Some(m) = map {
            for event in e.steps.iter().filter_map(|s| m.event_of(s)) {
                if !e.record.iter().any(|r| r == event) {
                    e.record.push(event.to_string());
                }
            }
        }
        effects.push(e);
    }
    let citations_checked = read.is_some();
    if let Some(read) = read {
        let mut cache: HashMap<String, Result<String, ReadFailure>> = HashMap::new();
        let mut once = |_: Option<&str>, rev: &str, path: &str| {
            let text = cache.entry(path.to_string());
            text.or_insert_with(|| read(rev, path)).clone()
        };
        for e in &mut effects {
            let cited = Evidence {
                source: e.source.clone(),
                line: Some(e.line),
                end_line: e.end_line,
                quote: Some(e.quote.clone()),
                note: None,
            };
            let check = check_citation(&e.id, 0, &cited, Some(&inventory.commit), &mut once);
            e.citation = Some(check.state);
            e.citation_detail = check.detail;
        }
    }

    let ids: HashSet<&str> = inventory.calls.iter().map(|c| c.id.as_str()).collect();
    let mut stale: Vec<String> = Vec::new();
    let decided = links.links.iter().filter_map(Link::target);
    for target in decided.chain(links.outside.iter().filter_map(Aside::target)) {
        let name = target.name();
        match target {
            Target::Effect(_) if !ids.contains(name) => stale.push(name.to_string()),
            Target::Place(..) if !paths_to.contains_key(name) => stale.push(name.to_string()),
            Target::Place(..) if !used_places.contains(name) => {
                stale.push(format!("{name} (every path to it is decided on its own)"));
            }
            _ => {}
        }
    }
    for (i, a) in links.outside.iter().enumerate() {
        if let Some(callee) = a.callee.as_ref().filter(|_| !used_callees.contains(&i)) {
            stale.push(format!("{callee} (matches no unknown call left to decide)"));
        }
    }
    for d in &inventory.declared {
        if let Some(why) = &d.stale {
            let (place, to) = (&d.place, d.to.join(", "));
            stale.push(format!("{place}, declared to lead to {to}: {why}"));
        }
    }

    let has_effect: HashSet<&String> = effects.iter().flat_map(|e| &e.steps).collect();
    let steps_without_effect = kinds
        .iter()
        .filter(|(k, _)| !has_effect.contains(k))
        .map(|(k, _)| k.clone())
        .collect();
    let events_without_effect = map.map(|m| {
        let given: HashSet<&String> = effects.iter().flat_map(|e| &e.record).collect();
        let events: BTreeSet<String> = kinds
            .iter()
            .filter_map(|(k, _)| m.event_of(k).map(str::to_string))
            .collect();
        events.into_iter().filter(|e| !given.contains(e)).collect()
    });
    let not_reached = inventory.not_reached.iter().filter_map(|n| {
        let kinds: BTreeMap<String, String> = n
            .callees
            .iter()
            .map(|c| (c.clone(), catalogued(c).unwrap_or(UNKNOWN).to_string()))
            .filter(|(_, k)| k != NONE)
            .collect();
        (!kinds.is_empty()).then(|| NotReached {
            member: n.member.clone(),
            source: n.source.clone(),
            line: n.line,
            kinds,
        })
    });
    let count = |s: State| effects.iter().filter(|e| e.state == s).count();
    let mut to_decide: Vec<ToDecide> = Vec::new();
    let places = Places::new(&effects);
    for e in effects.iter().filter(|e| e.state == State::Undecided) {
        let here = places.at(e);
        let whole = here.len() > 1 && here.iter().all(|o| o.state == State::Undecided);
        if whole && here[0].id != e.id {
            continue;
        }
        to_decide.push(ToDecide {
            effect: (!whole).then(|| e.id.clone()),
            place: whole.then(|| e.place.clone()),
            paths: whole.then_some(here.len()),
            quote: e.quote.clone(),
            steps: Vec::new(),
        });
    }
    let undecided_at = |e: &&Vec<&Effect>| e.iter().any(|e| e.state == State::Undecided);
    Report {
        sketch: sketch.name().to_string(),
        program: inventory.program.clone(),
        commit: inventory.commit.clone(),
        entries: inventory.entries.clone(),
        sketch_sha256: hex(&sha256(sketch_text.as_bytes())),
        links_sha256: links.sha256.clone(),
        inventory_sha256: inventory.sha256.clone(),
        map_sha256: map.map(|m| m.map_sha256.clone()),
        linked: count(State::Linked),
        outside: count(State::Outside),
        changed: count(State::Changed),
        undecided: count(State::Undecided),
        places: places.0.len(),
        places_undecided: places.0.values().filter(undecided_at).count(),
        to_decide,
        stale,
        declared: inventory.declared.clone(),
        steps_without_effect,
        events_without_effect,
        not_followed: inventory.not_followed.clone(),
        not_reached: not_reached.collect(),
        no_effect,
        recursive,
        citations_checked,
        read: inventory.read.clone(),
        effects,
        scope: SCOPE,
    }
}

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

/// The paths shown under one place; `--json` has them all.
const PATHS_SHOWN: usize = 4;

/// Whether two effects of one place are told once: they read the same but for their paths.
fn told_together(a: &Effect, b: &Effect) -> bool {
    a.place == b.place
        && a.state == b.state
        && a.kind == b.kind
        && a.steps == b.steps
        && a.why == b.why
        && a.was == b.was
        && a.was_paths == b.was_paths
        && a.retried_by == b.retried_by
}

/// ` on 2 of 8 paths`, when it is not all of them.
fn on_paths(n: usize, of: usize) -> String {
    if n == of {
        return String::new();
    }
    format!(" on {n} of {of} paths")
}

/// What some paths of a group say: each text once, with the number of paths it holds for.
fn say(out: &mut String, group: &[&Effect], label: &str, said: impl Fn(&Effect) -> Option<String>) {
    let mut texts: Vec<(String, usize)> = Vec::new();
    for text in group.iter().filter_map(|e| said(e)) {
        match texts.iter_mut().find(|(t, _)| *t == text) {
            Some((_, n)) => *n += 1,
            None => texts.push((text, 1)),
        }
    }
    for (text, n) in texts {
        let on = on_paths(n, group.len());
        let _ = writeln!(out, "      {label}: {text}{on}");
    }
}

/// The items of a list as one text, `None` when it is empty.
fn all_of(items: &[String], and: &str) -> Option<String> {
    (!items.is_empty()).then(|| items.join(and))
}

/// Effects told together, and all those of their place.
fn show(out: &mut String, group: &[&Effect], here: &[&Effect]) {
    let e = group[0];
    let repeated = match group.iter().filter(|e| e.in_loop).count() {
        0 => String::new(),
        n => format!("  (in a loop{})", on_paths(n, group.len())),
    };
    let _ = writeln!(out, "  {:<15} {}{repeated}", e.kind, e.lines());
    let _ = writeln!(out, "      {}", e.quote);
    if let Some(request) = &e.request {
        let _ = writeln!(out, "      request: {request}");
    }
    if here.len() > 1 {
        let _ = writeln!(out, "      place: {}", e.place);
        let others: Vec<String> = [
            (State::Undecided, "undecided"),
            (State::Changed, "changed"),
            (State::Linked, "linked"),
            (State::Outside, "set aside"),
        ]
        .into_iter()
        .filter_map(|(state, word)| {
            let others = here.iter().filter(|o| !told_together(o, e));
            let n = others.filter(|o| o.state == state).count();
            (n > 0).then(|| format!("{n} {word}"))
        })
        .collect();
        let _ = if others.is_empty() {
            writeln!(out, "      {} paths lead here", here.len())
        } else {
            let (n, all) = (group.len(), here.len());
            let others = others.join(", ");
            writeln!(
                out,
                "      {n} of the {all} paths that lead here; the others: {others}"
            )
        };
    }
    for e in &group[..group.len().min(PATHS_SHOWN)] {
        let _ = writeln!(out, "      path: {}", e.id);
    }
    if group.len() > PATHS_SHOWN {
        let more = group.len() - PATHS_SHOWN;
        let _ = writeln!(out, "      and {more} more (--json lists them)");
    }
    if let Some(u) = &e.unresolved {
        let _ = writeln!(out, "      not resolved: {u}");
    }
    for r in &e.retried_by {
        let _ = writeln!(out, "      retried by: {r}");
    }
    say(out, group, "approximate", |e| e.approximate.clone());
    say(out, group, "declared to lead to", |e| {
        all_of(&e.leads_to, ", ")
    });
    say(out, group, "through a declared call", |e| {
        all_of(&e.through, ", then ")
    });
    if let Some(was) = &e.was {
        let _ = writeln!(out, "      decided when it read: {was}");
    }
    if let Some(was) = e.was_paths {
        let _ = writeln!(out, "      decided for {}", plural(was, "path"));
    }
    if !e.steps.is_empty() {
        let _ = writeln!(out, "      steps: {}", e.steps.join(", "));
    }
    if !e.record.is_empty() {
        let _ = writeln!(out, "      record here: {}", e.record.join(", "));
    }
    if let Some(why) = &e.why {
        let _ = writeln!(out, "      why: {why}");
    }
    if e.citation.is_some_and(|c| c != CitationState::Found) {
        let _ = writeln!(out, "      citation: {}", e.citation_detail);
    }
}

/// The report as text: what is left to decide first.
pub fn render(r: &Report) -> String {
    let mut out = String::new();
    let places = Places::new(&r.effects);
    let _ = writeln!(
        out,
        "{} against the sketch '{}': {}, {} linked, {} set aside, {} undecided{}",
        r.program,
        r.sketch,
        plural(r.effects.len(), "effect"),
        r.linked,
        r.outside,
        r.undecided,
        match r.changed {
            0 => String::new(),
            n => format!(", {n} changed since decided"),
        }
    );
    let _ = writeln!(
        out,
        "  at {} in the code, {} with something undecided",
        plural(r.places, "place"),
        r.places_undecided
    );
    let through = r.effects.iter().filter(|e| !e.through.is_empty()).count();
    if through > 0 {
        let _ = writeln!(
            out,
            "  {} reached through a declared call: a claim, not read in the code",
            plural(through, "effect")
        );
    }
    let _ = writeln!(out, "  from {}, at {}", r.entries.join(", "), r.commit);
    if r.read.compile_errors > 0 {
        let _ = writeln!(
            out,
            "  the reader met {}: calls near them may be missing",
            plural(r.read.compile_errors, "compile error")
        );
    }
    if !r.read.missing_references.is_empty() {
        let missing = r.read.missing_references.join(", ");
        let _ = writeln!(out, "  libraries not found: {missing}");
    }
    for (state, title) in [
        (
            State::Undecided,
            "UNDECIDED: link each one to steps, or set it aside with a reason",
        ),
        (State::Changed, "CHANGED since it was decided: look again"),
        (State::Linked, "linked"),
        (State::Outside, "set aside"),
    ] {
        let mut groups: Vec<Vec<&Effect>> = Vec::new();
        let mut last: HashMap<&str, Vec<usize>> = HashMap::new();
        for e in r.effects.iter().filter(|e| e.state == state) {
            let same = last.entry(&e.place).or_default();
            match same.iter().find(|g| told_together(groups[**g][0], e)) {
                Some(g) => groups[*g].push(e),
                None => {
                    same.push(groups.len());
                    groups.push(vec![e]);
                }
            }
        }
        if !groups.is_empty() {
            let _ = writeln!(out, "\n{title}");
            groups
                .iter()
                .for_each(|g| show(&mut out, g, places.at(g[0])));
        }
    }
    let mut list = |title: &str, items: &[String]| {
        if !items.is_empty() {
            let _ = writeln!(out, "\n{title}");
            for i in items {
                let _ = writeln!(out, "  {i}");
            }
        }
    };
    list(
        "STALE: decided or declared, and no longer in the inventory",
        &r.stale,
    );
    list("steps with no effect", &r.steps_without_effect);
    if let Some(events) = &r.events_without_effect {
        list(
            "events of the map that no effect gives: nowhere to record them",
            events,
        );
    }
    let declared: Vec<String> = r
        .declared
        .iter()
        .filter(|d| d.stale.is_none())
        .map(|d| {
            let from = d.from.as_ref().map(|f| format!(", from {f}"));
            let (place, from) = (&d.place, from.unwrap_or_default());
            format!("{place}{from}: {} ({})", d.to.join(", "), d.why)
        })
        .collect();
    list(
        "declared by hand, where these calls lead: nothing checks that the list is right or whole",
        &declared,
    );
    let not_followed: Vec<String> = r
        .not_followed
        .iter()
        .map(|n| format!("{}  {}:{}  {}", n.member, n.source, n.line, n.why))
        .collect();
    list(
        "not followed, though a call of the flow may run it: a class of another project may exist",
        &not_followed,
    );
    let not_reached: Vec<String> = r
        .not_reached
        .iter()
        .map(|n| {
            let calls: Vec<String> = n.kinds.iter().map(|(c, k)| format!("{k}: {c}")).collect();
            format!(
                "{}  {}:{}  {}",
                n.member,
                n.source,
                n.line,
                calls.join("; ")
            )
        })
        .collect();
    list(
        "not reached from the entries, and calls outside (a framework may call it: name it as an entry if it is part of the flow)",
        &not_reached,
    );
    let _ = writeln!(
        out,
        "\nread: {}, {}, {} reached",
        plural(r.read.projects, "project"),
        plural(r.read.files, "file"),
        plural(r.read.methods_reached, "method"),
    );
    let _ = writeln!(
        out,
        "  only counted: {} with no effect outside, {}, {}, {}",
        plural(r.no_effect.values().sum(), "call"),
        plural(r.recursive, "recursive call"),
        plural(r.read.properties, "library property use"),
        plural(r.read.operators, "library operator"),
    );
    let citations = match (r.citations_checked, r.misplaced()) {
        (false, _) => "not checked: give the repository to read each quote again".to_string(),
        (true, 0) => format!("each quote found in its lines at {}", r.commit),
        (true, n) => format!("{n} not found in their lines at {}", r.commit),
    };
    let _ = writeln!(out, "  citations: {citations}");
    let _ = writeln!(out, "\n{}", r.scope);
    out
}
