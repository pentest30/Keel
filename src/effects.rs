//! Inventory of effects: what does the code do outside that the sketch does not say?
//!
//! `sourcing` goes from the model to the code: a step cites lines that exist. This goes the
//! other way. A reader of the code (`tools/csharp-effects`) lists every call that leaves
//! it, from the entry methods of a flow; a catalogue says what each one does; a links file
//! ties each effect to steps of a sketch, or sets it aside with a reason
//! (docs/effects-format.md). An effect with neither is undecided, and shows.
//!
//! Keel never reads C#: the inventory file is the contract. Nothing here changes a verdict.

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
enum Form {
    Entry,
    Call,
    Catch,
    Recursion,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Call {
    id: String,
    form: Form,
    callee: String,
    #[serde(default)]
    overrides: Vec<String>,
    source: String,
    line: u32,
    end_line: Option<u32>,
    quote: String,
    #[serde(default, rename = "loop")]
    in_loop: bool,
    unresolved: Option<String>,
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
    calls: Vec<Call>,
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
    calls: Vec<Call>,
    not_reached: Vec<RawNotReached>,
    pub sha256: String,
}

impl Inventory {
    pub fn parse(json: &str) -> Result<Inventory, String> {
        let raw: RawInventory =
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
        Ok(Inventory {
            program: raw.program,
            commit: raw.commit,
            entries: raw.entries,
            read: raw.read,
            calls: raw.calls,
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
        if c.unresolved.is_some() {
            return UNKNOWN;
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

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Link {
    effect: String,
    quote: String,
    steps: Vec<String>,
    #[serde(default, rename = "note")]
    _note: Value,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Aside {
    effect: Option<String>,
    quote: Option<String>,
    callee: Option<String>,
    why: String,
    #[serde(default, rename = "note")]
    _note: Value,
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
        // An effect is decided once: two answers would hide that one of them is wrong.
        let mut once = HashSet::new();
        let mut decided = |errs: &mut Vec<CheckError>, path: String, effect: &String| {
            if !once.insert(effect.clone()) {
                errs.push(error(path, format!("effect '{effect}' decided twice")));
            }
        };
        for (i, l) in raw.links.iter().enumerate() {
            decided(&mut errs, format!("links[{i}].effect"), &l.effect);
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
            match (&a.effect, &a.callee, &a.quote) {
                (Some(e), None, Some(_)) => decided(&mut errs, format!("{path}.effect"), e),
                (None, Some(_), None) => {}
                _ => errs.push(error(
                    path.clone(),
                    "takes an effect and its quote, or a callee alone".into(),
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
    pub kind: String,
    pub callee: String,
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
    pub state: State,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// The quote the links file holds, when the call reads otherwise now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub was: Option<String>,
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
    fn place(&self) -> String {
        match self.end_line {
            Some(end) => format!("{}:{}-{end}", self.source, self.line),
            None => format!("{}:{}", self.source, self.line),
        }
    }
}

/// An undecided effect in the form of the links file, ready to complete.
#[derive(Clone, Debug, Serialize)]
pub struct ToDecide {
    pub effect: String,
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
    pub effects: Vec<Effect>,
    pub to_decide: Vec<ToDecide>,
    /// Decisions about effects the inventory no longer holds, and callees that match no
    /// unknown call.
    pub stale: Vec<String>,
    /// The steps no effect is tied to: a crash or a lapse has no code.
    pub steps_without_effect: Vec<String>,
    /// The events of the map that no effect gives, with a map.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub events_without_effect: Option<Vec<String>>,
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
    let linked: HashMap<&str, &Link> = links.links.iter().map(|l| (l.effect.as_str(), l)).collect();
    let aside = links.outside.iter();
    let aside: HashMap<&str, &Aside> = aside
        .filter_map(|a| a.effect.as_deref().map(|e| (e, a)))
        .collect();
    let mut used_callees = BTreeSet::new();
    let mut effects = Vec::new();
    let mut no_effect = BTreeMap::new();
    let mut recursive = 0;
    for c in &inventory.calls {
        let kind = CATALOGUE.kind(c);
        let link = linked.get(c.id.as_str());
        let set_aside = aside.get(c.id.as_str());
        if c.form == Form::Recursion {
            recursive += 1;
        }
        // The person who decides may see more than the catalogue: a decision on a call
        // without an effect counts.
        if kind == NONE && link.is_none() && set_aside.is_none() {
            if c.form == Form::Call {
                *no_effect.entry(c.callee.clone()).or_insert(0) += 1;
            }
            continue;
        }
        let mut e = Effect {
            id: c.id.clone(),
            kind: kind.to_string(),
            callee: c.callee.clone(),
            source: c.source.clone(),
            line: c.line,
            end_line: c.end_line,
            quote: c.quote.clone(),
            in_loop: c.in_loop,
            unresolved: c.unresolved.clone(),
            state: State::Undecided,
            steps: Vec::new(),
            why: None,
            was: None,
            record: Vec::new(),
            citation: None,
            citation_detail: String::new(),
        };
        let quote = if let Some(l) = link {
            e.state = State::Linked;
            e.steps = l.steps.clone();
            Some(&l.quote)
        } else if let Some(a) = set_aside {
            e.state = State::Outside;
            e.why = Some(a.why.clone());
            a.quote.as_ref()
        } else {
            if kind == UNKNOWN {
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
            None
        };
        if let Some(q) = quote.filter(|q| **q != c.quote) {
            e.state = State::Changed;
            e.was = Some(q.clone());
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
    let decided = links.links.iter().map(|l| &l.effect);
    let decided = decided.chain(links.outside.iter().filter_map(|a| a.effect.as_ref()));
    stale.extend(decided.filter(|e| !ids.contains(e.as_str())).cloned());
    for (i, a) in links.outside.iter().enumerate() {
        if let Some(callee) = a.callee.as_ref().filter(|_| !used_callees.contains(&i)) {
            stale.push(format!("{callee} (matches no unknown call left to decide)"));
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
        to_decide: effects
            .iter()
            .filter(|e| e.state == State::Undecided)
            .map(|e| ToDecide {
                effect: e.id.clone(),
                quote: e.quote.clone(),
                steps: Vec::new(),
            })
            .collect(),
        stale,
        steps_without_effect,
        events_without_effect,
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

fn show(out: &mut String, e: &Effect) {
    let repeated = if e.in_loop { "  (in a loop)" } else { "" };
    let _ = writeln!(out, "  {:<15} {}{repeated}", e.kind, e.place());
    let _ = writeln!(out, "      {}", e.quote);
    let _ = writeln!(out, "      path: {}", e.id);
    if let Some(u) = &e.unresolved {
        let _ = writeln!(out, "      not resolved: {u}");
    }
    if let Some(was) = &e.was {
        let _ = writeln!(out, "      decided when it read: {was}");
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
        let of_state: Vec<&Effect> = r.effects.iter().filter(|e| e.state == state).collect();
        if !of_state.is_empty() {
            let _ = writeln!(out, "\n{title}");
            of_state.iter().for_each(|e| show(&mut out, e));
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
    list("STALE: decided, and no longer in the inventory", &r.stale);
    list("steps with no effect", &r.steps_without_effect);
    if let Some(events) = &r.events_without_effect {
        list(
            "events of the map that no effect gives: nowhere to record them",
            events,
        );
    }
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
