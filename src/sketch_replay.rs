//! Trace replay: does a sketch file explain what a program was observed to do?
//!
//! Three files: the sketch, a trace in the program's own words, and a map that says what
//! each step of the sketch looks like from outside (docs/trace-format.md). The replay keeps
//! every state of the model compatible with the events so far: closed under the steps the
//! map calls invisible, then moved by the steps that explain the next event. It ends when
//! the events are explained, or at the first event no compatible state explains.
//!
//! It walks concrete states (`Instance::successors`), never the representatives of the
//! symmetry reduction: `id-1` received and `id-2` saved must not read as the same.

use crate::predictions::{hex, sha256};
use crate::sketch_file::{CheckError, Design, Seen, Sketch, compile_seen};
use crate::sketch_interp::{RunConfig, Succ, instance};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;

/// What an accepted or a rejected trace says, printed with every report.
pub const SCOPE: &str = "A finite set of accepted traces does not prove that the model covers the program. A rejected trace refutes the sketch, this configuration and the map taken together, once the recording is known to be right: it does not say which one is wrong.";

/// An event as the program shows it: a name, and named values as text.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Event {
    pub event: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<String, String>,
}

impl std::fmt::Display for Event {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.event)?;
        for (k, v) in &self.values {
            write!(f, " {k}={v}")?;
        }
        Ok(())
    }
}

/// One execution. `gaps[i]` says why events may be missing just before event `i` (or after
/// the last one).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trace {
    pub name: String,
    pub events: Vec<Event>,
    pub gaps: Vec<Option<String>>,
}

impl Trace {
    pub fn new(name: &str, events: Vec<Event>) -> Trace {
        Trace {
            name: name.to_string(),
            gaps: vec![None; events.len() + 1],
            events,
        }
    }
}

