//! A library of primitives, workers and consumers, and the engine that runs a design made
//! of them (docs/superpowers/specs/2026-12-23-declarative-primitives-design.md).
//!
//! The library says what each step does, operation by operation, on which store. Linking a
//! design to it deduces what can fail, by five rules that name no primitive:
//!
//! - F1, refusal: the first operation, or the store a step asks, refuses. Nothing is done.
//! - F2, cut: a step stops between two operations.
//! - F3, unknown outcome: the last operation is done, and the program sees an error.
//! - F4, crash: a process loses its memory.
//! - F5, crash inside a step: F2 and F4 together.
//!
//! What a program does with an error is `on_error`. Linking also replaces the parameters,
//! the settings, the hypotheses, the constants and the indices by their values, so that
//! exploring reads only the state.

mod applies;

use crate::explore::{Step, System};
use crate::sketch_file::ir::*;
use crate::sketch_file::library::{
    self as file, AUTHORITY, CRASHED, Compiled, FAILED, POSITION, REQUEST, RUNNING, Reaction, Then,
};
use crate::sketch_file::{CheckError, MAX_INDEX, Ty};
use crate::sketch_interp::{Cx, Ev, renumber};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

type R<T> = Result<T, String>;

/// A library that was read and checked. It is compiled once per number of operations, the
/// first time a design needs it.
pub struct Library {
    json: Value,
    sizes: [OnceLock<Compiled>; MAX_INDEX],
}

/// Reads and checks a library.
pub fn read(json: &str) -> Result<Library, Vec<CheckError>> {
    let json: Value = serde_json::from_str(json).map_err(|e| {
        vec![CheckError {
            path: String::new(),
            reason: format!("not JSON: {e}"),
        }]
    })?;
    let first = file::compile(&json, 1)?;
    let lib = Library {
        json,
        sizes: [const { OnceLock::new() }; MAX_INDEX],
    };
    let _ = lib.sizes[0].set(first);
    Ok(lib)
}

/// An element of a design: its name in the library, and its parameters. One that is not
/// given is false.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Element {
    pub name: String,
    pub params: BTreeMap<String, bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Design {
    pub steps: Vec<Element>,
    pub workers: Vec<Element>,
    pub consumer: Element,
}

/// The problem a design runs on. Every constant, setting and hypothesis of the library has
/// a value here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setup {
    pub ops: usize,
    pub constants: BTreeMap<String, Vec<i32>>,
    pub settings: BTreeMap<String, bool>,
    pub hypotheses: BTreeMap<String, bool>,
    /// The documented losses the run leaves out.
    pub left_out: BTreeSet<String>,
    pub lost_acks: bool,
    pub max_crashes: u8,
    /// The operations that take steps: all of them when absent.
    pub active: Option<Vec<bool>>,
    /// The store of the design's authority, which a step reads or writes as `authority`. A
    /// design none of whose steps does needs none.
    pub authority: Option<String>,
}

/// What the engine says when a process crashes.
const CRASH: &str = "CRASH: application process (volatile state lost)";

// ---------------------------------------------------------------- the linked form

enum Label {
    Text(String),
    Read(CTemplate),
}

/// What happens to the request after a step.
#[derive(Clone, Copy, PartialEq, Eq)]
enum After {
    /// The element is not a step of the request's program.
    Nothing,
    /// The next step, unless the step set the request itself.
    Advance,
    Fail,
    /// The process crashes there, with every request in progress (F5).
    Crash,
}

/// One step an element can take: an outcome, or a failure deduced from it.
struct Variant {
    when: Option<CExpr>,
    label: Label,
    fair: bool,
    act: Vec<CStmt>,
    after: After,
    /// It costs one of the crashes of the run.
    crash: bool,
    /// It moves an ordinal.
    ranks: bool,
    /// An earlier variant may read the same: then they are one step.
    twin: bool,
}

/// An element linked for one operation.
struct Linked1 {
    /// For an error: the element, and its operation.
    who: String,
    slots: usize,
    lets: Vec<(usize, CExpr)>,
    guard: Option<CExpr>,
    cases: Vec<(Option<CExpr>, Vec<Variant>)>,
}

/// A design linked to a library, for one problem.
pub struct Linked<'a> {
    c: &'a Compiled,
    ev: Ev<'a>,
    /// Per operation: the steps of its request.
    program: Vec<Vec<Linked1>>,
    client: Vec<Vec<Linked1>>,
    /// In the order they are tried: each worker for each operation, then per operation the
    /// consumer and the environment.
    others: Vec<Linked1>,
    active: Vec<bool>,
    /// The ordinals, by the group they are numbered in.
    ranks: Vec<Vec<OrdSlot>>,
    max_crashes: u8,
    applies: BTreeSet<String>,
    error: RefCell<Option<String>>,
}

impl Library {
    /// The library compiled for `ops` operations.
    fn sized(&self, ops: usize) -> R<&Compiled> {
        if !(1..=MAX_INDEX).contains(&ops) {
            return Err(format!("{ops} operations: 1 to {MAX_INDEX}"));
        }
        if self.sizes[ops - 1].get().is_none() {
            let c = file::compile(&self.json, ops).map_err(|e| format!("{e:?}"))?;
            let _ = self.sizes[ops - 1].set(c);
        }
        self.sizes[ops - 1].get().ok_or("not compiled".into())
    }

    pub fn link(&self, d: &Design, setup: &Setup) -> R<Linked<'_>> {
        let c = self.sized(setup.ops)?;
        Linker::new(c, setup)?.link(d)
    }
}

// ---------------------------------------------------------------- linking

/// The elements of one kind, for a design's names.
fn find<'e>(kind: &str, all: &'e [file::Element], e: &Element) -> R<&'e file::Element> {
    let Some(found) = all.iter().find(|x| x.name == e.name) else {
        let names: Vec<&str> = all.iter().map(|x| x.name.as_str()).collect();
        return Err(format!(
            "unknown {kind} '{}': the library has {}",
            e.name,
            names.join(", ")
        ));
    };
    for p in e.params.keys() {
        if !found.params.iter().any(|(n, _)| n == p) {
            let names: Vec<&str> = found.params.iter().map(|(n, _)| n.as_str()).collect();
            return Err(format!(
                "{} has no parameter '{p}': it has {}",
                e.name,
                if names.is_empty() {
                    "none".to_string()
                } else {
                    names.join(", ")
                }
            ));
        }
    }
    Ok(found)
}

