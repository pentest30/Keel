//! Which hypotheses apply to a design: those written in a part of it that can act, once its
//! parameters are known. A list made by hand would have to name each primitive.
//!
//! - An element whose guard can never hold does not act. A variable that no element of the
//!   design writes keeps its first value.
//! - A refusal counts for a program, and for another element that says what it does with an
//!   error.
//! - What a false parameter guards does not count. An alternative to a true one does: in
//!   `careless || !errors_propagate`, the hypothesis is about this step too.
//! - A fact, kept for the properties, is written by what acts. There, a hypothesis counts only
//!   when it can change the condition: the alternative to a true parameter does not.
//!
//! The answer does not depend on which hypotheses the problem assumes, nor on the losses it
//! leaves out.

use super::Setup;
use crate::sketch_file::ir::{Cmp as Order, *};
use crate::sketch_file::library::{
    AUTHORITY, Compiled, Element, Operation, Outcome, Place, Reaction, Then,
};
use std::collections::{BTreeMap, BTreeSet};

/// An element of the design, and its parameters.
pub(super) type Used<'a> = (&'a Element, BTreeMap<String, bool>);

/// The value of an expression when it is the same in every state, and the hypotheses read to
/// compute it.
struct Read {
    value: Option<u8>,
    of: BTreeSet<usize>,
}

impl Read {
    fn known(v: u8) -> Read {
        Read {
            value: Some(v),
            of: BTreeSet::new(),
        }
    }

    /// Whether a condition can hold.
    fn can_hold(&self) -> bool {
        self.value != Some(0)
    }
}

struct Reader<'a> {
    c: &'a Compiled,
    /// Per hole: its value, `None` for a hypothesis.
    holes: Vec<Option<u8>>,
    /// Per variable: an element that can act writes it.
    written: Vec<bool>,
    lets: Vec<Read>,
    /// The hypotheses read by what can act.
    of: BTreeSet<usize>,
    /// A fact is being written: a condition whose value is known reads nothing.
    fact: bool,
    more: bool,
    /// The store of the authority, when the design gives one.
    authority: Option<usize>,
}

pub(super) fn hypotheses(
    c: &Compiled,
    setup: &Setup,
    authority: Option<usize>,
    steps: &[Used],
    workers: &[Used],
    consumer: &[Used],
) -> (BTreeSet<String>, Vec<bool>) {
    let mut holes = vec![Some(0); c.sk.holes.len()];
    for (n, h) in &c.settings {
        holes[*h] = setup.settings.get(n).map(|&v| u8::from(v));
    }
    for (_, h) in &c.hypotheses {
        holes[*h] = None;
    }
    let engine = |p: &Place| *p == Place::Engine;
    let mut r = Reader {
        c,
        holes,
        written: c.places.iter().map(engine).collect(),
        lets: Vec::new(),
        of: BTreeSet::new(),
        fact: false,
        more: true,
        authority,
    };
    let none = BTreeMap::new();
    let mut acts = vec![false; c.environment.len()];
    // What acts writes, and what is written lets other elements act.
    while std::mem::take(&mut r.more) {
        for (e, params) in steps {
            r.element(e, params, true);
        }
        for (e, params) in workers.iter().chain(consumer) {
            r.element(e, params, false);
        }
        for e in &c.client {
            r.element(e, &none, false);
        }
        for (k, e) in c.environment.iter().enumerate() {
            acts[k] |= r.element(e, &none, false);
        }
    }
    let name = |(n, h): &(String, usize)| r.of.contains(h).then(|| n.clone());
    (c.hypotheses.iter().filter_map(name).collect(), acts)
}

impl<'a> Reader<'a> {
    /// Returns whether the element can act.
    fn element(&mut self, e: &Element, params: &BTreeMap<String, bool>, program: bool) -> bool {
        for (n, h) in &e.params {
            self.holes[*h] = Some(u8::from(params.get(n).copied().unwrap_or(false)));
        }
        self.lets.clear();
        self.lets.resize_with(e.slots, || Read::known(0));
        for (k, x) in &e.lets {
            self.lets[*k] = self.expr(x);
        }
        let Some(guard) = self.condition(&e.guard) else {
            return false;
        };
        self.of.extend(guard);
        for case in &e.cases {
            let when = case.when.as_ref().map(|w| self.expr(w));
            if when.as_ref().is_some_and(|w| !w.can_hold()) {
                continue;
            }
            // The cases after one that always holds are never tried.
            let last = when.as_ref().is_none_or(|w| w.value.is_some());
            self.of.extend(when.into_iter().flat_map(|w| w.of));
            for o in &case.outcomes {
                if let Some(of) = self.condition(&o.when) {
                    self.of.extend(of);
                    self.outcome(o, program);
                }
            }
            if last {
                break;
            }
        }
        true
    }

