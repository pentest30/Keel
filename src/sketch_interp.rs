//! The interpreter of sketch files: a compiled sketch (`sketch_file`) run as an
//! `explore::System`, with the semantics of docs/sketch-format.md.
//!
//! A state is one byte per slot (the layout of `sketch_file::ir::Program`). A run-time
//! error (a `none` read as a value, two steps whose labels read the same with different
//! steadiness, `lowest` over indices that differ) is recorded on the instance, which then
//! produces no more successors: the explorer never panics on a sketch file.

use crate::explore::{self, Graph, System};
use crate::liveness::{Bottoms, bottom_components, fair_cycle_in};
use crate::predictions::design_name;
use crate::sketch_file::ir::{
    Action, ActionItem, ActorAt, Body, CExpr, CPiece, CStmt, CStr, CTemplate, Cmp, Fault, Item,
    NExpr, OrdSlot, Program, PropKind, Property, Rule, RunAt, Target,
};
use crate::sketch_file::{Design, Sketch, Ty};
use serde::Serialize;
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::rc::Rc;

type R<T> = Result<T, String>;

/// Where a counter stops: none, one, many.
const MANY: u8 = 2;

fn holds<T: PartialOrd>(op: Cmp, a: T, b: T) -> bool {
    match op {
        Cmp::Lt => a < b,
        Cmp::Le => a <= b,
        Cmp::Gt => a > b,
        Cmp::Ge => a >= b,
    }
}

/// The rank an ordinal slot holds, if it holds one.
fn rank(o: &OrdSlot, v: u8) -> Option<u8> {
    match (o.opt, v) {
        (true, 0) => None,
        (true, v) => Some(v - 1),
        (false, v) => Some(v),
    }
}

/// A rank above those of `slots`.
fn above<'o>(slots: impl Iterator<Item = &'o OrdSlot>, s: &[u8]) -> u8 {
    let top = slots.filter_map(|o| rank(o, s[o.slot])).max();
    top.map_or(0, |t| t + 1)
}

/// Renumbers `slots` densely, keeping their order.
pub(crate) fn renumber<'o>(slots: impl Iterator<Item = &'o OrdSlot> + Clone, t: &mut [u8]) {
    let mut values: Vec<u8> = slots.clone().filter_map(|o| rank(o, t[o.slot])).collect();
    values.sort_unstable();
    values.dedup();
    for o in slots {
        if let Some(v) = rank(o, t[o.slot]) {
            let r = values.iter().position(|&x| x == v).unwrap_or(0) as u8;
            t[o.slot] = if o.opt { r + 1 } else { r };
        }
    }
}

/// What a check runs with: parameter values, the faults and optional actors present, and
/// the effective value of each hypothesis (after `implies`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunConfig {
    pub params: Vec<usize>,
    /// Indices into the sketch's faults.
    pub faults: Vec<usize>,
    /// Indices into the sketch's actors (optional ones).
    pub actors: Vec<usize>,
    pub hypotheses: Vec<bool>,
    pub max_states: usize,
}

/// The hypotheses that hypothesis `k` makes true, directly or not. A checked sketch has no
/// cycle among them.
pub(crate) fn implied(sk: &Sketch, k: usize) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::new();
    let mut stack = vec![k];
    while let Some(h) = stack.pop() {
        for &t in &sk.program.hypotheses[h].implies {
            if !out.contains(&t) {
                out.push(t);
                stack.push(t);
            }
        }
    }
    out
}

/// The strongest hypotheses that are on: those that no other one implies.
pub(crate) fn strongest(sk: &Sketch, on: &[bool]) -> Vec<usize> {
    let all: Vec<usize> = (0..on.len()).filter(|&k| on[k]).collect();
    let implied: Vec<usize> = all.iter().flat_map(|&k| implied(sk, k)).collect();
    all.into_iter().filter(|k| !implied.contains(k)).collect()
}

/// Builds a run configuration from names given on the command line. A parameter not given
/// takes its default; a hypothesis not assumed is withdrawn (the worst case).
/// `sketch_ways::ways` gives the values to run when no source settles a hypothesis.
pub fn config(
    sk: &Sketch,
    params: &[(String, usize)],
    faults: &[String],
    flags: &[String],
    assume: &[String],
    withdraw: &[String],
    max_states: Option<usize>,
) -> R<RunConfig> {
    let mut values: Vec<usize> = sk.params.iter().map(|p| p.default).collect();
    for (name, v) in params {
        let Some(k) = sk.params.iter().position(|p| p.name == *name) else {
            let all: Vec<&str> = sk.params.iter().map(|p| p.name.as_str()).collect();
            return Err(format!("unknown parameter '{name}': {}", all.join(", ")));
        };
        let p = &sk.params[k];
        if !(p.min..=p.max).contains(v) {
            return Err(format!("{name} must be {} to {}", p.min, p.max));
        }
        values[k] = *v;
    }
    let mut fs = Vec::new();
    for f in faults {
        match sk.faults.iter().position(|x| x.name == *f) {
            Some(k) => {
                if !fs.contains(&k) {
                    fs.push(k);
                }
            }
            None => {
                let all: Vec<&str> = sk.faults.iter().map(|x| x.name.as_str()).collect();
                return Err(format!("unknown fault '{f}': {}", all.join(", ")));
            }
        }
    }
    fs.sort_unstable();
    let mut actors = Vec::new();
    for fl in flags {
        match sk
            .actors
            .iter()
            .position(|a| a.optional && a.flag.as_deref() == Some(fl.as_str()))
        {
            Some(k) => actors.push(k),
            None => {
                let all = sk.actor_flags();
                return Err(format!("unknown flag '{fl}': {}", all.join(", ")));
            }
        }
    }
    actors.sort_unstable();
    actors.dedup();
    let hyps = &sk.program.hypotheses;
    let find = |k: &str| -> R<usize> {
        hyps.iter().position(|h| h.key == k).ok_or_else(|| {
            let all: Vec<&str> = hyps.iter().map(|h| h.key.as_str()).collect();
            format!("unknown hypothesis '{k}': {}", all.join(", "))
        })
    };
    let mut on = vec![false; hyps.len()];
    // Who made each hypothesis true, for the contradiction message.
    let mut by: Vec<Option<usize>> = vec![None; hyps.len()];
    for a in assume {
        let k = find(a)?;
        for h in std::iter::once(k).chain(implied(sk, k)) {
            on[h] = true;
            by[h].get_or_insert(k);
        }
    }
    for w in withdraw {
        let k = find(w)?;
        if let Some(a) = by[k] {
            return Err(format!(
                "{} is assumed but {} withdrawn: the first implies the second",
                hyps[a].key, hyps[k].key
            ));
        }
    }
    let n = permutation_count(sk, &values);
    if n > MAX_PERMUTATIONS {
        return Err(format!(
            "the symmetric indices have {n} permutations at these sizes, more than {MAX_PERMUTATIONS}: lower a parameter"
        ));
    }
    Ok(RunConfig {
        params: values,
        faults: fs,
        actors,
        hypotheses: on,
        max_states: max_states.unwrap_or(sk.max_states),
    })
}

/// One successor, with what a trace shows of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Succ {
    pub label: String,
    pub next: Box<[u8]>,
    pub steady: bool,
    /// Its kind of step.
    pub key: String,
    pub actor: String,
    /// The values a replay's map reads at this step (`sketch_file::Seen`), in its order.
    pub seen: Vec<String>,
}

/// The evaluation context: the run being stepped, `self`, the `let`s and bound variables.
#[derive(Default)]
pub(crate) struct Cx {
    run: Option<(usize, usize)>,
    this: Option<usize>,
    pub(crate) lets: Vec<u8>,
    env: Vec<u8>,
    /// The number an index's `show` displays.
    number: Option<usize>,
    /// The run's `end` is being applied: a phase change keeps its locals until it is done.
    ending: bool,
}