/// Each name of the library has a value, and each value a name.
fn all_given<'v, V>(what: &str, names: &[&str], given: &'v BTreeMap<String, V>) -> R<Vec<&'v V>> {
    if let Some(n) = given.keys().find(|n| !names.contains(&n.as_str())) {
        return Err(format!("unknown {what} '{n}'"));
    }
    names
        .iter()
        .map(|n| {
            given
                .get(*n)
                .ok_or_else(|| format!("the {what} '{n}' has no value"))
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    /// A step of the request's program: it keeps a position, and sees the errors.
    Program,
    /// Anything else: it keeps nothing from one step to the next.
    Other,
}

/// What the text of a deduced step can name.
#[derive(Default)]
struct Words {
    label: CTemplate,
    done: Vec<String>,
    lost: Vec<String>,
}

struct Linker<'a, 's> {
    c: &'a Compiled,
    setup: &'s Setup,
    ev: Ev<'a>,
    /// The value of each parameter, setting and hypothesis.
    holes: Vec<u8>,
    /// Per constant: its values, a key as the rank of its value.
    constants: Vec<Vec<i64>>,
    ranks: Vec<Vec<OrdSlot>>,
    /// Per slot: its group in `ranks`.
    group: Vec<Option<usize>>,
    // The scope of what is being linked.
    op: Option<usize>,
    env: Vec<u8>,
    lets: Vec<Option<u8>>,
    words: Words,
    /// The store of the authority, when the design gives one.
    authority: Option<usize>,
}

/// The store of the authority that `setup` names, if any.
fn authority_of(c: &Compiled, setup: &Setup) -> R<Option<usize>> {
    let Some(name) = &setup.authority else {
        return Ok(None);
    };
    match c.stores.iter().position(|s| s.name == *name) {
        Some(k) => Ok(Some(k)),
        None => {
            let names: Vec<&str> = c.stores.iter().map(|s| s.name.as_str()).collect();
            Err(format!(
                "the authority '{name}' is not a store of the library: it has {}",
                names.join(", ")
            ))
        }
    }
}

impl<'a, 's> Linker<'a, 's> {
    fn new(c: &'a Compiled, setup: &'s Setup) -> R<Linker<'a, 's>> {
        let names: Vec<&str> = c.constants.iter().map(|x| x.name.as_str()).collect();
        let given = all_given("constant", &names, &setup.constants)?;
        let mut constants: Vec<Vec<i64>> = Vec::new();
        for (k, v) in c.constants.iter().zip(given) {
            let n = if k.per_op { setup.ops } else { 1 };
            if v.len() != n {
                return Err(format!(
                    "the constant '{}' needs {n} value{}, {} given",
                    k.name,
                    if n == 1 { "" } else { "s" },
                    v.len()
                ));
            }
            let mut v: Vec<i64> = v.iter().map(|&x| i64::from(x)).collect();
            if k.key {
                let all: BTreeSet<i64> = v.iter().copied().collect();
                for x in &mut v {
                    *x = all.range(..*x).count() as i64;
                }
            }
            constants.push(v);
        }
        let mut holes = vec![0; c.sk.holes.len()];
        for (what, names, given) in [
            ("setting", &c.settings, &setup.settings),
            ("hypothesis", &c.hypotheses, &setup.hypotheses),
        ] {
            let list: Vec<&str> = names.iter().map(|(n, _)| n.as_str()).collect();
            for ((_, h), v) in names.iter().zip(all_given(what, &list, given)?) {
                holes[*h] = u8::from(*v);
            }
        }
        if let Some(l) = setup.left_out.iter().find(|l| !c.losses.contains(l)) {
            return Err(format!("no step of the library loses '{l}'"));
        }
        if let Some(a) = &setup.active
            && a.len() != setup.ops
        {
            return Err(format!("{} operations, {} in active", setup.ops, a.len()));
        }

        // The groups in which the ordinals are numbered.
        type Key = Option<(usize, i64)>;
        let mut groups: Vec<(Key, Vec<OrdSlot>)> = Vec::new();
        let mut group = vec![None; c.sk.program.slots];
        for (v, &base) in c.slots.iter().enumerate() {
            let keys = c.within[v].map(|k| (k, &constants[k]));
            for e in 0..setup.ops {
                let ord = c.sk.program.ords.iter().find(|o| o.slot == base + e);
                let Some(&ord) = ord else { continue };
                let key = keys.map(|(k, all)| (k, all[e]));
                let g = match groups.iter().position(|(k, _)| *k == key) {
                    Some(g) => g,
                    None => {
                        groups.push((key, Vec::new()));
                        groups.len() - 1
                    }
                };
                groups[g].1.push(ord);
                group[ord.slot] = Some(g);
            }
        }
        let authority = authority_of(c, setup)?;
        Ok(Linker {
            c,
            setup,
            authority,
            ev: Ev::linked(&c.sk),
            holes,
            constants,
            ranks: groups.into_iter().map(|(_, v)| v).collect(),
            group,
            op: None,
            env: Vec::new(),
            lets: Vec::new(),
            words: Words::default(),
        })
    }

    fn link(mut self, d: &Design) -> R<Linked<'a>> {
        let c = self.c;
        let ops = self.setup.ops;
        if d.steps.is_empty() {
            return Err("a design needs at least one step".into());
        }
        let list = |kind: &str, all: &'a [file::Element], used: &[Element]| -> R<Vec<_>> {
            used.iter()
                .map(|e| Ok((find(kind, all, e)?, e.params.clone())))
                .collect()
        };
        let steps = list("primitive", &c.primitives, &d.steps)?;
        let workers = list("worker", &c.workers, &d.workers)?;
        let consumer = list("consumer", &c.consumer, std::slice::from_ref(&d.consumer))?;
        let (applies, acts) =
            applies::hypotheses(c, self.setup, self.authority, &steps, &workers, &consumer);
        let active = self.setup.active.clone().unwrap_or(vec![true; ops]);
        let none = BTreeMap::new();
        let mut program = Vec::new();
        let mut client = Vec::new();
        for (e, &on) in active.iter().enumerate() {
            let (mut mine, mut its_client) = (Vec::new(), Vec::new());
            if on {
                for (x, params) in &steps {
                    mine.push(self.element(x, params, e, Role::Program)?);
                }
                for x in &c.client {
                    its_client.push(self.element(x, &none, e, Role::Other)?);
                }
            }
            program.push(mine);
            client.push(its_client);
        }
        let mut others = Vec::new();
        for (x, params) in &workers {
            for e in (0..ops).filter(|&e| active[e]) {
                others.push(self.element(x, params, e, Role::Other)?);
            }
        }
        for e in (0..ops).filter(|&e| active[e]) {
            for (x, params) in &consumer {
                others.push(self.element(x, params, e, Role::Other)?);
            }
            // An element of the environment that can never act is left out: it might ask
            // the store of an authority the design does not give.
            for (x, _) in c.environment.iter().zip(&acts).filter(|(_, a)| **a) {
                others.push(self.element(x, &none, e, Role::Other)?);
            }
        }
        let never = |x: &Linked1| x.guard == Some(CExpr::Const(0));
        others.retain(|x| !never(x));
        Ok(Linked {
            c,
            ev: self.ev,
            program,
            client,
            others,
            active,
            ranks: self.ranks,
            max_crashes: self.setup.max_crashes,
            applies,
            error: RefCell::new(None),
        })
    }

    fn element(
        &mut self,
        e: &file::Element,
        params: &BTreeMap<String, bool>,
        op: usize,
        role: Role,
    ) -> R<Linked1> {
        for (n, h) in &e.params {
            self.holes[*h] = u8::from(params.get(n).copied().unwrap_or(false));
        }
        self.op = Some(op);
        self.env.clear();
        self.lets = vec![None; e.slots];
        let index = self.ev.show_index(0, op, &[])?;
        let mut lets = Vec::new();
        for (k, x) in &e.lets {
            match self.expr(x)? {
                CExpr::Const(v) => self.lets[*k] = Some(v),
                x => lets.push((*k, x)),
            }
        }
        let mut out = Linked1 {
            who: format!("{}, {index}", e.name),
            slots: e.slots,
            lets,
            guard: self.condition(&e.guard)?,
            cases: Vec::new(),
        };
        if out.guard == Some(CExpr::Const(0)) {
            return Ok(out);
        }
        for case in &e.cases {
            let when = self.condition(&case.when)?;
            if when == Some(CExpr::Const(0)) {
                continue;
            }
            let mut variants = Vec::new();
            for o in &case.outcomes {
                let each: Vec<Option<u8>> = if o.each {
                    (0..self.setup.ops).map(|f| Some(f as u8)).collect()
                } else {
                    vec![None]
                };
                for f in each {
                    self.env = f.into_iter().collect();
                    self.outcome(e, o, role, &format!("{index}: "), &mut variants)?;
                }
                self.env.clear();
            }
            let last = when.is_none();
            out.cases.push((when, variants));
            if last {
                break;
            }
        }
        Ok(out)
    }

    /// An outcome, then what can fail in it, in the order the design document gives.
    fn outcome(
        &mut self,
        e: &file::Element,
        o: &file::Outcome,
        role: Role,
        prefix: &str,
        out: &mut Vec<Variant>,
    ) -> R<()> {
        let when = self.condition(&o.when)?;
        let left_out = |l: &Option<String>| {
            l.as_ref()
                .is_some_and(|l| self.setup.left_out.contains(l.as_str()))
        };
        if when == Some(CExpr::Const(0)) || left_out(&o.loses) {
            return Ok(());
        }
        let program = role == Role::Program;
        let next = if program {
            After::Advance
        } else {
            After::Nothing
        };
        let act = self.stmts(&o.act)?;
        let request = self.slot(REQUEST);
        let ends_failed = act.iter().any(
            |s| matches!(s, CStmt::Set(Target::Slot(k), CExpr::Const(FAILED)) if *k == request),
        );

        // The operations: what each does, and its writes that are made.
        let mut ops: Vec<(Vec<CStmt>, Vec<Made>)> = Vec::new();
        for x in &o.operations {
            let mut writes = Vec::new();
            for w in &x.writes {
                if self.condition(&w.cond)? == Some(CExpr::Const(0)) {
                    continue;
                }
                writes.push(Made {
                    name: w.name.clone(),
                    always: w.always,
                    act: self.stmts(&w.act)?,
                });
            }
            ops.push((self.stmts(&x.act)?, writes));
        }
        // Every operation, but the writes of `op` that are not in `kept`.
        let made = |from: usize, lost: Option<(usize, usize)>| -> Vec<CStmt> {
            let mut v = Vec::new();
            for (k, (act, writes)) in ops.iter().enumerate().skip(from) {
                v.extend(act.iter().cloned());
                for (_, w) in kept(writes, lost.filter(|l| l.0 == k).map(|l| l.1)).0 {
                    v.extend(w.act.iter().cloned());
                }
            }
            v.extend(act.iter().cloned());
            v
        };

        // F3: the last operation is done, and the program sees an error. A program that
        // goes on after an error is where the outcome puts it: no other step.
        let store = |k: usize| -> R<usize> {
            match (k, self.authority) {
                (AUTHORITY, Some(a)) => Ok(a),
                (AUTHORITY, None) => Err(format!(
                    "{} uses the store of the authority, and the design gives no authority",
                    e.name
                )),
                (k, _) => Ok(k),
            }
        };
        let stores: Vec<usize> = o
            .operations
            .iter()
            .map(|x| store(x.store))
            .collect::<R<_>>()?;
        let asks = o.asks.map(store).transpose()?;
        let reactions = match o.operations.first() {
            Some(x) => self.reactions(&x.on_error)?,
            None => vec![Held::stop()],
        };
        let mut unknown: Vec<Option<CExpr>> = Vec::new();
        if let (true, false, Some(last)) = (program, ends_failed, o.operations.last())
            && ops
                .last()
                .is_some_and(|(act, w)| !act.is_empty() || w.iter().any(|w| !w.act.is_empty()))
        {
            let store = &self.c.stores[stores[stores.len() - 1]];
            let known = last.outcome_known.as_ref().or(store.outcome_known.as_ref());
            let lost = match known {
                Some(k) => not(self.expr(k)?),
                None => CExpr::Const(1),
            };
            for r in reactions.iter().filter(|r| r.then == Then::Stop) {
                unknown.push(both(both(when.clone(), Some(lost.clone())), r.when.clone()));
            }
            unknown.retain(|w| *w != Some(CExpr::Const(0)));
        }

        let text = |pick: fn(&file::Texts) -> &Option<CTemplate>, plain: &str| -> CTemplate {
            pick(&o.text)
                .as_ref()
                .or(pick(&e.text).as_ref())
                .cloned()
                .unwrap_or_else(|| after_label(plain))
        };
        let text_unknown = text(|t| &t.unknown, ": done, but the program sees an error");

        let from = out.len();
        // The outcome.
        self.words = Words {
            done: ops
                .iter()
                .flat_map(|(_, w)| w.iter().map(|w| w.name.clone()))
                .collect(),
            ..Words::default()
        };
        let label = self.template(&o.label)?;
        let whole = made(0, None);
        out.push(self.variant(when.clone(), &label, o.fair, whole.clone(), next));
        self.words.label = label.clone();
        let l = self.template(&text_unknown)?;
        for w in &unknown {
            out.push(self.variant(w.clone(), &l, false, whole.clone(), After::Fail));
        }

        // The writes that fail alone, when the program ignores it.
        for (k, x) in o.operations.iter().enumerate() {
            let Some(refuses) = self.refuses(stores[k], x.refuses.as_ref())? else {
                continue;
            };
            let all = 1usize << ops[k].1.iter().filter(|w| !w.always).count();
            for r in self.reactions(&x.on_write_error)? {
                if r.then != Then::Ignore {
                    continue;
                }
                let w = both(both(when.clone(), refuses.clone()), r.when.clone());
                for bits in 0..all - 1 {
                    let (done, lost) = kept(&ops[k].1, Some(bits));
                    self.words = Words {
                        label: label.clone(),
                        done: done.iter().map(|(_, w)| w.name.clone()).collect(),
                        lost: lost.iter().map(|w| w.name.clone()).collect(),
                    };
                    let plain = after_label(": a write fails and the error is ignored");
                    let l =
                        self.template(r.from.and_then(|r| r.text.as_ref()).unwrap_or(&plain))?;
                    let act = [r.act.clone(), made(0, Some((k, bits)))].concat();
                    out.push(self.variant(w.clone(), &l, false, act.clone(), next));
                    self.words.label = l;
                    let t = r.from.and_then(|r| r.unknown.as_ref());
                    let l = self.template(t.unwrap_or(&text_unknown))?;
                    for u in &unknown {
                        let u = both(w.clone(), u.clone());
                        out.push(self.variant(u, &l, false, act.clone(), After::Fail));
                    }
                }
            }
        }

        // F1: the first operation, or the store the step asks, refuses.
        let store = stores.first().copied().or(asks);
        let own = o.operations.first().and_then(|x| x.refuses.as_ref());
        if let Some(store) = store
            && let Some(refuses) = self.refuses(store, own)?
        {
            self.words = Words {
                label: label.clone(),
                ..Words::default()
            };
            for r in &reactions {
                let (plain, after, act) = match r.then {
                    Then::Stop if program => {
                        if ends_failed && r.act.is_empty() {
                            continue;
                        }
                        (": refused, nothing done", After::Fail, r.act.clone())
                    }
                    Then::Leave if program => (
                        ": refused, the program goes on with its next step",
                        After::Advance,
                        r.act.clone(),
                    ),
                    Then::Stop | Then::Leave => {
                        if r.act.is_empty() {
                            continue;
                        }
                        (": refused, nothing done", After::Nothing, r.act.clone())
                    }
                    Then::Ignore => (
                        ": refused, and the step goes on",
                        next,
                        [r.act.clone(), made(1, None)].concat(),
                    ),
                };
                let w = both(both(when.clone(), refuses.clone()), r.when.clone());
                self.words.label = label.clone();
                let t = match r.from.and_then(|r| r.text.clone()) {
                    Some(t) => t,
                    None => text(|t| &t.refused, plain),
                };
                let l = self.template(&t)?;
                out.push(self.variant(w.clone(), &l, false, act.clone(), after));
                if r.then == Then::Ignore && ops.len() > 1 {
                    self.words.label = l;
                    let t = r.from.and_then(|r| r.unknown.as_ref());
                    let l = self.template(t.unwrap_or(&text_unknown))?;
                    for u in &unknown {
                        let u = both(w.clone(), u.clone());
                        out.push(self.variant(u, &l, false, act.clone(), After::Fail));
                    }
                }
            }
        }

        // F2: the step stops between two operations. With lost acknowledgements this is
        // free; otherwise the process crashes there.
        self.words = Words {
            label,
            ..Words::default()
        };
        for k in 1..ops.len() {
            let act: Vec<CStmt> = ops[..k]
                .iter()
                .flat_map(|(act, w)| act.iter().chain(w.iter().flat_map(|w| &w.act)))
                .cloned()
                .collect();
            let plain = if k == 1 {
                ": stops after its first operation".to_string()
            } else {
                format!(": stops after its operation {k}")
            };
            if self.setup.lost_acks {
                let t = text(|t| &t.lost_ack, &plain);
                let l = self.template(&t)?;
                for r in &reactions {
                    let after = match r.then {
                        _ if !program => After::Nothing,
                        Then::Stop => After::Fail,
                        Then::Leave => After::Advance,
                        // It goes on with the next operation: the outcome.
                        Then::Ignore => continue,
                    };
                    let w = both(when.clone(), r.when.clone());
                    let w = if program { w } else { when.clone() };
                    out.push(self.variant(w, &l, false, act.clone(), after));
                    if !program {
                        break;
                    }
                }
            }
            // F5: a process that has memory loses it too, and every request with it.
            if program {
                let l = match o.text.crash.as_ref().or(e.text.crash.as_ref()) {
                    Some(t) => self.template(t)?,
                    None => self.template(&CTemplate(vec![
                        CPiece::Text(format!("CRASH inside {prefix}")),
                        CPiece::Given(Given::Label),
                        CPiece::Text(plain),
                    ]))?,
                };
                let mut v = self.variant(when.clone(), &l, false, act, After::Crash);
                v.crash = true;
                out.push(v);
            } else if !self.setup.lost_acks {
                let t = text(|t| &t.crash, &plain);
                let l = self.template(&t)?;
                let mut v = self.variant(when.clone(), &l, false, act, After::Nothing);
                v.crash = true;
                out.push(v);
            }
        }

        out.retain(|v| v.when != Some(CExpr::Const(0)));
        for k in from.min(out.len())..out.len() {
            let (before, v) = out.split_at_mut(k);
            let v = &mut v[0];
            v.twin = before.iter().any(|x| match (&x.label, &v.label) {
                (Label::Text(a), Label::Text(b)) => {
                    a.strip_prefix(prefix).unwrap_or(a) == b.as_str()
                }
                _ => true,
            });
            if v.after == After::Crash {
                // It is the crash of the process: its text says where.
            } else if let Label::Text(l) = &mut v.label {
                l.insert_str(0, prefix);
            } else if let Label::Read(t) = &mut v.label {
                t.0.insert(0, CPiece::Text(prefix.to_string()));
            }
        }
        Ok(())
    }

    fn variant(
        &self,
        when: Option<CExpr>,
        label: &CTemplate,
        fair: bool,
        act: Vec<CStmt>,
        after: After,
    ) -> Variant {
        let label = match label.0.as_slice() {
            [] => Label::Text(String::new()),
            [CPiece::Text(t)] => Label::Text(t.clone()),
            _ => Label::Read(label.clone()),
        };
        Variant {
            when: when.filter(|w| *w != CExpr::Const(1)),
            label,
            fair,
            ranks: act.iter().any(|s| self.moves_a_rank(s)),
            act,
            after,
            crash: false,
            twin: false,
        }
    }

    fn moves_a_rank(&self, s: &CStmt) -> bool {
        match s {
            CStmt::If(_, s) => self.moves_a_rank(s),
            CStmt::Block(v) => v.iter().any(|s| self.moves_a_rank(s)),
            CStmt::Set(Target::Slot(k), _) => self.group[*k].is_some(),
            CStmt::Set(Target::Arr { base, .. }, _) => self.group[*base].is_some(),
            _ => false,
        }
    }

    /// When a store refuses a call: `None` when it never does.
    fn refuses(&mut self, store: usize, own: Option<&CExpr>) -> R<Option<Option<CExpr>>> {
        let c = self.c;
        let Some(r) = own.or(c.stores[store].refuses.as_ref()) else {
            return Ok(None);
        };
        Ok(match self.expr(r)? {
            CExpr::Const(0) => None,
            CExpr::Const(_) => Some(None),
            r => Some(Some(r)),
        })
    }

    /// The reactions that can hold, and `stop` for when none does.
    fn reactions<'r>(&mut self, all: &'r [Reaction]) -> R<Vec<Held<'r>>> {
        let mut out = Vec::new();
        let mut none = CExpr::Const(1);
        for r in all {
            let when = self.condition(&r.when)?;
            let left_out = r
                .loses
                .as_ref()
                .is_some_and(|l| self.setup.left_out.contains(l));
            if when == Some(CExpr::Const(0)) || left_out {
                continue;
            }
            let holds = when.clone().unwrap_or(CExpr::Const(1));
            none = and(none, not(holds));
            out.push(Held {
                when,
                then: r.then,
                act: self.stmts(&r.act)?,
                from: Some(r),
            });
        }
        if none != CExpr::Const(0) {
            out.push(Held {
                when: Some(none).filter(|n| *n != CExpr::Const(1)),
                ..Held::stop()
            });
        }
        Ok(out)
    }

    fn slot(&self, var: usize) -> usize {
        self.c.slots[var] + self.op.unwrap_or(0)
    }

    // ------------------------------------------------------------ specialising

    /// A condition: `None` when it always holds.
    fn condition(&mut self, e: &Option<CExpr>) -> R<Option<CExpr>> {
        let Some(e) = e else { return Ok(None) };
        Ok(Some(self.expr(e)?).filter(|e| *e != CExpr::Const(1)))
    }

    fn expr(&mut self, e: &CExpr) -> R<CExpr> {
        use CExpr::*;
        Ok(match e {
            Const(_) | Slot(_) => e.clone(),
            Hole(h) => Const(self.holes[*h]),
            Arr(base, i) => match self.expr(i)? {
                Const(x) => Slot(base + usize::from(x)),
                i => Arr(*base, Box::new(i)),
            },
            Let(k) => self.lets[*k].map_or(Let(*k), Const),
            Bound(k) => Const(self.env[*k]),
            SelfIdx => Const(self.op.ok_or("self outside an element")? as u8),
            Derived(k) => self.derived(*k, None)?,
            DerivedAt(k, i) => self.by_index(i, |l, x| l.derived(*k, Some(x)))?,
            Not(a) => not(self.expr(a)?),
            And(a, b) => match self.expr(a)? {
                Const(0) => Const(0),
                a => and(a, self.expr(b)?),
            },
            Or(a, b) => match self.expr(a)? {
                Const(1) => Const(1),
                a => or(a, self.expr(b)?),
            },
            Implies(a, b) => match self.expr(a)? {
                Const(0) => Const(1),
                a => or(not(a), self.expr(b)?),
            },
            Cond(c, a, b) => match self.expr(c)? {
                Const(0) => self.expr(b)?,
                Const(_) => self.expr(a)?,
                c => Cond(
                    Box::new(c),
                    Box::new(self.expr(a)?),
                    Box::new(self.expr(b)?),
                ),
            },
            Eq(a, b) => match (self.expr(a)?, self.expr(b)?) {
                (Const(a), Const(b)) => Const(u8::from(a == b)),
                (a, b) => Eq(Box::new(a), Box::new(b)),
            },
            Ne(a, b) => match (self.expr(a)?, self.expr(b)?) {
                (Const(a), Const(b)) => Const(u8::from(a != b)),
                (a, b) => Ne(Box::new(a), Box::new(b)),
            },
            Cmp(op, a, b) => self.pair(a, b, |a, b| Cmp(*op, a, b))?,
            // `none` is kept as it is: reading it stops the run.
            Unwrap(a, path, col) => match self.expr(a)? {
                Const(v) if v > 0 => Const(v - 1),
                a => Unwrap(Box::new(a), *path, *col),
            },
            Wrap(a) => {
                let a = self.expr(a)?;
                self.folded(Wrap(Box::new(a)))?
            }
            In(a, b) => self.pair(a, b, In)?,
            Union(a, b) => self.pair(a, b, Union)?,
            Diff(a, b) => self.pair(a, b, Diff)?,
            SetLit(v) => {
                let v = v.iter().map(|x| self.expr(x)).collect::<R<Vec<_>>>()?;
                self.folded(SetLit(v))?
            }
            Comp { body, .. } => {
                let mut set = Const(0);
                for x in 0..self.setup.ops {
                    let bit = Const(1 << x);
                    let one = match self.under(x as u8, |l| l.expr(body))? {
                        Const(0) => continue,
                        Const(_) => bit,
                        c => Cond(Box::new(c), Box::new(bit), Box::new(Const(0))),
                    };
                    set = self.folded(Union(Box::new(set), Box::new(one)))?;
                }
                set
            }
            Quant { all, body, .. } => {
                let mut out = Const(u8::from(*all));
                for x in 0..self.setup.ops {
                    let one = self.under(x as u8, |l| l.expr(body))?;
                    out = if *all { and(out, one) } else { or(out, one) };
                }
                out
            }
            More(a) => {
                let a = self.expr(a)?;
                self.folded(More(Box::new(a)))?
            }
            Num(n) => Num(Box::new(self.number(n)?)),
            NumCmp(op, a, b) => match (self.number(a)?, self.number(b)?) {
                (a @ NExpr::Const(_), b @ NExpr::Const(_)) => {
                    let e = NumCmp(*op, Box::new(a), Box::new(b));
                    Const(self.ev.eval(&e, &[], &mut Cx::default())?)
                }
                (a, b) => NumCmp(*op, Box::new(a), Box::new(b)),
            },
            NewIn(var, i) => {
                let base = self.c.slots[*var];
                match self.expr(i)? {
                    Const(x) => {
                        let g = self.group[base + usize::from(x)].ok_or("new without a rank")?;
                        NewOf(self.ranks[g].clone())
                    }
                    _ => return Err("new needs an index known before the step".into()),
                }
            }
            Key(k, i) => {
                self.by_index(i, |l, x| Ok(Const(l.constants[*k][usize::from(x)] as u8)))?
            }
            NothingDone => Const(u8::from(self.words.done.is_empty())),
            NewOf(_) | New | Local(_) | Running(_) | AtFirst(_) | At(..) => {
                return Err("a form that a library does not have".into());
            }
        })
    }

    fn pair(
        &mut self,
        a: &CExpr,
        b: &CExpr,
        of: impl Fn(Box<CExpr>, Box<CExpr>) -> CExpr,
    ) -> R<CExpr> {
        let (a, b) = (self.expr(a)?, self.expr(b)?);
        self.folded(of(Box::new(a), Box::new(b)))
    }

    /// An operator whose operands are all known, computed.
    fn folded(&self, e: CExpr) -> R<CExpr> {
        let known = |x: &CExpr| matches!(x, CExpr::Const(_));
        let all = match &e {
            CExpr::Wrap(a) | CExpr::More(a) => known(a),
            CExpr::Cmp(_, a, b) | CExpr::In(a, b) | CExpr::Union(a, b) | CExpr::Diff(a, b) => {
                known(a) && known(b)
            }
            CExpr::SetLit(v) => v.iter().all(known),
            _ => false,
        };
        Ok(if all {
            CExpr::Const(self.ev.eval(&e, &[], &mut Cx::default())?)
        } else {
            e
        })
    }

    /// `f` with one more bound variable.
    fn under<T>(&mut self, x: u8, f: impl FnOnce(&mut Self) -> R<T>) -> R<T> {
        self.env.push(x);
        let r = f(self);
        self.env.pop();
        r
    }

    /// A derived value, in its own scope.
    fn derived(&mut self, k: usize, at: Option<u8>) -> R<CExpr> {
        let c = self.c;
        let env = std::mem::replace(&mut self.env, at.into_iter().collect());
        let op = self.op.take();
        let r = self.expr(&c.sk.program.derived[k]);
        self.env = env;
        self.op = op;
        r
    }

    /// `f` at an index: when only the state knows it, each case.
    fn by_index(&mut self, i: &CExpr, f: impl Fn(&mut Self, u8) -> R<CExpr>) -> R<CExpr> {
        let i = self.expr(i)?;
        if let CExpr::Const(x) = i {
            return f(self, x);
        }
        let last = self.setup.ops as u8 - 1;
        let mut out = f(self, last)?;
        for x in (0..last).rev() {
            let here = CExpr::Eq(Box::new(i.clone()), Box::new(CExpr::Const(x)));
            out = CExpr::Cond(Box::new(here), Box::new(f(self, x)?), Box::new(out));
        }
        Ok(out)
    }

    fn number(&mut self, n: &NExpr) -> R<NExpr> {
        use NExpr::*;
        Ok(match n {
            Const(v) => Const(*v),
            Param(k, None) => Const(self.constants[*k][0]),
            Param(k, Some(i)) => {
                let k = *k;
                let e = self.by_index(i, |l, x| {
                    Ok(CExpr::Num(Box::new(Const(l.constants[k][usize::from(x)]))))
                })?;
                as_number(e)?
            }
            Derived(e) => {
                let e = self.expr(e)?;
                as_number(e)?
            }
            Add(a, b) => add(self.number(a)?, self.number(b)?),
            Sub(a, b) => match (self.number(a)?, self.number(b)?) {
                (Const(a), Const(b)) => Const(a - b),
                (a, Const(0)) => a,
                (a, b) => Sub(Box::new(a), Box::new(b)),
            },
            If(c, a) => match self.expr(c)? {
                CExpr::Const(0) => Const(0),
                CExpr::Const(_) => self.number(a)?,
                c => If(c, Box::new(self.number(a)?)),
            },
            Sum(a) => {
                let mut out = Const(0);
                for x in 0..self.setup.ops {
                    out = add(out, self.under(x as u8, |l| l.number(a))?);
                }
                out
            }
        })
    }

    fn stmts(&mut self, all: &[CStmt]) -> R<Vec<CStmt>> {
        let mut out = Vec::new();
        for s in all {
            self.stmt(s, &mut out)?;
        }
        Ok(out)
    }

    fn stmt(&mut self, s: &CStmt, out: &mut Vec<CStmt>) -> R<()> {
        match s {
            CStmt::Let(k, e) => out.push(CStmt::Let(*k, self.expr(e)?)),
            CStmt::If(c, s) => {
                let c = self.expr(c)?;
                if c == CExpr::Const(0) {
                    return Ok(());
                }
                let mut inner = Vec::new();
                self.stmt(s, &mut inner)?;
                match (c, inner.len()) {
                    (_, 0) => {}
                    (CExpr::Const(_), _) => out.extend(inner),
                    (c, 1) => out.push(CStmt::If(c, Box::new(inner.remove(0)))),
                    (c, _) => out.push(CStmt::If(c, Box::new(CStmt::Block(inner)))),
                }
            }
            CStmt::Set(Target::Slot(k), v) => {
                out.push(CStmt::Set(Target::Slot(*k), self.expr(v)?));
            }
            CStmt::Set(
                Target::Arr {
                    base,
                    index,
                    by_set,
                },
                v,
            ) => {
                let v = self.expr(v)?;
                match self.expr(index)? {
                    CExpr::Const(x) if !by_set => {
                        out.push(CStmt::Set(Target::Slot(base + usize::from(x)), v));
                    }
                    CExpr::Const(set) if matches!(v, CExpr::Const(_)) => {
                        for x in (0..self.setup.ops).filter(|x| set >> x & 1 == 1) {
                            out.push(CStmt::Set(Target::Slot(base + x), v.clone()));
                        }
                    }
                    index => out.push(CStmt::Set(
                        Target::Arr {
                            base: *base,
                            index,
                            by_set: *by_set,
                        },
                        v,
                    )),
                }
            }
            CStmt::Call(k, arg) => {
                let c = self.c;
                let CExpr::Const(x) = self.expr(arg)? else {
                    return Err("a call needs an index known before the step".into());
                };
                let env = std::mem::replace(&mut self.env, vec![x]);
                let op = self.op.take();
                let r = self.stmts(&c.defs[*k]);
                self.env = env;
                self.op = op;
                out.extend(r?);
            }
            CStmt::Set(..) | CStmt::Start(_) | CStmt::Stop(_) | CStmt::Block(_) => {
                return Err("a statement that a library does not have".into());
            }
        }
        Ok(())
    }

    fn template(&mut self, t: &CTemplate) -> R<CTemplate> {
        let mut out = CTemplate::default();
        for p in &t.0 {
            self.piece(p, &mut out)?;
        }
        Ok(out)
    }

    fn piece(&mut self, p: &CPiece, out: &mut CTemplate) -> R<()> {
        match p {
            CPiece::Text(t) => push_text(out, t),
            CPiece::Value(e, ty) => {
                let e = self.expr(e)?;
                let e = if *ty == Ty::Num {
                    CExpr::Num(Box::new(as_number(e)?))
                } else {
                    e
                };
                let known = match &e {
                    CExpr::Const(_) => true,
                    CExpr::Num(n) => matches!(**n, NExpr::Const(_)),
                    _ => false,
                };
                let piece = CPiece::Value(e, ty.clone());
                if known {
                    let one = CTemplate(vec![piece]);
                    let t = self.ev.render(&one, &[], &mut Cx::default())?;
                    push_text(out, &t);
                } else {
                    out.0.push(piece);
                }
            }
            CPiece::Str(s) => match self.chosen(s)? {
                CStr::Lit(t) => splice(out, t),
                s => out.0.push(CPiece::Str(s)),
            },
            CPiece::Given(Given::Label) => splice(out, self.words.label.clone()),
            CPiece::Given(Given::Done) => push_text(out, &self.words.done.join(", ")),
            CPiece::Given(Given::Lost) => push_text(out, &self.words.lost.join(", ")),
            CPiece::RunTitle | CPiece::Param(_) | CPiece::Number | CPiece::For { .. } => {
                return Err("a text that a library does not have".into());
            }
        }
        Ok(())
    }

    fn chosen(&mut self, s: &CStr) -> R<CStr> {
        Ok(match s {
            CStr::Lit(t) => CStr::Lit(self.template(t)?),
            CStr::Cond(c, a, b) => match self.expr(c)? {
                CExpr::Const(0) => self.chosen(b)?,
                CExpr::Const(_) => self.chosen(a)?,
                c => CStr::Cond(c, Box::new(self.chosen(a)?), Box::new(self.chosen(b)?)),
            },
        })
    }
}