    fn outcome(&mut self, o: &Outcome, program: bool) {
        self.stmts(&o.act);
        let mut wrote = false;
        for x in &o.operations {
            wrote = self.operation(x);
        }
        let Some(first) = o.operations.first() else {
            if let Some(store) = o.asks.and_then(|k| self.store(k)) {
                self.condition_of(&store.refuses);
            }
            return;
        };
        let (reacts, stops) = self.reactions(&first.on_error);
        if program || reacts {
            self.refusal(first);
        }
        // The outcome of the last operation, for a program that stops on an error.
        if let (true, true, true, Some(last)) = (program, stops, wrote, o.operations.last()) {
            let Some(store) = self.store(last.store) else {
                return;
            };
            let own = &last.outcome_known;
            self.condition_of(own.as_ref().map_or(&store.outcome_known, |_| own));
        }
    }

    /// The store `k` names: the authority's for `authority`, none when the design gives no
    /// authority. Linking then refuses the design if an element that can act uses it.
    fn store(&self, k: usize) -> Option<&'a crate::sketch_file::library::Store> {
        let c: &'a Compiled = self.c;
        match k {
            AUTHORITY => self.authority.map(|a| &c.stores[a]),
            k => Some(&c.stores[k]),
        }
    }

    /// Returns whether the operation writes anything.
    fn operation(&mut self, x: &Operation) -> bool {
        self.stmts(&x.act);
        let mut fails = false;
        let mut wrote = !x.act.is_empty();
        for w in &x.writes {
            if let Some(of) = self.condition(&w.cond) {
                self.of.extend(of);
                self.stmts(&w.act);
                fails |= !w.always;
                wrote = true;
            }
        }
        if fails && self.reactions(&x.on_write_error).0 {
            self.refusal(x);
        }
        wrote
    }

    /// When the store refuses the operation.
    fn refusal(&mut self, x: &Operation) {
        let Some(store) = self.store(x.store) else {
            return;
        };
        self.condition_of(x.refuses.as_ref().map_or(&store.refuses, |_| &x.refuses));
    }

    /// Whether a reaction can hold, and whether the element can stop on an error.
    fn reactions(&mut self, all: &[Reaction]) -> (bool, bool) {
        // It stops when a reaction says so, and when none holds.
        let (mut any, mut stops, mut covered) = (false, false, false);
        for r in all {
            let when = r.when.as_ref().map(|w| self.expr(w));
            if when.as_ref().is_some_and(|w| !w.can_hold()) {
                continue;
            }
            any = true;
            // One that is a documented loss may be left out.
            covered |= r.loses.is_none() && when.as_ref().is_none_or(|w| w.value.is_some());
            stops |= r.then == Then::Stop;
            self.of.extend(when.into_iter().flat_map(|w| w.of));
            self.stmts(&r.act);
        }
        (any, stops || !covered)
    }

    /// What a condition reads, or `None` when it never holds.
    fn condition(&self, e: &Option<CExpr>) -> Option<BTreeSet<usize>> {
        let Some(e) = e else {
            return Some(BTreeSet::new());
        };
        let e = self.expr(e);
        e.can_hold().then_some(e.of)
    }

    /// Counts what a condition reads, whether it holds or not.
    fn condition_of(&mut self, e: &Option<CExpr>) {
        if let Some(e) = e {
            let e = self.expr(e);
            self.of.extend(e.of);
        }
    }

    fn stmts(&mut self, all: &[CStmt]) {
        for s in all {
            self.stmt(s);
        }
    }

    fn stmt(&mut self, s: &CStmt) {
        let c = self.c;
        let outside = self.fact;
        self.fact = self.only_facts(s);
        match s {
            CStmt::If(cond, then) => {
                let cond = self.expr(cond);
                if cond.can_hold() {
                    self.of.extend(cond.of);
                    self.stmt(then);
                }
            }
            CStmt::Call(k, arg) => {
                let arg = self.expr(arg);
                self.of.extend(arg.of);
                self.stmts(&c.defs[*k]);
            }
            CStmt::Let(k, e) => self.lets[*k] = self.expr(e),
            CStmt::Block(all) => self.stmts(all),
            CStmt::Set(target, v) => {
                let v = self.expr(v);
                self.of.extend(v.of);
                if let Target::Arr { index, .. } = target {
                    let index = self.expr(index);
                    self.of.extend(index.of);
                }
                if let Target::Slot(slot) | Target::Arr { base: slot, .. } = target {
                    let k = self.var(*slot);
                    self.more |= !std::mem::replace(&mut self.written[k], true);
                }
            }
            CStmt::Start(_) | CStmt::Stop(_) => {}
        }
        self.fact = outside;
    }

    fn only_facts(&self, s: &CStmt) -> bool {
        match s {
            CStmt::If(_, s) => self.only_facts(s),
            CStmt::Call(k, _) => self.c.defs[*k].iter().all(|s| self.only_facts(s)),
            CStmt::Set(Target::Slot(k) | Target::Arr { base: k, .. }, _) => {
                self.c.places[self.var(*k)] == Place::Facts
            }
            _ => false,
        }
    }

    /// The variable a slot belongs to.
    fn var(&self, slot: usize) -> usize {
        self.c.slots.partition_point(|&s| s <= slot) - 1
    }

    /// A variable holds its first value (0) as long as nothing writes it.
    fn state(&self, slot: usize) -> Option<u8> {
        (!self.written[self.var(slot)]).then_some(0)
    }

    fn expr(&self, e: &CExpr) -> Read {
        use CExpr::*;
        let bit = |b: bool| Some(u8::from(b));
        let not = |v: Option<u8>| v.and_then(|v| bit(v == 0));
        match e {
            Const(v) => Read::known(*v),
            Hole(h) => Read {
                value: self.holes[*h],
                of: (self.holes[*h].is_none())
                    .then_some(*h)
                    .into_iter()
                    .collect(),
            },
            Slot(k) => self.all([], |_| self.state(*k)),
            Arr(base, i) => self.all([&**i], |_| self.state(*base)),
            Let(k) => Read {
                value: self.lets[*k].value,
                of: self.lets[*k].of.clone(),
            },
            Derived(k) => self.expr(&self.c.sk.program.derived[*k]),
            DerivedAt(k, i) => {
                let mut out = self.expr(&self.c.sk.program.derived[*k]);
                out.of.extend(self.expr(i).of);
                out
            }
            Key(_, i) | NewIn(_, i) => self.all([&**i], |_| None),
            Not(a) => self.all([&**a], |v| not(v[0])),
            And(a, b) => self.either(a, b, 0),
            Or(a, b) => self.either(a, b, 1),
            Implies(a, b) => self.either(&Not(a.clone()), b, 1),
            Cond(c, a, b) => {
                let c = self.expr(c);
                let mut out = match c.value {
                    Some(0) => self.expr(b),
                    Some(_) => self.expr(a),
                    None => self.all([&**a, &**b], |v| if v[0] == v[1] { v[0] } else { None }),
                };
                out.of.extend(c.of);
                out
            }
            Eq(a, b) => self.all([&**a, &**b], |v| bit(v[0]? == v[1]?)),
            Ne(a, b) => self.all([&**a, &**b], |v| bit(v[0]? != v[1]?)),
            // Nothing is below the first value.
            CExpr::Cmp(op, a, b) => self.all([&**a, &**b], |v| match (op, v[0], v[1]) {
                (Order::Gt, Some(0), _) | (Order::Lt, _, Some(0)) => Some(0),
                _ => None,
            }),
            In(a, b) | Union(a, b) | Diff(a, b) => self.all([&**a, &**b], |_| None),
            Unwrap(a, ..) | Wrap(a) | More(a) => self.all([&**a], |_| None),
            SetLit(v) => self.all(v, |_| None),
            // There is an operation at least.
            Quant { body, .. } => self.all([&**body], |v| v[0]),
            Comp { body, .. } => self.all([&**body], |_| None),
            Num(n) => self.number(n),
            NumCmp(_, a, b) => {
                let mut out = self.number(a);
                out.of.extend(self.number(b).of);
                out
            }
            _ => Read {
                value: None,
                of: BTreeSet::new(),
            },
        }
    }

    /// `value` computes the value from those of `parts`.
    fn all<'e>(
        &self,
        parts: impl IntoIterator<Item = &'e CExpr>,
        value: impl Fn(&[Option<u8>]) -> Option<u8>,
    ) -> Read {
        let parts: Vec<Read> = parts.into_iter().map(|e| self.expr(e)).collect();
        let values: Vec<Option<u8>> = parts.iter().map(|r| r.value).collect();
        Read {
            value: value(&values),
            of: parts.into_iter().flat_map(|r| r.of).collect(),
        }
    }

    /// `&&` (one 0 decides, and then nothing counts) or `||` (one 1 decides, and the other
    /// side still counts).
    fn either(&self, a: &CExpr, b: &CExpr, decides: u8) -> Read {
        let r = self.all([a, b], |v| {
            if v.contains(&Some(decides)) {
                Some(decides)
            } else if v[0].is_some() && v[1].is_some() {
                Some(1 - decides)
            } else {
                None
            }
        });
        match r.value {
            Some(v) if self.fact || (decides, v) == (0, 0) => Read::known(v),
            _ => r,
        }
    }

    /// The value of a number is not looked for, only what it reads.
    fn number(&self, n: &NExpr) -> Read {
        let of = match n {
            NExpr::Const(_) | NExpr::Param(_, None) => BTreeSet::new(),
            NExpr::Param(_, Some(i)) => self.expr(i).of,
            NExpr::Derived(e) => self.expr(e).of,
            NExpr::Add(a, b) | NExpr::Sub(a, b) => {
                let mut of = self.number(a).of;
                of.extend(self.number(b).of);
                of
            }
            NExpr::If(c, a) => {
                let mut of = self.expr(c).of;
                of.extend(self.number(a).of);
                of
            }
            NExpr::Sum(a) => self.number(a).of,
        };
        Read { value: None, of }
    }
}