/// A trace file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TraceFile {
    pub program: String,
    /// What the recording says of itself, repeated in the report.
    pub recorded: BTreeMap<String, String>,
    pub traces: Vec<Trace>,
    pub sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTraceFile {
    format: u32,
    program: String,
    #[serde(default)]
    recorded: BTreeMap<String, String>,
    traces: Vec<RawTrace>,
    #[serde(default, rename = "note")]
    _note: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTrace {
    name: String,
    events: Vec<RawEvent>,
    #[serde(default, rename = "note")]
    _note: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEvent {
    event: Option<String>,
    values: Option<BTreeMap<String, String>>,
    gap: Option<String>,
    #[serde(default, rename = "note")]
    _note: Value,
}

impl TraceFile {
    pub fn parse(json: &str) -> Result<TraceFile, String> {
        let raw: RawTraceFile = serde_json::from_str(json).map_err(|e| e.to_string())?;
        if raw.format != 1 {
            return Err(format!("format: {} is not 1", raw.format));
        }
        if raw.traces.is_empty() {
            return Err("traces: no trace to replay".into());
        }
        let mut names = HashSet::new();
        let mut traces = Vec::new();
        for (i, t) in raw.traces.into_iter().enumerate() {
            if !names.insert(t.name.clone()) {
                return Err(format!("traces[{i}].name: '{}' used twice", t.name));
            }
            let mut events = Vec::new();
            let mut gaps = vec![None];
            for (j, e) in t.events.into_iter().enumerate() {
                match (e.event, e.values, e.gap) {
                    (Some(event), values, None) => {
                        events.push(Event {
                            event,
                            values: values.unwrap_or_default(),
                        });
                        gaps.push(None);
                    }
                    (None, None, Some(why)) => gaps[events.len()] = Some(why),
                    _ => {
                        return Err(format!(
                            "traces[{i}].events[{j}]: expected an event with its values, or a gap"
                        ));
                    }
                }
            }
            traces.push(Trace {
                name: t.name,
                events,
                gaps,
            });
        }
        Ok(TraceFile {
            program: raw.program,
            recorded: raw.recorded,
            traces,
            sha256: hex(&sha256(json.as_bytes())),
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMap {
    format: u32,
    sketch: String,
    steps: Vec<RawStep>,
    #[serde(default)]
    invisible: Vec<String>,
    #[serde(default)]
    ends: Vec<String>,
    #[serde(default, rename = "note")]
    _note: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStep {
    step: String,
    event: String,
    #[serde(default)]
    values: BTreeMap<String, String>,
    #[serde(default, rename = "note")]
    _note: Value,
}

/// What a visible step looks like: the event, and the names of the values it gives, in the
/// order of `Succ::seen`.
#[derive(Clone, Debug)]
struct View {
    event: String,
    names: Vec<String>,
}

/// A sketch compiled with its map.
#[derive(Clone, Debug)]
pub struct Model {
    pub sketch: Sketch,
    views: HashMap<String, View>,
    ends: Vec<String>,
    pub sketch_sha256: String,
    pub map_sha256: String,
}

impl Model {
    /// The event a step gives; `None` for an invisible one.
    pub fn event_of(&self, step: &str) -> Option<&str> {
        self.views.get(step).map(|v| v.event.as_str())
    }
}

/// Compiles a sketch with its map. The errors of the map have a path that starts with
/// `map`.
pub fn model(sketch: &str, map: &str) -> Result<Model, Vec<CheckError>> {
    let error = |path: String, reason: String| CheckError { path, reason };
    let raw: RawMap =
        serde_json::from_str(map).map_err(|e| vec![error("map".into(), e.to_string())])?;
    if raw.format != 1 {
        let reason = format!("{} is not 1", raw.format);
        return Err(vec![error("map.format".into(), reason)]);
    }
    let seen: Vec<Seen> = raw
        .steps
        .iter()
        .enumerate()
        .map(|(i, s)| Seen {
            step: s.step.clone(),
            values: s
                .values
                .iter()
                .map(|(name, t)| (format!("map.steps[{i}].values.{name}"), t.clone()))
                .collect(),
        })
        .collect();
    let sk = compile_seen(sketch, &seen)?;
    let mut errs = Vec::new();
    if raw.sketch != sk.name() {
        errs.push(error(
            "map.sketch".into(),
            format!("a map for '{}', not for '{}'", raw.sketch, sk.name()),
        ));
    }
    // Every step is said to be visible or invisible, once: an invisible step makes the
    // model accept more, so leaving one out by mistake must not go unseen.
    let kinds: Vec<String> = sk.kinds().into_iter().map(|(k, _)| k).collect();
    let steps = raw.steps.iter().enumerate();
    let named = steps.map(|(i, s)| (format!("map.steps[{i}].step"), &s.step));
    let invisible = raw.invisible.iter().enumerate();
    let named = named.chain(invisible.map(|(i, k)| (format!("map.invisible[{i}]"), k)));
    let mut once = HashSet::new();
    for (path, key) in named {
        if !kinds.contains(key) {
            errs.push(error(path, format!("the sketch has no step '{key}'")));
        } else if !once.insert(key) {
            errs.push(error(path, format!("step '{key}' given twice")));
        }
    }
    for k in kinds.iter().filter(|k| !once.contains(k)) {
        errs.push(error(
            "map".into(),
            format!("step '{k}' is neither in steps nor in invisible"),
        ));
    }
    for (i, e) in raw.ends.iter().enumerate() {
        if !raw.steps.iter().any(|s| s.event == *e) {
            errs.push(error(
                format!("map.ends[{i}]"),
                format!("no step gives the event '{e}'"),
            ));
        }
    }
    if !errs.is_empty() {
        return Err(errs);
    }
    Ok(Model {
        sketch: sk,
        views: raw
            .steps
            .into_iter()
            .map(|s| {
                let names = s.values.into_keys().collect();
                let event = s.event;
                (s.step, View { event, names })
            })
            .collect(),
        ends: raw.ends,
        sketch_sha256: hex(&sha256(sketch.as_bytes())),
        map_sha256: hex(&sha256(map.as_bytes())),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Outcome {
    /// The model has a path that explains every event.
    Compatible,
    /// No path of the model explains the events up to `observed`.
    Incompatible,
    /// The budget ran out first, or the recording misses something the answer rests on.
    Inconclusive,
}

/// An event the model allows, and the steps that give it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Allowed {
    #[serde(flatten)]
    pub event: Event,
    pub steps: Vec<String>,
}

/// A step of the path that explains the events.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WitnessStep {
    /// The event it explains, from 1; `None` for a step nobody observed.
    pub event: Option<usize>,
    pub step: String,
    pub action: String,
    pub actor: String,
    pub state: String,
}

/// The replay of one trace.
#[derive(Clone, Debug, Serialize)]
pub struct Replay {
    pub trace: String,
    pub result: Outcome,
    /// The trace is compatible and its last event ends the program's work. A file that
    /// stops ends nothing: without such an event the trace is only a prefix.
    pub complete: bool,
    pub events: Vec<Event>,
    /// How many events the longest explained prefix has.
    pub explained: usize,
    /// The first event that is not explained, when the trace is incompatible.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed: Option<Event>,
    /// No step of the map gives an event of that name.
    pub unknown_event: bool,
    /// What the model allows after the explained prefix.
    pub expected: Vec<Allowed>,
    /// How many states are compatible with the explained prefix, and the first ones.
    pub compatible_states: usize,
    pub compatible: Vec<String>,
    /// The search stopped at the state budget: `expected` and `compatible` may lack some.
    pub budget_reached: bool,
    /// What the recording lacks and the answer rests on.
    pub missing: Vec<String>,
    /// Values recorded that the map compares with nothing.
    pub not_compared: Vec<String>,
    /// (position in the trace, state) pairs kept.
    pub states: usize,
    /// A path of the model that explains the prefix.
    pub witness: Vec<WitnessStep>,
}

/// A state kept at some position of the trace, and how it was first reached.
struct Node {
    state: Box<[u8]>,
    /// The state before, and the rank of the step among its successors.
    from: Option<(usize, usize)>,
    /// The event that step explains.
    event: Option<usize>,
}

/// The states kept, all positions together, within the budget.
struct Kept {
    nodes: Vec<Node>,
    budget: usize,
    full: bool,
}

impl Kept {
    /// Adds a state to a position, unless it is there already.
    fn add(&mut self, layer: &mut Layer, node: Node) {
        if self.full || layer.seen.contains(&node.state) {
            return;
        }
        if self.nodes.len() >= self.budget {
            self.full = true;
            return;
        }
        layer.seen.insert(node.state.clone());
        layer.nodes.push(self.nodes.len());
        self.nodes.push(node);
    }
}

/// The states compatible with the first events, for one position of the trace.
#[derive(Default)]
struct Layer {
    seen: HashSet<Box<[u8]>>,
    nodes: Vec<usize>,
}

impl View {
    /// The event a step gives.
    fn event(&self, x: &Succ) -> Event {
        Event {
            event: self.event.clone(),
            values: self.names.iter().cloned().zip(x.seen.clone()).collect(),
        }
    }

    /// Whether the step explains `seen`; the values it gives that `seen` lacks.
    fn explains(&self, x: &Succ, seen: &Event) -> Option<Vec<&str>> {
        if self.event != seen.event {
            return None;
        }
        let mut lacks = Vec::new();
        for (name, v) in self.names.iter().zip(&x.seen) {
            match seen.values.get(name) {
                Some(w) if w == v => {}
                Some(_) => return None,
                None => lacks.push(name.as_str()),
            }
        }
        Some(lacks)
    }
}

/// Replays one trace on a design and a configuration of the model.
pub fn replay(m: &Model, d: &Design, cfg: &RunConfig, t: &Trace) -> Result<Replay, String> {
    let inst = instance(&m.sketch, d, cfg);
    let n = t.events.len();
    let mut kept = Kept {
        nodes: Vec::new(),
        budget: cfg.max_states.max(1),
        full: false,
    };
    let mut layer = Layer::default();
    let first = Node {
        state: inst.concrete_initial()?,
        from: None,
        event: None,
    };
    kept.add(&mut layer, first);
    let mut lacks: BTreeSet<(usize, String)> = BTreeSet::new();
    let mut at = 0;
    let expected = loop {
        // The states after `at` events: `layer` grows with the invisible steps while it is
        // walked, and `next` takes the states one event further.
        let gap = at < n && t.gaps[at].is_some();
        let mut next = Layer::default();
        let mut allowed: BTreeMap<Event, BTreeSet<String>> = BTreeMap::new();
        let mut k = 0;
        while k < layer.nodes.len() && !kept.full {
            let from = layer.nodes[k];
            k += 1;
            let succs = inst.successors(&kept.nodes[from].state)?;
            for (rank, x) in succs.into_iter().enumerate() {
                let view = m.views.get(&x.key);
                if let Some(v) = view {
                    let steps = allowed.entry(v.event(&x)).or_default();
                    steps.insert(x.key.clone());
                    if let Some(names) = t.events.get(at).and_then(|e| v.explains(&x, e)) {
                        lacks.extend(names.iter().map(|name| (at, name.to_string())));
                        let node = Node {
                            state: x.next.clone(),
                            from: Some((from, rank)),
                            event: Some(at),
                        };
                        kept.add(&mut next, node);
                    }
                }
                // Where the recording has a gap, a visible step may have gone unrecorded.
                if view.is_none() || gap {
                    let node = Node {
                        state: x.next,
                        from: Some((from, rank)),
                        event: None,
                    };
                    kept.add(&mut layer, node);
                }
            }
        }
        if next.nodes.is_empty() {
            break allowed
                .into_iter()
                .map(|(event, steps)| Allowed {
                    event,
                    steps: steps.into_iter().collect(),
                })
                .collect();
        }
        at += 1;
        layer = next;
        // Out of budget with that event explained: the search stops, its path stands.
        if kept.full {
            break Vec::new();
        }
    };
    lacks.retain(|(i, _)| *i < at);

    let missing: Vec<String> = {
        let gaps = t.gaps.iter().enumerate().take(at + 1);
        let gaps = gaps.filter_map(|(i, g)| g.as_ref().map(|why| (i, why)));
        let mut all: Vec<(usize, String)> = gaps
            .map(|(i, why)| {
                let place = if i == n {
                    "after the last event".to_string()
                } else {
                    format!("before event {}", i + 1)
                };
                (i, format!("events may be missing {place}: {why}"))
            })
            .collect();
        all.extend(lacks.iter().map(|(i, name)| {
            let e = &t.events[*i].event;
            (*i, format!("event {} ({e}) has no value '{name}'", i + 1))
        }));
        all.sort();
        all.into_iter().map(|(_, text)| text).collect()
    };
    let result = match (at == n, kept.full) {
        (false, true) => Outcome::Inconclusive,
        (false, false) => Outcome::Incompatible,
        (true, _) if !missing.is_empty() => Outcome::Inconclusive,
        (true, _) => Outcome::Compatible,
    };
    let observed = (result == Outcome::Incompatible).then(|| t.events[at].clone());
    let mut not_compared = BTreeSet::new();
    for e in &t.events {
        let views: Vec<&View> = m.views.values().filter(|v| v.event == e.event).collect();
        for name in e.values.keys() {
            if !views.is_empty() && !views.iter().any(|v| v.names.contains(name)) {
                not_compared.insert(format!("{}.{name}", e.event));
            }
        }
    }
    let shown = layer.nodes.iter().take(SHOWN_STATES);
    let compatible: Result<BTreeSet<String>, String> = shown
        .map(|&k| inst.describe(&kept.nodes[k].state))
        .collect();
    Ok(Replay {
        trace: t.name.clone(),
        result,
        complete: result == Outcome::Compatible
            && t.events.last().is_some_and(|e| m.ends.contains(&e.event)),
        events: t.events.clone(),
        explained: at,
        unknown_event: observed
            .as_ref()
            .is_some_and(|e| !m.views.values().any(|v| v.event == e.event)),
        observed,
        expected,
        compatible_states: layer.nodes.len(),
        compatible: compatible?.into_iter().collect(),
        budget_reached: kept.full,
        missing,
        not_compared: not_compared.into_iter().collect(),
        states: kept.nodes.len(),
        witness: witness(&inst, &kept.nodes, layer.nodes[0])?,
    })
}

/// How many compatible states a report describes.
const SHOWN_STATES: usize = 20;

/// The path from the initial state to a state kept.
fn witness(
    inst: &crate::sketch_interp::Instance,
    nodes: &[Node],
    to: usize,
) -> Result<Vec<WitnessStep>, String> {
    let mut steps = Vec::new();
    let mut at = to;
    while let Some((from, rank)) = nodes[at].from {
        let x = inst
            .successors(&nodes[from].state)?
            .into_iter()
            .nth(rank)
            .ok_or("a step of the path has no successor")?;
        steps.push(WitnessStep {
            event: nodes[at].event.map(|i| i + 1),
            step: x.key,
            action: x.label,
            actor: x.actor,
            state: inst.describe(&nodes[at].state)?,
        });
        at = from;
    }
    steps.reverse();
    Ok(steps)
}

/// The replay of a trace file: what it ran with, and one result per trace.
#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub sketch: String,
    pub sketch_sha256: String,
    pub map_sha256: String,
    pub trace_sha256: String,
    pub program: String,
    pub recorded: BTreeMap<String, String>,
    pub design: String,
    pub params: BTreeMap<String, usize>,
    pub faults: Vec<String>,
    /// The optional actors present, by flag.
    pub flags: Vec<String>,
    /// True for assumed: the model then has fewer paths.
    pub hypotheses: BTreeMap<String, bool>,
    pub max_states: usize,
    /// Every event explained, up to an end.
    pub complete: usize,
    /// Every event explained, with no end observed.
    pub prefix: usize,
    pub incompatible: usize,
    pub inconclusive: usize,
    pub traces: Vec<Replay>,
    pub scope: &'static str,
}

/// Replays every trace of a file.
pub fn report(m: &Model, d: &Design, cfg: &RunConfig, f: &TraceFile) -> Result<Report, String> {
    let sk = &m.sketch;
    let mut traces = Vec::new();
    for t in &f.traces {
        traces.push(replay(m, d, cfg, t).map_err(|e| format!("{}: {e}", t.name))?);
    }
    let count = |keep: &dyn Fn(&Replay) -> bool| traces.iter().filter(|t| keep(t)).count();
    Ok(Report {
        sketch: sk.name().to_string(),
        sketch_sha256: m.sketch_sha256.clone(),
        map_sha256: m.map_sha256.clone(),
        trace_sha256: f.sha256.clone(),
        program: f.program.clone(),
        recorded: f.recorded.clone(),
        design: sk.code(d),
        params: sk
            .params()
            .iter()
            .zip(&cfg.params)
            .map(|(p, &v)| (p.name.clone(), v))
            .collect(),
        faults: cfg
            .faults
            .iter()
            .map(|&k| sk.faults()[k].to_string())
            .collect(),
        flags: cfg
            .actors
            .iter()
            .filter_map(|&k| sk.actors[k].flag.clone())
            .collect(),
        hypotheses: sk
            .hypotheses()
            .iter()
            .zip(&cfg.hypotheses)
            .map(|(k, &on)| (k.to_string(), on))
            .collect(),
        max_states: cfg.max_states,
        complete: count(&|t| t.complete),
        prefix: count(&|t| t.result == Outcome::Compatible && !t.complete),
        incompatible: count(&|t| t.result == Outcome::Incompatible),
        inconclusive: count(&|t| t.result == Outcome::Inconclusive),
        traces,
        scope: SCOPE,
    })
}

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

fn expected(out: &mut String, title: &str, t: &Replay) {
    let may_lack = if t.budget_reached {
        " (the budget ran out: others may exist)"
    } else {
        ""
    };
    if t.expected.is_empty() {
        let none = if t.budget_reached {
            "not computed, the budget ran out"
        } else {
            "nothing, the model gives no further event"
        };
        let _ = writeln!(out, "  {title}: {none}");
        return;
    }
    let _ = writeln!(out, "  {title}{may_lack}:");
    for a in &t.expected {
        let _ = writeln!(out, "       {}  ({})", a.event, a.steps.join(", "));
    }
}

/// How many events and states the text shows around a difference.
const SHOWN: usize = 8;

/// The replay of a trace as text.
pub fn render_replay(t: &Replay) -> String {
    let n = t.events.len();
    let events = plural(n, "event");
    let mut out = String::new();
    let _ = match t.result {
        Outcome::Compatible if t.complete => {
            writeln!(out, "{}: COMPATIBLE, complete ({events})", t.trace)
        }
        Outcome::Compatible => writeln!(
            out,
            "{}: COMPATIBLE, prefix only ({events}, no end observed)",
            t.trace
        ),
        Outcome::Incompatible => writeln!(
            out,
            "{}: INCOMPATIBLE at event {} of {n}",
            t.trace,
            t.explained + 1
        ),
        Outcome::Inconclusive if t.explained < n => writeln!(
            out,
            "{}: INCONCLUSIVE, the budget of {} ran out after event {} of {n}",
            t.trace,
            plural(t.states, "state"),
            t.explained
        ),
        Outcome::Inconclusive => writeln!(
            out,
            "{}: INCONCLUSIVE, the {events} can be explained, but the answer rests on what the recording lacks",
            t.trace
        ),
    };
    for text in &t.missing {
        let _ = writeln!(out, "  missing: {text}");
    }
    if !t.not_compared.is_empty() {
        let names = t.not_compared.join(", ");
        let _ = writeln!(out, "  recorded but not compared by the map: {names}");
    }
    if t.result == Outcome::Compatible {
        if !t.complete {
            expected(&mut out, "the model allows next", t);
        }
        return out;
    }
    if t.explained == n {
        return out;
    }
    let _ = writeln!(out, "  explained:");
    if t.explained == 0 {
        let _ = writeln!(out, "       nothing: the first event is not explained");
    }
    let skip = t.explained.saturating_sub(SHOWN);
    if skip > 0 {
        let _ = writeln!(out, "       ... {} before", plural(skip, "event"));
    }
    for (i, e) in t.events.iter().enumerate().take(t.explained).skip(skip) {
        let _ = writeln!(out, "    {:>2} {e}", i + 1);
    }
    let _ = writeln!(
        out,
        "  just before ({}{}):",
        if t.budget_reached { "at least " } else { "" },
        plural(t.compatible_states, "compatible state")
    );
    for s in t.compatible.iter().take(SHOWN) {
        let _ = writeln!(out, "       {s}");
    }
    if t.compatible_states > t.compatible.len().min(SHOWN) {
        let _ = writeln!(out, "       ...");
    }
    if let Some(e) = &t.observed {
        expected(&mut out, "expected", t);
        let _ = writeln!(out, "  observed:\n    {:>2} {e}", t.explained + 1);
        if t.unknown_event {
            let _ = writeln!(
                out,
                "       no step of the map gives the event '{}'",
                e.event
            );
        }
    }
    out
}

/// A report as text: what ran, each trace, the counts and the scope.
pub fn render(r: &Report) -> String {
    let or_none = |v: &[String]| {
        if v.is_empty() {
            "none".to_string()
        } else {
            v.join(", ")
        }
    };
    let params: Vec<String> = r.params.iter().map(|(k, v)| format!("{k} {v}")).collect();
    let hyps: Vec<String> = r
        .hypotheses
        .iter()
        .map(|(k, on)| format!("{k} {}", if *on { "assumed" } else { "withdrawn" }))
        .collect();
    let design = if r.design.is_empty() {
        "(as built)"
    } else {
        &r.design
    };
    let mut out = format!("Program: {}\n", r.program);
    for (k, v) in &r.recorded {
        let _ = writeln!(out, "  {k}: {v}");
    }
    let _ = writeln!(
        out,
        "Model: {}, design {design}, sizes: {}, faults: {}, optional actors: {}, hypotheses: {}\n",
        r.sketch,
        or_none(&params),
        or_none(&r.faults),
        or_none(&r.flags),
        or_none(&hyps)
    );
    for t in &r.traces {
        out.push_str(&render_replay(t));
    }
    let _ = writeln!(
        out,
        "\n{}: {} compatible ({} complete, {} prefix only), {} incompatible, {} inconclusive.",
        plural(r.traces.len(), "trace"),
        r.complete + r.prefix,
        r.complete,
        r.prefix,
        r.incompatible,
        r.inconclusive
    );
    let _ = writeln!(out, "Scope: {}", r.scope);
    out
}