/// A write of an operation that the element's parameters keep.
struct Made {
    name: String,
    always: bool,
    act: Vec<CStmt>,
}

/// The writes made, and those lost: one bit per write that can fail alone.
fn kept(writes: &[Made], bits: Option<usize>) -> (Vec<(usize, &Made)>, Vec<&Made>) {
    let (mut done, mut lost) = (Vec::new(), Vec::new());
    let mut bit = 0;
    for (k, w) in writes.iter().enumerate() {
        let made = match bits {
            Some(b) if !w.always => {
                bit += 1;
                b >> (bit - 1) & 1 == 1
            }
            _ => true,
        };
        if made {
            done.push((k, w));
        } else {
            lost.push(w);
        }
    }
    (done, lost)
}

/// A reaction that can hold, linked.
struct Held<'r> {
    when: Option<CExpr>,
    then: Then,
    act: Vec<CStmt>,
    from: Option<&'r Reaction>,
}

impl Held<'_> {
    fn stop() -> Self {
        Held {
            when: None,
            then: Then::Stop,
            act: Vec::new(),
            from: None,
        }
    }
}

fn after_label(t: &str) -> CTemplate {
    CTemplate(vec![
        CPiece::Given(Given::Label),
        CPiece::Text(t.to_string()),
    ])
}