impl Cx {
    fn of_run(run: usize, index: usize, per: bool, lets: usize) -> Cx {
        Cx {
            run: Some((run, index)),
            this: per.then_some(index),
            lets: vec![0; lets],
            ..Cx::default()
        }
    }
}

/// The read-only part: the sketch, the design and the configuration.
pub(crate) struct Ev<'a> {
    sk: &'a Sketch,
    p: &'a Program,
    d: &'a Design,
    cfg: &'a RunConfig,
    /// The size of each index.
    sizes: Vec<usize>,
    /// Per index and position: the slots of that position, in layout order.
    by_pos: Vec<Vec<Vec<usize>>>,
    /// The run instance taking a step, until its own step stops or restarts it.
    stepping: Cell<Option<(usize, usize)>>,
}

impl<'a> Ev<'a> {
    fn new(sk: &'a Sketch, d: &'a Design, cfg: &'a RunConfig) -> Ev<'a> {
        let p = &sk.program;
        let sizes: Vec<usize> = sk.indexes.iter().map(|i| cfg.params[i.param]).collect();
        let mut by_pos: Vec<Vec<Vec<usize>>> = sizes.iter().map(|&n| vec![Vec::new(); n]).collect();
        for (k, at) in p.index_of.iter().enumerate() {
            if let Some((i, x)) = *at
                && x < sizes[i]
            {
                by_pos[i][x].push(k);
            }
        }
        Ev {
            sk,
            p,
            d,
            cfg,
            sizes,
            by_pos,
            stepping: Cell::new(None),
        }
    }

    /// For the expressions of a linked library, which name neither a hole, a parameter nor
    /// a run.
    pub(crate) fn linked(sk: &'a Sketch) -> Ev<'a> {
        static DESIGN: Design = Design(Vec::new());
        static CONFIG: RunConfig = RunConfig {
            params: Vec::new(),
            faults: Vec::new(),
            actors: Vec::new(),
            hypotheses: Vec::new(),
            max_states: 0,
        };
        Ev {
            sk,
            p: &sk.program,
            d: &DESIGN,
            cfg: &CONFIG,
            sizes: sk.indexes.iter().map(|i| sk.params[i.param].max).collect(),
            by_pos: Vec::new(),
            stepping: Cell::new(None),
        }
    }

    fn active(&self, slot: usize) -> bool {
        self.p.index_of[slot].is_none_or(|(i, x)| x < self.sizes[i])
    }

    fn key(&self, kind: usize) -> &str {
        self.p.kinds.get(kind).map_or("?", |k| k.0.as_str())
    }

    /// The initial state: every value at its first, and the runs bound to the first value
    /// of their phase in progress (every index starts there).
    fn initial(&self) -> R<Box<[u8]>> {
        let mut t = vec![0; self.p.slots];
        for (i, &n) in self.sizes.iter().enumerate() {
            for x in 0..n {
                for (k, r) in self.p.runs.iter().enumerate() {
                    if r.per == Some(i) && matches!(r.phase, Some((_, 0))) {
                        self.start_run(k, x, &mut t)
                            .map_err(|e| format!("the initial state: {e}"))?;
                    }
                }
            }
        }
        self.renumber(&mut t);
        Ok(t.into_boxed_slice())
    }

    // ------------------------------------------------------------ expressions

    fn run_slot(&self, ra: &RunAt, s: &[u8], cx: &mut Cx) -> R<(usize, usize)> {
        let x = match &ra.arg {
            Some(a) => usize::from(self.eval(a, s, cx)?),
            None => 0,
        };
        Ok((x, self.p.runs[ra.run].slot(x)))
    }

    pub(crate) fn eval(&self, e: &CExpr, s: &[u8], cx: &mut Cx) -> R<u8> {
        Ok(match e {
            CExpr::Const(v) => *v,
            CExpr::Hole(h) => self.d.0[*h],
            CExpr::Slot(k) => s[*k],
            CExpr::Arr(base, i) => s[base + usize::from(self.eval(i, s, cx)?)],
            CExpr::Local(k) => {
                let (r, x) = cx.run.ok_or("a local outside a run")?;
                s[self.p.runs[r].slot(x) + 1 + k]
            }
            CExpr::Let(k) => cx.lets[*k],
            CExpr::Bound(k) => cx.env[*k],
            CExpr::SelfIdx => cx.this.map(|x| x as u8).ok_or("self outside an index")?,
            CExpr::Derived(k) => self.eval(&self.p.derived[*k], s, &mut Cx::default())?,
            CExpr::Not(a) => u8::from(self.eval(a, s, cx)? == 0),
            CExpr::And(a, b) => u8::from(self.eval(a, s, cx)? != 0 && self.eval(b, s, cx)? != 0),
            CExpr::Or(a, b) => u8::from(self.eval(a, s, cx)? != 0 || self.eval(b, s, cx)? != 0),
            CExpr::Implies(a, b) => {
                u8::from(self.eval(a, s, cx)? == 0 || self.eval(b, s, cx)? != 0)
            }
            CExpr::Cond(c, a, b) => {
                if self.eval(c, s, cx)? != 0 {
                    self.eval(a, s, cx)?
                } else {
                    self.eval(b, s, cx)?
                }
            }
            CExpr::Eq(a, b) => u8::from(self.eval(a, s, cx)? == self.eval(b, s, cx)?),
            CExpr::Ne(a, b) => u8::from(self.eval(a, s, cx)? != self.eval(b, s, cx)?),
            CExpr::Cmp(op, a, b) => {
                let (a, b) = (self.eval(a, s, cx)?, self.eval(b, s, cx)?);
                u8::from(holds(*op, a, b))
            }
            CExpr::Unwrap(a, path, col) => match self.eval(a, s, cx)? {
                0 => {
                    return Err(format!(
                        "{}: column {}: a value that is none is read where a value is needed",
                        self.p.paths.get(*path).map_or("?", String::as_str),
                        col + 1
                    ));
                }
                v => v - 1,
            },
            CExpr::Wrap(a) => self.eval(a, s, cx)? + 1,
            CExpr::In(x, set) => {
                let x = self.eval(x, s, cx)?;
                (self.eval(set, s, cx)? >> x) & 1
            }
            CExpr::Union(a, b) => self.eval(a, s, cx)? | self.eval(b, s, cx)?,
            CExpr::Diff(a, b) => self.eval(a, s, cx)? & !self.eval(b, s, cx)?,
            CExpr::SetLit(xs) => {
                let mut m = 0u8;
                for x in xs {
                    m |= 1 << self.eval(x, s, cx)?;
                }
                m
            }
            CExpr::Comp { index, body } => {
                let mut m = 0u8;
                for x in 0..self.sizes[*index] {
                    cx.env.push(x as u8);
                    let v = self.eval(body, s, cx);
                    cx.env.pop();
                    if v? != 0 {
                        m |= 1 << x;
                    }
                }
                m
            }
            CExpr::Quant { all, index, body } => {
                let mut out = *all;
                for x in 0..self.sizes[*index] {
                    cx.env.push(x as u8);
                    let v = self.eval(body, s, cx);
                    cx.env.pop();
                    if (v? != 0) != *all {
                        out = !*all;
                        break;
                    }
                }
                u8::from(out)
            }
            CExpr::Running(ra) => {
                let (_, slot) = self.run_slot(ra, s, cx)?;
                u8::from(s[slot] != 0)
            }
            CExpr::AtFirst(ra) => {
                let (x, slot) = self.run_slot(ra, s, cx)?;
                u8::from(s[slot] != 0 && Some(s[slot]) == self.first(ra.run, x, s)?)
            }
            CExpr::At(ra, pos) => {
                let (_, slot) = self.run_slot(ra, s, cx)?;
                u8::from(s[slot] == *pos)
            }
            CExpr::New => self.new_ordinal(s),
            CExpr::More(a) => (self.eval(a, s, cx)? + 1).min(MANY),
            CExpr::NumCmp(op, a, b) => {
                u8::from(holds(*op, self.number(a, s, cx)?, self.number(b, s, cx)?))
            }
            CExpr::NewOf(slots) => above(slots.iter(), s),
            CExpr::Num(_)
            | CExpr::NewIn(..)
            | CExpr::Key(..)
            | CExpr::DerivedAt(..)
            | CExpr::NothingDone => return Err("a form that linking replaces".into()),
        })
    }

    /// A number of a linked library.
    fn number(&self, e: &NExpr, s: &[u8], cx: &mut Cx) -> R<i64> {
        Ok(match e {
            NExpr::Const(v) => *v,
            NExpr::Add(a, b) => self.number(a, s, cx)? + self.number(b, s, cx)?,
            NExpr::Sub(a, b) => self.number(a, s, cx)? - self.number(b, s, cx)?,
            NExpr::If(c, a) => {
                if self.eval(c, s, cx)? != 0 {
                    self.number(a, s, cx)?
                } else {
                    0
                }
            }
            NExpr::Param(..) | NExpr::Derived(_) | NExpr::Sum(_) => {
                return Err("a number that linking replaces".into());
            }
        })
    }

    /// The ordinal slots in use at these sizes.
    fn ords(&self) -> impl Iterator<Item = &OrdSlot> + Clone {
        self.p.ords.iter().filter(|o| self.active(o.slot))
    }

    /// A value above every ordinal of the state.
    fn new_ordinal(&self, s: &[u8]) -> u8 {
        above(self.ords(), s)
    }

    /// Renumbers the ordinals densely, keeping their order.
    fn renumber(&self, t: &mut [u8]) {
        renumber(self.ords(), t);
    }

    // ------------------------------------------------------------ runs

    /// The first position of a run instance, on its initial locals; `None` when no step of
    /// it is taken.
    fn first(&self, run: usize, x: usize, s: &[u8]) -> R<Option<u8>> {
        let r = &self.p.runs[run];
        let mut t = s.to_vec();
        let slot = r.slot(x);
        for k in 0..r.locals.len() {
            t[slot + 1 + k] = 0;
        }
        self.next_pos(run, x, 0, &t)
    }

    /// The position of the first step from item `from` whose `if` holds, or `None` when
    /// an `end_if` holds first or no step is left.
    fn next_pos(&self, run: usize, x: usize, from: usize, s: &[u8]) -> R<Option<u8>> {
        let r = &self.p.runs[run];
        let mut cx = Cx::of_run(run, x, r.per.is_some(), 0);
        for (i, item) in r.items.iter().enumerate().skip(from) {
            match item {
                Item::EndIf(c) => {
                    if self.eval(c, s, &mut cx)? != 0 {
                        return Ok(None);
                    }
                }
                Item::Step { cond, .. } => {
                    let holds = match cond {
                        Some(c) => self.eval(c, s, &mut cx)? != 0,
                        None => true,
                    };
                    if holds {
                        return Ok(Some((i + 1) as u8));
                    }
                }
            }
        }
        Ok(None)
    }

    fn stop_run(&self, run: usize, x: usize, t: &mut [u8]) {
        if self.stepping.get() == Some((run, x)) {
            self.stepping.set(None);
        }
        let r = &self.p.runs[run];
        let slot = r.slot(x);
        for k in 0..r.stride() {
            t[slot + k] = 0;
        }
    }

    /// Starts a run at its first step. A run without one is an error: its `end` would apply
    /// in the middle of the statement that starts it, one index before the other in
    /// `p[{set}] = v`, and the positions of the index would no longer be interchangeable.
    fn start_run(&self, run: usize, x: usize, t: &mut [u8]) -> R<()> {
        self.stop_run(run, x, t);
        let r = &self.p.runs[run];
        t[r.slot(x)] = self.first(run, x, t)?.ok_or_else(|| {
            format!(
                "run '{}' ends as it starts, with no step taken: start it only in the designs and at the sizes where it has one",
                r.name
            )
        })?;
        Ok(())
    }

    /// The run is done: its `end` applies, with its locals visible, then its locals reset.
    fn end_run(&self, run: usize, x: usize, t: &mut [u8]) -> R<()> {
        let r = &self.p.runs[run];
        let slot = r.slot(x);
        t[slot] = 0;
        let mut cx = Cx::of_run(run, x, r.per.is_some(), r.end_lets);
        cx.ending = true;
        for st in &r.end {
            self.exec(st, t, &mut cx)?;
        }
        // Unless `end` started the run again, its locals reset.
        if t[slot] == 0 {
            for k in 1..r.stride() {
                t[slot + k] = 0;
            }
        }
        Ok(())
    }

    /// Sets a phase, stopping and starting the runs bound to it. `ending` is the run whose
    /// `end` is applied: it stops, but keeps its locals until its `end` is done.
    fn set_phase(
        &self,
        phase: usize,
        x: usize,
        v: u8,
        t: &mut [u8],
        ending: Option<(usize, usize)>,
    ) -> R<()> {
        let slot = self.p.phase_base[phase] + x;
        let old = t[slot];
        if old == v {
            return Ok(());
        }
        t[slot] = v;
        for (k, r) in self.p.runs.iter().enumerate() {
            if r.phase == Some((phase, old)) {
                if ending == Some((k, x)) {
                    t[r.slot(x)] = 0;
                } else {
                    self.stop_run(k, x, t);
                }
            }
        }
        for (k, r) in self.p.runs.iter().enumerate() {
            if r.phase == Some((phase, v)) {
                self.start_run(k, x, t)?;
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------ statements

    fn each(&self, index: usize, by_set: bool, ix: u8) -> Vec<usize> {
        if by_set {
            (0..self.sizes[index])
                .filter(|x| (ix >> x) & 1 == 1)
                .collect()
        } else {
            vec![usize::from(ix)]
        }
    }

    pub(crate) fn exec(&self, st: &CStmt, t: &mut [u8], cx: &mut Cx) -> R<()> {
        match st {
            CStmt::Let(k, e) => cx.lets[*k] = self.eval(e, t, cx)?,
            CStmt::If(c, s) => {
                if self.eval(c, t, cx)? != 0 {
                    self.exec(s, t, cx)?;
                }
            }
            CStmt::Start(ra) => {
                let (x, _) = self.run_slot(ra, t, cx)?;
                self.start_run(ra.run, x, t)?;
            }
            CStmt::Stop(ra) => {
                let (x, _) = self.run_slot(ra, t, cx)?;
                self.stop_run(ra.run, x, t);
            }
            CStmt::Call(..) => return Err("a call that linking replaces".into()),
            CStmt::Block(v) => {
                for s in v {
                    self.exec(s, t, cx)?;
                }
            }
            CStmt::Set(target, value) => {
                let v = self.eval(value, t, cx)?;
                match target {
                    Target::Slot(k) => t[*k] = v,
                    Target::Local(k) => {
                        let (r, x) = cx.run.ok_or("a local outside a run")?;
                        let slot = self.p.runs[r].slot(x) + 1 + k;
                        t[slot] = v;
                    }
                    Target::Arr {
                        base,
                        index,
                        by_set,
                    } => {
                        let ix = self.eval(index, t, cx)?;
                        let i = self.p.index_of[*base].map_or(0, |(i, _)| i);
                        for x in self.each(i, *by_set, ix) {
                            t[base + x] = v;
                        }
                    }
                    Target::Phase {
                        phase,
                        index,
                        by_set,
                    } => {
                        let ix = self.eval(index, t, cx)?;
                        let i = self.sk.phases[*phase].over;
                        let ending = if cx.ending { cx.run } else { None };
                        for x in self.each(i, *by_set, ix) {
                            self.set_phase(*phase, x, v, t, ending)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// A body's `do`, then the first case that holds and its `do`; returns the label, and
    /// the values read with it.
    fn body(&self, b: &Body, t: &mut [u8], cx: &mut Cx) -> R<(String, Vec<String>)> {
        for st in &b.act {
            self.exec(st, t, cx)?;
        }
        for case in &b.cases {
            let holds = match &case.when {
                Some(w) => self.eval(w, t, cx)? != 0,
                None => true,
            };
            if holds {
                for st in &case.act {
                    self.exec(st, t, cx)?;
                }
                let label = self.render(&case.label, t, cx)?;
                let seen = case.seen.iter().map(|v| self.render(v, t, cx));
                return Ok((label, seen.collect::<R<_>>()?));
            }
        }
        Err("no case holds".into())
    }

    // ------------------------------------------------------------ text

    pub(crate) fn render(&self, tpl: &CTemplate, s: &[u8], cx: &mut Cx) -> R<String> {
        let mut out = String::new();
        for piece in &tpl.0 {
            match piece {
                CPiece::Text(x) => out.push_str(x),
                CPiece::Value(CExpr::Num(n), _) => {
                    let v = self.number(n, s, cx)?;
                    out.push_str(&v.to_string());
                }
                CPiece::Value(e, ty) => {
                    let v = self.eval(e, s, cx)?;
                    out.push_str(&self.display(v, ty)?);
                }
                CPiece::Str(c) => out.push_str(&self.text(c, s, cx)?),
                CPiece::RunTitle => {
                    let (r, x) = cx.run.ok_or("{run} outside a run")?;
                    out.push_str(&self.run_title(r, x, s)?);
                }
                CPiece::Param(k) => out.push_str(&self.cfg.params[*k].to_string()),
                CPiece::Given(_) => return Err("words that linking replaces".into()),
                CPiece::Number => {
                    out.push_str(&(cx.number.ok_or("{n} outside an index")? + 1).to_string())
                }
                CPiece::For {
                    index,
                    cond,
                    item,
                    sep,
                    empty,
                } => {
                    let mut items = Vec::new();
                    for x in 0..self.sizes[*index] {
                        cx.env.push(x as u8);
                        let r = (|| {
                            let holds = match cond {
                                Some(c) => self.eval(c, s, cx)? != 0,
                                None => true,
                            };
                            if holds {
                                self.render(item, s, cx).map(Some)
                            } else {
                                Ok(None)
                            }
                        })();
                        cx.env.pop();
                        if let Some(text) = r? {
                            items.push(text);
                        }
                    }
                    if items.is_empty() {
                        if let Some(e) = empty {
                            out.push_str(&self.render(e, s, cx)?);
                        }
                    } else {
                        let sep = self.render(sep, s, cx)?;
                        out.push_str(&items.join(&sep));
                    }
                }
            }
        }
        Ok(out)
    }

    fn text(&self, c: &CStr, s: &[u8], cx: &mut Cx) -> R<String> {
        match c {
            CStr::Lit(t) => self.render(t, s, cx),
            CStr::Cond(k, a, b) => {
                if self.eval(k, s, cx)? != 0 {
                    self.text(a, s, cx)
                } else {
                    self.text(b, s, cx)
                }
            }
        }
    }

    pub(crate) fn show_index(&self, index: usize, x: usize, s: &[u8]) -> R<String> {
        let mut cx = Cx {
            number: Some(x),
            ..Cx::default()
        };
        self.render(&self.p.index_show[index], s, &mut cx)
    }

    fn display(&self, v: u8, ty: &Ty) -> R<String> {
        let v = usize::from(v);
        Ok(match ty {
            Ty::Bool => if v != 0 { "true" } else { "false" }.to_string(),
            Ty::Enum(e) => self.sk.enums[*e].shown[v].clone(),
            Ty::Phase(p) => self.sk.phases[*p].values[v].clone(),
            Ty::Hole(h) => self.sk.holes[*h].options[v].clone(),
            Ty::Idx(i) => self.show_index(*i, v, &[])?,
            Ty::Set(i) => {
                let mut names = Vec::new();
                for x in (0..self.sizes[*i]).filter(|x| (v >> x) & 1 == 1) {
                    names.push(self.show_index(*i, x, &[])?);
                }
                format!("{{{}}}", names.join(", "))
            }
            _ => return Err("this value is not displayed".into()),
        })
    }

    fn run_title(&self, run: usize, x: usize, s: &[u8]) -> R<String> {
        let r = &self.p.runs[run];
        let mut cx = Cx {
            this: r.per.map(|_| x),
            ..Cx::default()
        };
        self.render(&r.title, s, &mut cx)
    }

    fn actor(&self, a: &ActorAt, s: &[u8], cx: &mut Cx) -> R<String> {
        match a {
            ActorAt::Actor(k, arg) => {
                let this = match arg {
                    Some(e) => Some(usize::from(self.eval(e, s, cx)?)),
                    None => None,
                };
                let mut acx = Cx {
                    this,
                    ..Cx::default()
                };
                self.render(&self.p.actor_titles[*k], s, &mut acx)
            }
            ActorAt::Run(ra) => {
                let (x, _) = self.run_slot(ra, s, cx)?;
                self.run_title(ra.run, x, s)
            }
        }
    }

    // ------------------------------------------------------------ successors

    fn blocked(&self, run: usize, x: usize, pos: u8, s: &[u8]) -> R<bool> {
        for (h, on) in self.p.hypotheses.iter().zip(&self.cfg.hypotheses) {
            if !on {
                continue;
            }
            let Rule::Blocks {
                run: r,
                steps,
                cond,
            } = &h.rule;
            if *r != run || steps.as_ref().is_some_and(|v| !v.contains(&pos)) {
                continue;
            }
            let mut cx = Cx {
                this: self.p.runs[run].per.map(|_| x),
                ..Cx::default()
            };
            let v = self.eval(cond, s, &mut cx);
            if v.map_err(|e| format!("hypothesis {}: {e}", h.key))? != 0 {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The step a run instance takes from `s`, if it is running and not held back.
    fn run_step(&self, run: usize, x: usize, s: &[u8]) -> R<Option<Succ>> {
        let r = &self.p.runs[run];
        let slot = r.slot(x);
        let pos = s[slot];
        if pos == 0 || self.blocked(run, x, pos, s)? {
            return Ok(None);
        }
        let Item::Step { kind, body, .. } = &r.items[usize::from(pos) - 1] else {
            return Err(format!("run '{}' stands on an end_if", r.name));
        };
        let key = self.key(*kind).to_string();
        let at = |e: String| format!("step {key}: {e}");
        let mut t = s.to_vec();
        let mut cx = Cx::of_run(run, x, r.per.is_some(), body.lets);
        self.stepping.set(Some((run, x)));
        let (label, seen) = self.body(body, &mut t, &mut cx).map_err(at)?;
        // A step that stopped or restarted its own run leaves it where it put it.
        if self.stepping.take().is_some() {
            match self.next_pos(run, x, usize::from(pos), &t).map_err(at)? {
                Some(next) => t[slot] = next,
                None => self.end_run(run, x, &mut t).map_err(at)?,
            }
        }
        self.renumber(&mut t);
        Ok(Some(Succ {
            label,
            next: t.into_boxed_slice(),
            steady: r.steady,
            key: key.clone(),
            actor: self.run_title(run, x, s).map_err(at)?,
            seen,
        }))
    }

    fn take_action(
        &self,
        a: &Action,
        x: Option<usize>,
        fault: Option<&Fault>,
        s: &[u8],
    ) -> R<Succ> {
        let kind = fault.map_or(a.kind, |f| f.kind);
        let key = self.key(kind).to_string();
        let at = |e: String| format!("step {key}: {e}");
        let mut t = s.to_vec();
        let mut cx = Cx {
            lets: vec![0; a.body.lets],
            env: x.map(|x| vec![x as u8]).unwrap_or_default(),
            ..Cx::default()
        };
        let actor = self.actor(&a.actor, s, &mut cx).map_err(at)?;
        let (label, seen) = self.body(&a.body, &mut t, &mut cx).map_err(at)?;
        if let Some(f) = fault {
            t[f.slot] += 1;
        }
        self.renumber(&mut t);
        Ok(Succ {
            label,
            next: t.into_boxed_slice(),
            steady: fault.is_none() && a.steady,
            key,
            actor,
            seen,
        })
    }

    fn guard(&self, a: &Action, x: Option<usize>, s: &[u8]) -> R<bool> {
        let mut cx = Cx {
            env: x.map(|x| vec![x as u8]).unwrap_or_default(),
            ..Cx::default()
        };
        let v = self.eval(&a.guard, s, &mut cx);
        Ok(v.map_err(|e| format!("step {}: {e}", self.key(a.kind)))? != 0)
    }

    /// For `lowest`: the lowest index whose guard holds, after checking that every other
    /// such index is interchangeable with it.
    fn lowest(&self, a: &Action, index: usize, s: &[u8]) -> R<Option<usize>> {
        let mut eligible = Vec::new();
        for x in 0..self.sizes[index] {
            if self.guard(a, Some(x), s)? {
                eligible.push(x);
            }
        }
        let Some(&low) = eligible.first() else {
            return Ok(None);
        };
        for &y in &eligible[1..] {
            let same_slots = self.by_pos[index][low]
                .iter()
                .zip(&self.by_pos[index][y])
                .all(|(&a, &b)| s[a] == s[b]);
            let same_sets = self.p.set_of.iter().enumerate().all(|(k, i)| {
                *i != Some(index) || !self.active(k) || (s[k] >> low) & 1 == (s[k] >> y) & 1
            });
            if !same_slots || !same_sets {
                return Err(format!(
                    "step {}: lowest picks {} but {} is not interchangeable with it",
                    self.key(a.kind),
                    self.show_index(index, low, s)?,
                    self.show_index(index, y, s)?
                ));
            }
        }
        Ok(Some(low))
    }

    fn present(&self, a: &Action) -> bool {
        match &a.actor {
            ActorAt::Actor(k, _) => !self.sk.actors[*k].optional || self.cfg.actors.contains(k),
            ActorAt::Run(_) => true,
        }
    }

    /// The successors of one action at index `x` (or without index).
    fn action_at(
        &self,
        a: &Action,
        x: Option<usize>,
        low: Option<Option<usize>>,
        fault: Option<&Fault>,
        s: &[u8],
        out: &mut Vec<Succ>,
    ) -> R<()> {
        if let Some(low) = low
            && low != x
        {
            return Ok(());
        }
        if self.guard(a, x, s)? {
            out.push(self.take_action(a, x, fault, s)?);
        }
        Ok(())
    }

    fn items(
        &self,
        items: &[ActionItem],
        fault: Option<&Fault>,
        s: &[u8],
        out: &mut Vec<Succ>,
    ) -> R<()> {
        for item in items {
            match item {
                ActionItem::One(a) => {
                    if !self.present(a) {
                        continue;
                    }
                    match a.index {
                        Some(i) => {
                            let low = if a.lowest {
                                Some(self.lowest(a, i, s)?)
                            } else {
                                None
                            };
                            for x in 0..self.sizes[i] {
                                self.action_at(a, Some(x), low, fault, s, out)?;
                            }
                        }
                        None => self.action_at(a, None, None, fault, s, out)?,
                    }
                }
                ActionItem::Group { index, actions } => {
                    let mut lows = Vec::new();
                    for a in actions {
                        lows.push(if a.lowest && self.present(a) {
                            Some(self.lowest(a, *index, s)?)
                        } else {
                            None
                        });
                    }
                    for x in 0..self.sizes[*index] {
                        for (a, low) in actions.iter().zip(&lows) {
                            if self.present(a) {
                                self.action_at(a, Some(x), *low, fault, s, out)?;
                            }
                        }
                    }
                }
                ActionItem::Spawn { run, guard } => {
                    let slot = self.p.runs[*run].slot(0);
                    let name = &self.p.runs[*run].name;
                    let at = |e: String| format!("spawn {name}: {e}");
                    if s[slot] != 0 || self.eval(guard, s, &mut Cx::default()).map_err(at)? == 0 {
                        continue;
                    }
                    let mut t = s.to_vec();
                    self.start_run(*run, 0, &mut t).map_err(at)?;
                    if let Some(step) = self.run_step(*run, 0, &t)? {
                        out.push(step);
                    }
                }
            }
        }
        Ok(())
    }

    fn successors(&self, s: &[u8]) -> R<Vec<Succ>> {
        let mut out = Vec::new();
        // 1. Runs in progress: per index set, per index, per run; then the unique runs.
        for (i, &n) in self.sizes.iter().enumerate() {
            for x in 0..n {
                for (k, r) in self.p.runs.iter().enumerate() {
                    if r.per == Some(i)
                        && let Some(step) = self.run_step(k, x, s)?
                    {
                        out.push(step);
                    }
                }
            }
        }
        for (k, r) in self.p.runs.iter().enumerate() {
            if r.per.is_none()
                && let Some(step) = self.run_step(k, 0, s)?
            {
                out.push(step);
            }
        }
        // 2. Actions, 3. faults while their budget lasts.
        self.items(&self.p.actions, None, s, &mut out)?;
        for (k, f) in self.p.faults.iter().enumerate() {
            if self.cfg.faults.contains(&k) && s[f.slot] < f.budget {
                self.items(&f.actions, Some(f), s, &mut out)?;
            }
        }
        Ok(out)
    }

    fn describe(&self, s: &[u8]) -> R<String> {
        self.render(&self.p.describe, s, &mut Cx::default())
    }
}

/// How many permutations of the symmetric indices a run may try per state.
const MAX_PERMUTATIONS: usize = 40_320;

/// The permutations of each symmetric index, all indices together.
fn permutation_count(sk: &Sketch, params: &[usize]) -> usize {
    sk.indexes
        .iter()
        .filter(|i| i.symmetric)
        .flat_map(|i| 1..=params[i.param])
        .fold(1, usize::saturating_mul)
}

/// The permutations of `0..n`, the identity first.
fn permutations(n: usize) -> Vec<Vec<usize>> {
    let mut out = vec![Vec::new()];
    for _ in 0..n {
        out = out
            .into_iter()
            .flat_map(|p: Vec<usize>| {
                (0..n)
                    .filter(|j| !p.contains(j))
                    .map(|j| [&p[..], &[j]].concat())
                    .collect::<Vec<_>>()
            })
            .collect();
    }
    out
}

/// One permutation of each symmetric index, as a map between states.
struct Renaming {
    /// Per slot, the slot its value comes from.
    from: Vec<usize>,
    /// Per slot that holds a set of a renamed index: each mask's renamed mask.
    masks: Vec<Option<Rc<[u8]>>>,
}

impl Renaming {
    fn at(&self, s: &[u8], slot: usize) -> u8 {
        let v = s[self.from[slot]];
        match &self.masks[slot] {
            Some(m) => m[usize::from(v)],
            None => v,
        }
    }
}

/// Every renaming but the identity: the product of the permutations of the symmetric
/// indices. Position `p[j]` moves to position `j`, in the slots and in the stored sets.
/// Positions past the parameter's value stay where they are.
fn renamings(ev: &Ev) -> Vec<Renaming> {
    let slots = ev.p.slots;
    let mut out = vec![Renaming {
        from: (0..slots).collect(),
        masks: vec![None; slots],
    }];
    for (i, index) in ev.sk.indexes.iter().enumerate() {
        if !index.symmetric {
            continue;
        }
        let n = ev.sizes[i];
        let perms = permutations(n);
        out = out
            .iter()
            .flat_map(|r| perms.iter().map(move |p| (r, p)))
            .map(|(r, p)| {
                let mut from = r.from.clone();
                for (j, &pj) in p.iter().enumerate() {
                    for (&to, &of) in ev.by_pos[i][j].iter().zip(&ev.by_pos[i][pj]) {
                        from[to] = of;
                    }
                }
                let table: Rc<[u8]> = (0..1usize << n)
                    .map(|m| {
                        let bits = p.iter().enumerate().filter(|&(_, &pj)| m >> pj & 1 == 1);
                        bits.fold(0, |b, (j, _)| b | 1 << j)
                    })
                    .collect();
                let mut masks = r.masks.clone();
                for (k, of) in ev.p.set_of.iter().enumerate() {
                    if *of == Some(i) {
                        masks[k] = Some(table.clone());
                    }
                }
                Renaming { from, masks }
            })
            .collect();
    }
    out.remove(0);
    out
}

/// A sketch file run as a transition system, for one design and configuration. The
/// explorer sees one state per class of the symmetric indices.
pub struct Instance<'a> {
    ev: Ev<'a>,
    renamings: Vec<Renaming>,
    /// Each label seen, with its steadiness and the key that first produced it.
    labels: RefCell<HashMap<String, (bool, String)>>,
    /// The first run-time error; once set, no more successors are produced.
    error: RefCell<Option<String>>,
}

pub fn instance<'a>(sk: &'a Sketch, d: &'a Design, cfg: &'a RunConfig) -> Instance<'a> {
    let ev = Ev::new(sk, d, cfg);
    Instance {
        renamings: renamings(&ev),
        ev,
        labels: RefCell::new(HashMap::new()),
        error: RefCell::new(None),
    }
}

impl Instance<'_> {
    /// The successors of `s`, in the order of docs/sketch-format.md section 6.
    pub fn successors(&self, s: &[u8]) -> R<Vec<Succ>> {
        let out = self.ev.successors(s)?;
        let mut labels = self.labels.borrow_mut();
        for x in &out {
            match labels.get(&x.label) {
                Some((steady, key)) if *steady != x.steady => {
                    let (a, b) = if *steady {
                        (key.as_str(), x.key.as_str())
                    } else {
                        (x.key.as_str(), key.as_str())
                    };
                    return Err(format!(
                        "the label '{}' is given by {a} (steady) and by {b} (not steady): steps whose labels read the same must have the same steady value",
                        x.label
                    ));
                }
                Some(_) => {}
                None => {
                    labels.insert(x.label.clone(), (x.steady, x.key.clone()));
                }
            }
        }
        Ok(out)
    }

    /// The initial state, with every index in its place.
    pub fn concrete_initial(&self) -> R<Box<[u8]>> {
        self.ev.initial()
    }

    /// The representative of the class of `s`: the least, in byte order, of the states
    /// that a permutation of each symmetric index gives.
    pub fn canonical(&self, s: &[u8]) -> Box<[u8]> {
        let mut best: Box<[u8]> = s.into();
        for r in &self.renamings {
            // The first slot that differs decides.
            let less = (0..s.len())
                .map(|k| r.at(s, k).cmp(&best[k]))
                .find(|o| o.is_ne())
                .is_some_and(Ordering::is_lt);
            if less {
                for (k, b) in best.iter_mut().enumerate() {
                    *b = r.at(s, k);
                }
            }
        }
        best
    }

    /// The first run-time error met while exploring, if any.
    pub fn error(&self) -> Option<String> {
        self.error.borrow().clone()
    }

    pub fn describe(&self, s: &[u8]) -> R<String> {
        self.ev.describe(s)
    }
}

impl System for Instance<'_> {
    type State = Box<[u8]>;
    type Label = String;

    fn initial(&self) -> Box<[u8]> {
        match self.ev.initial() {
            Ok(s) => self.canonical(&s),
            Err(e) => {
                self.error.borrow_mut().get_or_insert(e);
                vec![0; self.ev.p.slots].into_boxed_slice()
            }
        }
    }

    fn successors(&self, s: &Box<[u8]>, out: &mut Vec<explore::Step<Box<[u8]>, String>>) {
        if self.error.borrow().is_some() {
            return;
        }
        match Instance::successors(self, s) {
            Ok(v) => out.extend(v.into_iter().map(|x| explore::Step {
                label: x.label,
                fair: x.steady,
                next: self.canonical(&x.next),
            })),
            Err(e) => *self.error.borrow_mut() = Some(e),
        }
    }
}

/// The runs that take no step once started, each with the first design where it happens, at
/// the default parameters.
pub(crate) fn runs_without_a_step(sk: &Sketch) -> Vec<(usize, Design)> {
    let cfg = RunConfig {
        params: sk.params.iter().map(|p| p.default).collect(),
        faults: Vec::new(),
        actors: Vec::new(),
        hypotheses: vec![false; sk.program.hypotheses.len()],
        max_states: sk.max_states,
    };
    let empty = vec![0; sk.program.slots];
    let no_step = |run: usize, d: &Design| {
        let ev = Ev::new(sk, d, &cfg);
        // On its initial locals no index differs from another. An error is met again, and
        // reported, when the run starts.
        matches!(ev.first(run, 0, &empty), Ok(None))
    };
    (0..sk.program.runs.len())
        .filter_map(|run| {
            let mut designs = sk.designs.iter();
            designs.find(|d| no_step(run, d)).map(|d| (run, d.clone()))
        })
        .collect()
}

/// The description of a state, as `describe` renders it.
pub fn describe(sk: &Sketch, d: &Design, cfg: &RunConfig, state: &[u8]) -> R<String> {
    Ev::new(sk, d, cfg).describe(state)
}

// ---------------------------------------------------------------- checking properties

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Verdict {
    Holds,
    Fails,
    /// The state budget ran out first.
    Inconclusive,
}

#[derive(Clone, Debug, Serialize)]
pub struct Step {
    pub action: String,
    pub state: String,
    /// Who takes it.
    pub actor: String,
    /// Its kind (the step's key).
    pub kind: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Counterexample {
    /// From the initial state to a state that is wrong.
    pub prefix: Vec<Step>,
    /// For `converge`: steady steps that come back to that state; empty when no steady
    /// step is left there.
    pub cycle: Vec<Step>,
}

/// One property checked on one design. Its JSON has the keys of the native `Check` for
/// presence: the optional actors' flags, the hypotheses and the parameters are flattened.
#[derive(Clone, Debug, Serialize)]
pub struct FileCheck {
    pub design: String,
    pub prop: String,
    pub faults: Vec<String>,
    #[serde(flatten)]
    pub flags: BTreeMap<String, bool>,
    #[serde(flatten)]
    pub hypotheses: BTreeMap<String, bool>,
    #[serde(flatten)]
    pub params: BTreeMap<String, usize>,
    pub verdict: Verdict,
    pub states: usize,
    pub counterexample: Option<Counterexample>,
}

/// Rebuilds a path of the graph as steps: from `at`, each step takes the first successor
/// in the next state's class with the steadiness of the edge taken: index names stay
/// consistent along the path, and a cycle of steady steps shows steady steps.
fn replay(
    inst: &Instance,
    g: &Graph<Box<[u8]>, String>,
    mut at: Box<[u8]>,
    path: &[(u32, u32)],
) -> R<(Vec<Step>, Box<[u8]>)> {
    let mut steps = Vec::new();
    for &(l, t) in path {
        let want = &g.states[t as usize];
        let x = inst
            .successors(&at)?
            .into_iter()
            .find(|x| x.steady == g.fair[l as usize] && &inst.canonical(&x.next) == want)
            .ok_or("a step of the path has no successor")?;
        steps.push(Step {
            action: x.label,
            state: inst.describe(&x.next)?,
            actor: x.actor,
            kind: x.key,
            sources: Vec::new(),
        });
        at = x.next;
    }
    Ok((steps, at))
}

/// The property of that name.
pub(crate) fn property<'a>(sk: &'a Sketch, prop: &str) -> R<&'a Property> {
    let mut all = sk.program.properties.iter();
    all.find(|x| x.name == prop)
        .ok_or_else(|| format!("unknown property '{prop}': {}", sk.properties().join(", ")))
}

/// Checks one property of the sketch on design `d`.
pub fn check(sk: &Sketch, d: &Design, cfg: &RunConfig, prop: &str) -> R<FileCheck> {
    let property = property(sk, prop)?;
    let inst = instance(sk, d, cfg);
    let g = explore::explore_system(&inst, cfg.max_states, &|_| false);
    if let Some(e) = inst.error() {
        return Err(e);
    }
    let holds = |s: &[u8], e: &CExpr| -> R<bool> {
        let v = inst.ev.eval(e, s, &mut Cx::default());
        Ok(v.map_err(|e| format!("property {prop}: {e}"))? != 0)
    };
    let mut wrong = None;
    let mut ends = None;
    match &property.kind {
        PropKind::Always(e) => {
            for (k, s) in g.states.iter().enumerate() {
                if !holds(s, e)? {
                    wrong = Some(k as u32);
                    break;
                }
            }
        }
        PropKind::Converge { holds: e, .. } => {
            // A component is known to be bottom only if none of its states lost a
            // successor at the state budget.
            let b = bottom_components(&g);
            for (k, s) in g.states.iter().enumerate() {
                if b.ends_in(k as u32) && !holds(s, e)? {
                    wrong = Some(k as u32);
                    break;
                }
            }
            ends = Some(b);
        }
    }
    let counterexample = match wrong {
        Some(s) => Some(counterexample(&inst, &g, ends.as_ref(), s)?),
        None => None,
    };
    let verdict = match (wrong, g.complete) {
        (Some(_), _) => Verdict::Fails,
        (None, false) => Verdict::Inconclusive,
        (None, true) => Verdict::Holds,
    };
    let states = g.states.len();
    Ok(file_check(
        sk,
        d,
        cfg,
        prop,
        (verdict, states),
        counterexample,
    ))
}

/// The shortest path to state `s`, then the steady steps that come back to it when the
/// property is about the ends.
fn counterexample(
    inst: &Instance,
    g: &Graph<Box<[u8]>, String>,
    ends: Option<&Bottoms>,
    s: u32,
) -> R<Counterexample> {
    let (prefix, at) = replay(inst, g, inst.concrete_initial()?, &g.path_to(s))?;
    let cycle = match ends {
        Some(b) => replay(inst, g, at, &fair_cycle_in(g, b, s))?.0,
        None => Vec::new(),
    };
    Ok(Counterexample { prefix, cycle })
}

/// One kind of wrong end: what the property's `ends_by` is worth there, and the shortest
/// counterexample of that kind.
#[derive(Clone, Debug)]
pub struct WrongEnd {
    pub values: Vec<(String, String)>,
    pub check: FileCheck,
}

impl WrongEnd {
    /// `wrong end: row online, expected offline`.
    pub fn line(&self) -> String {
        let of = |(name, value): &(String, String)| format!("{name} {value}");
        let values: Vec<String> = self.values.iter().map(of).collect();
        if values.is_empty() {
            return "wrong end".into();
        }
        format!("wrong end: {}", values.join(", "))
    }
}

/// For a `converge` property, one counterexample per kind of wrong end, the shortest of
/// each. `check` gives the shortest of all: a design that removes it can leave a wrong end
/// of another kind, which only this shows. Empty when no end is wrong, or for `always`.
pub fn wrong_ends(sk: &Sketch, d: &Design, cfg: &RunConfig, prop: &str) -> R<Vec<WrongEnd>> {
    let PropKind::Converge { holds, ends_by } = &property(sk, prop)?.kind else {
        return Ok(Vec::new());
    };
    let inst = instance(sk, d, cfg);
    let g = explore::explore_system(&inst, cfg.max_states, &|_| false);
    if let Some(e) = inst.error() {
        return Err(e);
    }
    let ends = bottom_components(&g);
    let mut out: Vec<WrongEnd> = Vec::new();
    for (k, s) in g.states.iter().enumerate() {
        let k = k as u32;
        let of_property = |e| format!("property {prop}: {e}");
        let eval = |e: &CExpr| inst.ev.eval(e, s, &mut Cx::default());
        if !ends.ends_in(k) || eval(holds).map_err(of_property)? != 0 {
            continue;
        }
        let value = |(name, e, ty): &(String, CExpr, Ty)| {
            let v = eval(e).and_then(|v| inst.ev.display(v, ty));
            v.map(|v| (name.clone(), v)).map_err(of_property)
        };
        let values = ends_by.iter().map(value).collect::<R<Vec<_>>>()?;
        if out.iter().any(|w| w.values == values) {
            continue;
        }
        let c = counterexample(&inst, &g, Some(&ends), k)?;
        let found = (Verdict::Fails, g.states.len());
        let check = file_check(sk, d, cfg, prop, found, Some(c));
        out.push(WrongEnd { values, check });
    }
    Ok(out)
}

/// A check's result, with what it ran with.
fn file_check(
    sk: &Sketch,
    d: &Design,
    cfg: &RunConfig,
    prop: &str,
    (verdict, states): (Verdict, usize),
    counterexample: Option<Counterexample>,
) -> FileCheck {
    FileCheck {
        design: sk.code(d),
        prop: prop.to_string(),
        faults: cfg
            .faults
            .iter()
            .map(|&k| sk.faults[k].name.clone())
            .collect(),
        flags: sk
            .actors
            .iter()
            .enumerate()
            .filter_map(|(k, a)| {
                a.flag
                    .as_ref()
                    .map(|f| (f.clone(), cfg.actors.contains(&k)))
            })
            .collect(),
        hypotheses: hypothesis_values(sk, &cfg.hypotheses),
        params: sk
            .params
            .iter()
            .zip(&cfg.params)
            .map(|(x, &v)| (x.name.clone(), v))
            .collect(),
        verdict,
        states,
        counterexample,
    }
}

/// The values of the hypotheses, by key.
pub(crate) fn hypothesis_values(sk: &Sketch, on: &[bool]) -> BTreeMap<String, bool> {
    let keys = sk.hypotheses().into_iter().map(str::to_string);
    keys.zip(on.iter().copied()).collect()
}

/// The properties to check for a configuration: those whose optional actors are present,
/// in declaration order.
pub fn properties_for(sk: &Sketch, cfg: &RunConfig) -> Vec<String> {
    sk.program
        .properties
        .iter()
        .filter(|x| x.needs.iter().all(|a| cfg.actors.contains(a)))
        .map(|x| x.name.clone())
        .collect()
}

/// The size of a run, from the report's `size`.
pub(crate) fn size_text(sk: &Sketch, params: &BTreeMap<String, usize>) -> String {
    let mut size = String::new();
    for piece in &sk.program.report_size.0 {
        match piece {
            CPiece::Text(x) => size.push_str(x),
            CPiece::Param(k) => {
                let v = params.get(&sk.params[*k].name).copied();
                size.push_str(&v.unwrap_or_default().to_string());
            }
            _ => {}
        }
    }
    size
}

pub(crate) fn verdict_name(v: Verdict) -> &'static str {
    match v {
        Verdict::Holds => "holds",
        Verdict::Fails => "FAILS",
        Verdict::Inconclusive => "inconclusive",
    }
}

fn converges(sk: &Sketch, prop: &str) -> bool {
    let mut properties = sk.program.properties.iter();
    properties.any(|x| x.name == prop && matches!(x.kind, PropKind::Converge { .. }))
}

/// A check as text: the native `render_check`, with the case's words from `report` and
/// the optional actors' `phrase`.
pub fn render_check(sk: &Sketch, c: &FileCheck) -> String {
    let faults = if c.faults.is_empty() {
        "none".to_string()
    } else {
        c.faults.join("+")
    };
    let phrases: String = sk
        .actors
        .iter()
        .filter(|a| {
            a.flag
                .as_ref()
                .is_some_and(|f| c.flags.get(f) == Some(&true))
        })
        .map(|a| a.phrase.as_str())
        .collect();
    let keys = sk.hypotheses();
    let on = |k: &&str| c.hypotheses.get(*k) == Some(&true);
    let assumed: Vec<bool> = keys.iter().map(on).collect();
    let hyps: String = strongest(sk, &assumed)
        .into_iter()
        .map(|k| format!(", {}", keys[k]))
        .collect();
    let size = size_text(sk, &c.params);
    let verdict = verdict_name(c.verdict);
    let mut out = format!(
        "{} {} with faults {faults}{phrases}{hyps} ({size}, {} states): {verdict}\n",
        design_name(&c.design),
        c.prop,
        c.states
    );
    let converge = converges(sk, &c.prop);
    let stays = &sk.report.stays_wrong;
    if let Some(cx) = &c.counterexample {
        for s in &cx.prefix {
            let _ = writeln!(out, "    - {}\n        [{}]", s.action, s.state);
            cited(&mut out, s);
        }
        if converge {
            if cx.cycle.is_empty() {
                let _ = writeln!(out, "    then no steady step is left: {stays}");
            } else {
                let _ = writeln!(out, "    then these steady steps repeat, and {stays}:");
                for s in &cx.cycle {
                    let _ = writeln!(out, "    ~ {}\n        [{}]", s.action, s.state);
                    cited(&mut out, s);
                }
            }
        }
    }
    out
}

fn cited(out: &mut String, s: &Step) {
    if !s.sources.is_empty() {
        let _ = writeln!(out, "        source: {}", s.sources.join(", "));
    }
}

// ---------------------------------------------------------------- the matrix

/// Every design against every scenario of the file. Its JSON has the keys of the native
/// `Matrix` for presence.
#[derive(Clone, Debug, Serialize)]
pub struct FileMatrix {
    #[serde(flatten)]
    pub params: BTreeMap<String, usize>,
    #[serde(flatten)]
    pub hypotheses: BTreeMap<String, bool>,
    /// For each scenario in file order, each design in order.
    pub checks: Vec<FileCheck>,
    /// Per `converge` scenario, in file order: its faults and the designs that hold with no
    /// smaller design holding.
    pub minimal: Vec<(Vec<String>, Vec<String>)>,
}

/// Runs the matrix with the parameters, hypotheses and budget of `base`; each scenario
/// gives its faults and its optional actors.
pub fn matrix(sk: &Sketch, base: &RunConfig) -> R<FileMatrix> {
    if sk.scenarios.is_empty() {
        return Err("the file has no scenario to run".into());
    }
    let designs = sk.designs();
    let mut checks: Vec<FileCheck> = Vec::new();
    let mut minimal = Vec::new();
    for sc in &sk.scenarios {
        let cfg = RunConfig {
            faults: (0..sk.faults.len())
                .filter(|&k| sc.faults.contains(&sk.faults[k].name))
                .collect(),
            actors: (0..sk.actors.len())
                .filter(|&k| sc.actors.contains(&sk.actors[k].name))
                .collect(),
            ..base.clone()
        };
        let first = checks.len();
        for d in &designs {
            let c = check(sk, d, &cfg, &sc.property);
            checks.push(c.map_err(|e| format!("{} {}: {e}", sk.code(d), sc.name))?);
        }
        if converges(sk, &sc.property) {
            let holding: Vec<&Design> = designs
                .iter()
                .zip(&checks[first..])
                .filter(|(_, c)| c.verdict == Verdict::Holds)
                .map(|(d, _)| d)
                .collect();
            let least = holding
                .iter()
                .filter(|d| !holding.iter().any(|e| e != *d && sk.within(e, d)))
                .map(|d| sk.code(d))
                .collect();
            minimal.push((checks[first].faults.clone(), least));
        }
    }
    Ok(FileMatrix {
        params: checks[0].params.clone(),
        hypotheses: checks[0].hypotheses.clone(),
        checks,
        minimal,
    })
}

/// The verdicts as a table: a row per design, a column per scenario. `cells` has, for each
/// scenario in file order, each design in order.
pub(crate) fn table(sk: &Sketch, cells: &[&str]) -> String {
    let mut out = String::new();
    // The native widths, wider when a name does not fit.
    let codes: Vec<String> = sk.designs().iter().map(|d| sk.code(d)).collect();
    let width = |least: usize, names: &mut dyn Iterator<Item = &String>| {
        names.map(|n| n.chars().count() + 2).fold(least, usize::max)
    };
    let left = width(30, &mut codes.iter());
    let cell = width(18, &mut sk.scenarios.iter().map(|s| &s.name));
    let mut row = |first: &str, cells: Vec<&str>| {
        let _ = write!(out, "{first:<left$}");
        for (k, c) in cells.iter().enumerate() {
            if k + 1 < cells.len() {
                let _ = write!(out, "{c:<cell$}");
            } else {
                let _ = writeln!(out, "{c}");
            }
        }
    };
    row(
        "design",
        sk.scenarios.iter().map(|s| s.name.as_str()).collect(),
    );
    for (k, code) in codes.iter().enumerate() {
        let of_design = cells.iter().skip(k).step_by(codes.len());
        row(design_name(code), of_design.copied().collect());
    }
    out
}

/// The matrix as text: the native `render_matrix`, with the case's words from `report`.
pub fn render_matrix(sk: &Sketch, m: &FileMatrix) -> String {
    let hyps = |on: bool, word: &str| -> Vec<String> {
        sk.hypotheses()
            .into_iter()
            .filter(|k| m.hypotheses.get(*k) == Some(&on))
            .map(|k| format!("{k} {word}"))
            .collect()
    };
    let hyps = [hyps(true, "assumed"), hyps(false, "withdrawn")].concat();
    let mut head = vec![sk.report.title.clone(), size_text(sk, &m.params)];
    if !hyps.is_empty() {
        head.push(hyps.join(", "));
    }
    let mut out = format!("{}. {}\n\n", head.join(", "), sk.report.columns);
    let verdicts: Vec<&str> = m.checks.iter().map(|c| verdict_name(c.verdict)).collect();
    out.push_str(&table(sk, &verdicts));

    out.push_str("\nMinimal designs that converge, per fault set:\n");
    let or_none = |names: &[String], sep: &str| {
        if names.is_empty() {
            "none".to_string()
        } else {
            names.join(sep)
        }
    };
    let of_minimal = sk.scenarios.iter().filter(|s| converges(sk, &s.property));
    for ((faults, least), sc) in m.minimal.iter().zip(of_minimal) {
        // The faults alone name a line, unless another scenario has the same ones.
        let same = m.minimal.iter().filter(|(f, _)| f == faults).count();
        let of = if same > 1 {
            format!(" ({})", sc.name)
        } else {
            String::new()
        };
        let least: Vec<String> = least.iter().map(|c| design_name(c).to_string()).collect();
        let faults = or_none(faults, "+");
        let _ = writeln!(out, "  {faults}{of}: {}", or_none(&least, ", "));
    }

    out.push_str(
        "\nCounterexamples (each failing design and property, at its first fault set):\n\n",
    );
    let mut shown: Vec<(&str, &str)> = Vec::new();
    for c in &m.checks {
        let what = (c.design.as_str(), c.prop.as_str());
        if c.verdict == Verdict::Fails && !shown.contains(&what) {
            shown.push(what);
            out.push_str(&render_check(sk, c));
            out.push('\n');
        }
    }
    out
}