fn push_text(out: &mut CTemplate, t: &str) {
    if t.is_empty() {
        return;
    }
    if let Some(CPiece::Text(last)) = out.0.last_mut() {
        last.push_str(t);
    } else {
        out.0.push(CPiece::Text(t.to_string()));
    }
}

fn splice(out: &mut CTemplate, t: CTemplate) {
    for p in t.0 {
        match p {
            CPiece::Text(t) => push_text(out, &t),
            p => out.0.push(p),
        }
    }
}

fn not(a: CExpr) -> CExpr {
    match a {
        CExpr::Const(v) => CExpr::Const(u8::from(v == 0)),
        CExpr::Not(a) => *a,
        a => CExpr::Not(Box::new(a)),
    }
}

fn and(a: CExpr, b: CExpr) -> CExpr {
    match (a, b) {
        (CExpr::Const(0), _) | (_, CExpr::Const(0)) => CExpr::Const(0),
        (CExpr::Const(_), x) | (x, CExpr::Const(_)) => x,
        (a, b) => CExpr::And(Box::new(a), Box::new(b)),
    }
}

fn or(a: CExpr, b: CExpr) -> CExpr {
    match (a, b) {
        (CExpr::Const(0), x) | (x, CExpr::Const(0)) => x,
        (CExpr::Const(_), _) | (_, CExpr::Const(_)) => CExpr::Const(1),
        (a, b) => CExpr::Or(Box::new(a), Box::new(b)),
    }
}

/// Two conditions, where `None` always holds.
fn both(a: Option<CExpr>, b: Option<CExpr>) -> Option<CExpr> {
    match (a, b) {
        (None, x) | (x, None) => x.filter(|x| *x != CExpr::Const(1)),
        (Some(a), Some(b)) => Some(and(a, b)).filter(|x| *x != CExpr::Const(1)),
    }
}

fn add(a: NExpr, b: NExpr) -> NExpr {
    match (a, b) {
        (NExpr::Const(a), NExpr::Const(b)) => NExpr::Const(a + b),
        (NExpr::Const(0), x) | (x, NExpr::Const(0)) => x,
        (a, b) => NExpr::Add(Box::new(a), Box::new(b)),
    }
}

/// A linked value of type number, as a number.
fn as_number(e: CExpr) -> R<NExpr> {
    Ok(match e {
        CExpr::Num(n) => *n,
        CExpr::Cond(c, a, b) => add(
            NExpr::If((*c).clone(), Box::new(as_number(*a)?)),
            NExpr::If(not(*c), Box::new(as_number(*b)?)),
        ),
        _ => return Err("a value that is not a number".into()),
    })
}

// ---------------------------------------------------------------- running

impl Linked<'_> {
    /// The value of variable `name` for operation `op`: a bool is 0 or 1, an enum or a
    /// count its position, an optional value 0 for `none`.
    pub fn value(&self, s: &[u8], name: &str, op: usize) -> u8 {
        let k = self.c.sk.state.iter().position(|v| v.name == name);
        let k = k.unwrap_or_else(|| panic!("the library has no variable '{name}'"));
        s[self.c.slots[k] + op]
    }

    /// The hypotheses of the library that apply to this design, whether the problem assumes
    /// them or not: see `applies.rs`.
    pub fn applies(&self) -> &BTreeSet<String> {
        &self.applies
    }

    /// The first run-time error met, if any: the graph is then incomplete.
    pub fn error(&self) -> Option<String> {
        self.error.borrow().clone()
    }

    fn holds(&self, c: &Option<CExpr>, s: &[u8], cx: &mut Cx) -> R<bool> {
        match c {
            None => Ok(true),
            Some(c) => Ok(self.ev.eval(c, s, cx)? != 0),
        }
    }

    /// The steps of one element, in the order of its variants: with `crash`, those where
    /// the process crashes inside a step, and otherwise the others.
    fn take(
        &self,
        x: &Linked1,
        op: usize,
        s: &[u8],
        crash: bool,
        out: &mut Vec<Step<Box<[u8]>, String>>,
    ) -> R<()> {
        let mut cx = Cx::default();
        // The names first: the guard may use them.
        if x.slots > 0 {
            cx.lets = vec![0; x.slots];
            for (k, e) in &x.lets {
                cx.lets[*k] = self.ev.eval(e, s, &mut cx)?;
            }
        }
        if !self.holds(&x.guard, s, &mut cx)? {
            return Ok(());
        }
        let crashes = s.len() - 1;
        let from = out.len();
        for (when, variants) in &x.cases {
            if !self.holds(when, s, &mut cx)? {
                continue;
            }
            for v in variants {
                if (v.after == After::Crash) != crash
                    || v.crash && s[crashes] >= self.max_crashes
                    || !self.holds(&v.when, s, &mut cx)?
                {
                    continue;
                }
                let mut t: Box<[u8]> = s.into();
                for a in &v.act {
                    self.ev.exec(a, &mut t, &mut cx)?;
                }
                if v.ranks {
                    for g in &self.ranks {
                        renumber(g.iter(), &mut t);
                    }
                }
                if v.crash {
                    t[crashes] += 1;
                }
                self.finish(v.after, op, &mut t);
                let label = match &v.label {
                    Label::Text(l) => l.clone(),
                    Label::Read(l) => self.ev.render(l, s, &mut cx)?,
                };
                if v.twin && out[from..].iter().any(|x| x.label == label && x.next == t) {
                    continue;
                }
                out.push(Step {
                    label,
                    fair: v.fair,
                    next: t,
                });
            }
            break;
        }
        Ok(())
    }

    fn finish(&self, after: After, op: usize, t: &mut [u8]) {
        let (request, position) = (self.c.slots[REQUEST] + op, self.c.slots[POSITION] + op);
        match after {
            After::Nothing => {}
            After::Fail => {
                t[request] = FAILED;
                t[position] = 0;
            }
            After::Advance if t[request] != RUNNING => t[position] = 0,
            After::Advance => {
                t[position] += 1;
                if usize::from(t[position]) >= self.program[op].len() {
                    t[request] = file::COMPLETED;
                    t[position] = 0;
                }
            }
            After::Crash => self.crash(t),
        }
    }

    fn running(&self, s: &[u8], op: usize) -> bool {
        self.active[op] && s[self.c.slots[REQUEST] + op] == RUNNING
    }

    /// The process loses its memory: every request in progress.
    fn crash(&self, t: &mut [u8]) {
        for op in 0..self.program.len() {
            if self.running(t, op) {
                t[self.c.slots[REQUEST] + op] = CRASHED;
                t[self.c.slots[POSITION] + op] = 0;
            }
        }
    }

    fn all(&self, s: &[u8], out: &mut Vec<Step<Box<[u8]>, String>>) -> R<()> {
        let named = |x: &Linked1, r: R<()>| r.map_err(|e| format!("{}: {e}", x.who));
        let ops = 0..self.program.len();
        let here = |op: usize| &self.program[op][usize::from(s[self.c.slots[POSITION] + op])];
        for op in ops.clone().filter(|&op| self.active[op]) {
            if self.running(s, op) {
                let x = here(op);
                named(x, self.take(x, op, s, false, out))?;
            } else {
                for x in &self.client[op] {
                    named(x, self.take(x, op, s, false, out))?;
                }
            }
        }
        let crashes = s.len() - 1;
        if s[crashes] < self.max_crashes && ops.clone().any(|op| self.running(s, op)) {
            for op in ops.filter(|&op| self.running(s, op)) {
                let x = here(op);
                named(x, self.take(x, op, s, true, out))?;
            }
            let mut t: Box<[u8]> = s.into();
            self.crash(&mut t);
            t[crashes] += 1;
            out.push(Step {
                label: CRASH.to_string(),
                fair: false,
                next: t,
            });
        }
        for x in &self.others {
            named(x, self.take(x, 0, s, false, out))?;
        }
        Ok(())
    }
}

impl System for Linked<'_> {
    type State = Box<[u8]>;
    type Label = String;

    /// Every variable at its first value, no crash.
    fn initial(&self) -> Box<[u8]> {
        vec![0; self.c.sk.program.slots + 1].into_boxed_slice()
    }

    fn successors(&self, s: &Box<[u8]>, out: &mut Vec<Step<Box<[u8]>, String>>) {
        if self.error.borrow().is_some() {
            return;
        }
        let from = out.len();
        if let Err(e) = self.all(s, out) {
            out.truncate(from);
            *self.error.borrow_mut() = Some(e);
        }
    }
}
