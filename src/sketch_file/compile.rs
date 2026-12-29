//! Resolution and typing: from the file's strings to the compiled program (`ir`).
//!
//! Names resolve in the order of docs/sketch-format.md, section 3: bound variables, `let`,
//! locals, derived values, state variables and phases, holes; then enum values, phase
//! values and options, read according to the type the expression expects.

#[path = "library.rs"]
pub(crate) mod library;

use super::ir::*;
use super::{CheckError, Seen, Sketch, Ty, at, hole_tri, item, parse_type};
use crate::sketch_lang::{
    BinOp, Expr, ExprKind, Grammar, Piece, RunRef, Stmt, Template, parse_binding, parse_expr,
    parse_expr_in, parse_ref, parse_stmt, parse_stmt_in, parse_template, parse_template_in,
};
use serde_json::{Map, Value};

/// An error inside a string: its byte position and the reason.
type E<T> = Result<T, (usize, String)>;

/// A run's header, read before any expression so that every run can be named anywhere.
struct RunHead {
    name: String,
    per: Option<usize>,
    phase: Option<(usize, u8)>,
    locals: Vec<(String, Ty)>,
    /// Step keys by item, `None` for an `end_if`.
    keys: Vec<Option<String>>,
}

pub(super) struct Compiler<'a> {
    sk: &'a Sketch,
    errs: &'a mut Vec<CheckError>,
    prog: Program,
    state_slot: Vec<usize>,
    heads: Vec<RunHead>,
    kinds: Vec<String>,
    derived: Vec<(String, Ty)>,
    // Scope of the expression being compiled.
    env: Vec<(String, Ty)>,
    lets: Vec<(String, Ty)>,
    run: Option<usize>,
    self_index: Option<usize>,
    in_run: bool,
    /// Holes, locals and `self` only (the `if` and `end_if` of steps).
    pure: bool,
    /// The field being compiled, as an entry of `Program::paths`.
    here: usize,
    /// The values to read at some steps, and the key of the step being compiled.
    seen: &'a [Seen],
    key: String,
    /// What only a library declares.
    grammar: Grammar,
    lib: library::Scope,
}

fn col(e: &Expr) -> usize {
    e.span.start
}

fn ty_name(sk: &Sketch, t: &Ty) -> String {
    match t {
        Ty::Bool => "bool".into(),
        Ty::Enum(e) => sk.enums[*e].name.clone(),
        Ty::Phase(p) => format!("phase {}", sk.phases[*p].name),
        Ty::Hole(h) => format!("hole {}", sk.holes[*h].name),
        Ty::Ordinal => "ordinal".into(),
        Ty::Idx(i) => sk.indexes[*i].name.clone(),
        Ty::Opt(t) => format!("{}?", ty_name(sk, t)),
        Ty::Set(i) => format!("set {}", sk.indexes[*i].name),
        Ty::Arr(i, t) => format!("{} -> {}", sk.indexes[*i].name, ty_name(sk, t)),
        Ty::Count => "count".into(),
        Ty::Num => "number".into(),
        Ty::Key => "key".into(),
    }
}

/// `x` as a `to`: the same type, or wrapped into a `T?`.
fn coerce(x: CExpr, from: &Ty, to: &Ty) -> Option<CExpr> {
    if from == to {
        Some(x)
    } else if *to == Ty::Opt(Box::new(from.clone())) {
        Some(CExpr::Wrap(Box::new(x)))
    } else {
        None
    }
}

/// The index a slot of this type ranges over as a set, if it holds a set.
fn set_index(t: &Ty) -> Option<usize> {
    match t {
        Ty::Set(i) => Some(*i),
        Ty::Arr(_, t) => set_index(t),
        _ => None,
    }
}

fn order(op: BinOp) -> Cmp {
    match op {
        BinOp::Lt => Cmp::Lt,
        BinOp::Le => Cmp::Le,
        BinOp::Gt => Cmp::Gt,
        _ => Cmp::Ge,
    }
}

fn b(x: CExpr) -> Box<CExpr> {
    Box::new(x)
}

impl<'a> Compiler<'a> {
    pub(super) fn new(sk: &'a Sketch, errs: &'a mut Vec<CheckError>, seen: &'a [Seen]) -> Self {
        Compiler {
            sk,
            errs,
            prog: Program::default(),
            state_slot: Vec::new(),
            heads: Vec::new(),
            kinds: Vec::new(),
            derived: Vec::new(),
            env: Vec::new(),
            lets: Vec::new(),
            run: None,
            self_index: None,
            in_run: false,
            pure: false,
            here: 0,
            seen,
            key: String::new(),
            grammar: Grammar::Sketch,
            lib: library::Scope::default(),
        }
    }

    /// The field whose string is compiled next, for run-time error messages.
    fn at_field(&mut self, path: &str) {
        self.prog.paths.push(path.to_string());
        self.here = self.prog.paths.len() - 1;
    }

    fn error(&mut self, path: impl Into<String>, reason: impl Into<String>) {
        self.errs.push(CheckError {
            path: path.into(),
            reason: reason.into(),
        });
    }

    /// Reports an error inside a string, with its column.
    fn at_col(&mut self, path: &str, (pos, reason): (usize, String)) {
        self.error(path, format!("column {}: {reason}", pos + 1));
    }

    fn scope(&mut self, run: Option<usize>, self_index: Option<usize>, in_run: bool) {
        self.env.clear();
        self.lets.clear();
        self.run = run;
        self.self_index = self_index;
        self.in_run = in_run;
        self.pure = false;
    }

    fn max(&self, index: usize) -> usize {
        self.sk.params[self.sk.indexes[index].param].max
    }

    // ---------------------------------------------------------------- the whole program

    pub(super) fn program(mut self, m: &Map<String, Value>) -> Program {
        self.layout(m);
        self.kinds(m);
        self.derived(m);
        self.runs(m);
        self.prog.actions = self.actions(m, "actions", false);
        self.faults(m);
        self.hypotheses(m);
        self.properties(m);
        self.scenarios();
        self.texts(m);
        self.clashes(m);
        self.prog
    }

    fn array<'v>(&mut self, m: &'v Map<String, Value>, path: &str, key: &str) -> &'v [Value] {
        match m.get(key) {
            Some(Value::Array(a)) => a,
            Some(_) => {
                self.error(at(path, key), "expected an array");
                &[]
            }
            None => &[],
        }
    }

    fn object<'v>(
        &mut self,
        v: &'v Value,
        path: &str,
        allowed: &[&str],
    ) -> Option<&'v Map<String, Value>> {
        let Some(o) = v.as_object() else {
            self.error(path, "expected an object");
            return None;
        };
        for k in o.keys() {
            if k != "note" && !allowed.contains(&k.as_str()) {
                self.error(at(path, k), format!("unknown field '{k}'"));
            }
        }
        Some(o)
    }

    fn str_of<'v>(&mut self, o: &'v Map<String, Value>, path: &str, key: &str) -> Option<&'v str> {
        match o.get(key) {
            None => None,
            Some(Value::String(s)) => Some(s),
            Some(_) => {
                self.error(at(path, key), "expected a string");
                None
            }
        }
    }

    fn required<'v>(&mut self, o: &'v Map<String, Value>, path: &str, key: &str) -> &'v str {
        match self.str_of(o, path, key) {
            Some(s) => s,
            None => {
                if !o.contains_key(key) {
                    self.error(path, format!("missing field '{key}'"));
                }
                ""
            }
        }
    }

    fn bool_of(&mut self, o: &Map<String, Value>, path: &str, key: &str) -> Option<bool> {
        match o.get(key) {
            None => None,
            Some(Value::Bool(x)) => Some(*x),
            Some(_) => {
                self.error(at(path, key), "expected true or false");
                None
            }
        }
    }

    // ---------------------------------------------------------------- layout and headers

    fn layout(&mut self, m: &Map<String, Value>) {
        let mut next = 0;
        let sk = self.sk;
        for p in &sk.phases {
            self.prog.phase_base.push(next);
            for x in 0..self.max(p.over) {
                self.prog.owner.push(p.name.clone());
                self.prog.index_of.push(Some((p.over, x)));
                self.prog.set_of.push(None);
            }
            next += self.max(p.over);
        }
        for v in &sk.state {
            self.state_slot.push(next);
            let n = match &v.ty {
                Ty::Arr(i, t) => {
                    for k in 0..self.max(*i) {
                        self.ordinal(next + k, t);
                    }
                    self.max(*i)
                }
                t => {
                    self.ordinal(next, t);
                    1
                }
            };
            for x in 0..n {
                self.prog.owner.push(v.name.clone());
                self.prog.index_of.push(if let Ty::Arr(i, _) = &v.ty {
                    Some((*i, x))
                } else {
                    None
                });
                self.prog.set_of.push(set_index(&v.ty));
            }
            next += n;
        }
        for f in &sk.faults {
            self.prog.owner.push(format!("fault {}", f.name));
            self.prog.index_of.push(None);
            self.prog.set_of.push(None);
            self.prog.faults.push(Fault {
                kind: 0,
                budget: 0,
                slot: next,
                actions: Vec::new(),
            });
            next += 1;
        }
        // Run headers: name, per, phase, locals, keys.
        let runs = self.array(m, "", "runs");
        for (i, v) in runs.iter().enumerate() {
            let p = item("runs", i);
            let Some(o) = self.object(
                v,
                &p,
                &[
                    "name", "per", "phase", "title", "steady", "locals", "steps", "end",
                ],
            ) else {
                continue;
            };
            let name = self.required(o, &p, "name").to_string();
            let per = match self.str_of(o, &p, "per") {
                Some(x) => match sk.indexes.iter().position(|i| i.name == x) {
                    Some(k) => Some(k),
                    None => {
                        self.error(at(&p, "per"), format!("unknown index '{x}'"));
                        None
                    }
                },
                None => None,
            };
            let phase = match self.str_of(o, &p, "phase") {
                None => None,
                Some(value) => {
                    let found: Vec<(usize, u8)> = sk
                        .phases
                        .iter()
                        .enumerate()
                        .filter(|(_, ph)| Some(ph.over) == per)
                        .filter_map(|(k, ph)| {
                            ph.values
                                .iter()
                                .position(|x| x == value)
                                .map(|j| (k, j as u8))
                        })
                        .collect();
                    match found[..] {
                        [one] => Some(one),
                        [] => {
                            self.error(
                                at(&p, "phase"),
                                format!("no phase over the run's index has the value '{value}'"),
                            );
                            None
                        }
                        _ => {
                            self.error(
                                at(&p, "phase"),
                                format!("several phases have the value '{value}'"),
                            );
                            None
                        }
                    }
                }
            };
            let mut locals = Vec::new();
            for (j, l) in self.array(o, &p, "locals").iter().enumerate() {
                let lp = item(&at(&p, "locals"), j);
                let Some(lo) = self.object(l, &lp, &["name", "type"]) else {
                    continue;
                };
                let ln = self.required(lo, &lp, "name").to_string();
                let lt = self.required(lo, &lp, "type").to_string();
                match parse_type(&lt, &sk.indexes, &sk.enums) {
                    Ok(Ty::Arr(..)) => self.error(at(&lp, "type"), "a local holds one value"),
                    Ok(t) => {
                        if locals.iter().any(|(x, _): &(String, Ty)| *x == ln) {
                            self.error(at(&lp, "name"), format!("'{ln}' declared twice"));
                        }
                        locals.push((ln, t));
                    }
                    Err(e) => self.error(at(&lp, "type"), e),
                }
            }
            let mut keys = Vec::new();
            for (j, s) in self.array(o, &p, "steps").iter().enumerate() {
                let sp = item(&at(&p, "steps"), j);
                match s.as_object() {
                    Some(so) if so.contains_key("end_if") => keys.push(None),
                    Some(so) => match so.get("key").and_then(Value::as_str) {
                        Some(k) => keys.push(Some(k.to_string())),
                        None => {
                            self.error(&sp, "a step with no key");
                            keys.push(Some(String::new()));
                        }
                    },
                    None => {
                        self.error(&sp, "expected an object");
                        keys.push(None);
                    }
                }
            }
            if keys.len() > 200 {
                self.error(at(&p, "steps"), "more than 200 steps");
            }
            // Slots: per instance, the position then the locals.
            let instances = per.map_or(1, |k| self.max(k));
            let base = next;
            for x in 0..instances {
                self.prog.owner.push(format!("run {name}"));
                self.prog.index_of.push(per.map(|k| (k, x)));
                self.prog.set_of.push(None);
                for (ln, lt) in &locals {
                    self.prog.owner.push(format!("run {name}: {ln}"));
                    self.prog.index_of.push(per.map(|k| (k, x)));
                    self.prog.set_of.push(set_index(lt));
                    let slot = self.prog.owner.len() - 1;
                    self.ordinal(slot, lt);
                }
            }
            next += instances * (1 + locals.len());
            self.prog.runs.push(Run {
                name: name.clone(),
                per,
                phase,
                title: CTemplate::default(),
                steady: false,
                locals: locals.clone(),
                items: Vec::new(),
                end: Vec::new(),
                end_lets: 0,
                base,
            });
            self.heads.push(RunHead {
                name,
                per,
                phase,
                locals,
                keys,
            });
        }
        let mut seen: Vec<&str> = Vec::new();
        for (i, h) in self.heads.iter().enumerate() {
            if seen.contains(&h.name.as_str()) {
                self.errs.push(CheckError {
                    path: at(&item("runs", i), "name"),
                    reason: format!("'{}' declared twice", h.name),
                });
            }
            seen.push(&h.name);
        }
        self.prog.slots = next;
        if self.prog.ords.len() > 200 {
            self.error(
                "state",
                "more than 200 ordinals: ranks are kept in one byte",
            );
        }
    }

    fn ordinal(&mut self, slot: usize, t: &Ty) {
        match t {
            Ty::Ordinal => self.prog.ords.push(OrdSlot { slot, opt: false }),
            Ty::Opt(t) if **t == Ty::Ordinal => self.prog.ords.push(OrdSlot { slot, opt: true }),
            _ => {}
        }
    }

    /// The kinds of step, in file order: run steps, actions, faults. A key belongs to one
    /// step, one action or one fault.
    fn kinds(&mut self, m: &Map<String, Value>) {
        let mut keys: Vec<(String, String, String)> = Vec::new(); // key, text, path
        let runs = self.array(m, "", "runs");
        for (i, r) in runs.iter().enumerate() {
            let rp = item("runs", i);
            let steps = r
                .get("steps")
                .and_then(Value::as_array)
                .map_or(&[][..], |v| v);
            for (j, s) in steps.iter().enumerate() {
                let sp = item(&at(&rp, "steps"), j);
                if let Some(k) = s.get("key").and_then(Value::as_str) {
                    let text = s.get("text").and_then(Value::as_str).unwrap_or("");
                    keys.push((k.into(), text.into(), at(&sp, "key")));
                }
            }
        }
        fn actions(v: &[Value], path: &str, keys: &mut Vec<(String, String, String)>) {
            for (i, a) in v.iter().enumerate() {
                let p = item(path, i);
                if let Some(inner) = a.get("actions").and_then(Value::as_array) {
                    actions(inner, &at(&p, "actions"), keys);
                } else if let Some(k) = a.get("key").and_then(Value::as_str) {
                    let text = a.get("text").and_then(Value::as_str).unwrap_or("");
                    keys.push((k.into(), text.into(), at(&p, "key")));
                }
            }
        }
        actions(self.array(m, "", "actions"), "actions", &mut keys);
        for (i, f) in self.array(m, "", "faults").iter().enumerate() {
            if let Some(k) = f.get("key").and_then(Value::as_str) {
                let text = f.get("text").and_then(Value::as_str).unwrap_or("");
                keys.push((k.into(), text.into(), at(&item("faults", i), "key")));
            }
        }
        for (k, text, path) in keys {
            if self.kinds.contains(&k) {
                self.error(path, format!("key '{k}' used twice"));
                continue;
            }
            self.kinds.push(k.clone());
            self.prog.kinds.push((k, text));
        }
    }

    fn kind(&self, key: &str) -> usize {
        self.kinds.iter().position(|k| k == key).unwrap_or(0)
    }

    // ---------------------------------------------------------------- expressions

    fn boolean(&mut self, e: &Expr) -> E<CExpr> {
        let (x, t) = self.expr(e, Some(&Ty::Bool))?;
        if t != Ty::Bool {
            return Err((
                col(e),
                format!("expected bool, found {}", ty_name(self.sk, &t)),
            ));
        }
        Ok(x)
    }

    fn shared(&self, e: &Expr, what: &str) -> E<()> {
        if self.pure {
            Err((
                col(e),
                format!(
                    "reads shared state ({what}): a step's if and end_if read only holes, locals and self"
                ),
            ))
        } else {
            Ok(())
        }
    }

    fn index_named(&self, e: &Expr, name: &str) -> E<usize> {
        self.sk
            .indexes
            .iter()
            .position(|i| i.name == name)
            .ok_or_else(|| (col(e), format!("unknown index '{name}'")))
    }

    fn run_at(&mut self, r: &RunRef) -> E<RunAt> {
        let Some(k) = self.heads.iter().position(|h| h.name == r.run) else {
            return Err((r.span.start, format!("unknown run '{}'", r.run)));
        };
        let per = self.heads[k].per;
        let arg = match (&r.arg, per) {
            (None, None) => None,
            (Some(a), Some(i)) => {
                let (x, t) = self.expr(a, Some(&Ty::Idx(i)))?;
                if t != Ty::Idx(i) {
                    return Err((
                        col(a),
                        format!("expected an index of {}", self.sk.indexes[i].name),
                    ));
                }
                Some(b(x))
            }
            (None, Some(i)) => {
                return Err((
                    r.span.start,
                    format!(
                        "'{}' has one run per {}: say which",
                        r.run, self.sk.indexes[i].name
                    ),
                ));
            }
            (Some(_), None) => {
                return Err((r.span.start, format!("'{}' is a unique run", r.run)));
            }
        };
        Ok(RunAt { run: k, arg })
    }

    /// A literal: an enum value, a phase value or an option, as the expected type says, or
    /// the only declaration that has it.
    fn literal(&self, n: &str, want: Option<&Ty>) -> Option<(CExpr, Ty)> {
        let sk = self.sk;
        let want = match want {
            Some(Ty::Opt(t)) => Some(&**t),
            w => w,
        };
        match want {
            Some(Ty::Enum(e)) => {
                if let Some(v) = sk.enums[*e].values.iter().position(|x| x == n) {
                    return Some((CExpr::Const(v as u8), Ty::Enum(*e)));
                }
            }
            Some(Ty::Phase(p)) => {
                if let Some(v) = sk.phases[*p].values.iter().position(|x| x == n) {
                    return Some((CExpr::Const(v as u8), Ty::Phase(*p)));
                }
            }
            Some(Ty::Hole(h)) => {
                if let Some(v) = sk.holes[*h].options.iter().position(|x| x == n) {
                    return Some((CExpr::Const(v as u8), Ty::Hole(*h)));
                }
            }
            _ => {}
        }
        let mut found = Vec::new();
        for (k, e) in sk.enums.iter().enumerate() {
            if let Some(v) = e.values.iter().position(|x| x == n) {
                found.push((CExpr::Const(v as u8), Ty::Enum(k)));
            }
        }
        for (k, p) in sk.phases.iter().enumerate() {
            if let Some(v) = p.values.iter().position(|x| x == n) {
                found.push((CExpr::Const(v as u8), Ty::Phase(k)));
            }
        }
        for (k, h) in sk.holes.iter().enumerate() {
            if !h.flag
                && let Some(v) = h.options.iter().position(|x| x == n)
            {
                found.push((CExpr::Const(v as u8), Ty::Hole(k)));
            }
        }
        (found.len() == 1).then(|| found.remove(0))
    }

    fn name(&mut self, e: &Expr, n: &str, want: Option<&Ty>) -> E<(CExpr, Ty)> {
        let sk = self.sk;
        if let Some(k) = self.env.iter().rposition(|(x, _)| x == n) {
            return Ok((CExpr::Bound(k), self.env[k].1.clone()));
        }
        if let Some(k) = self.lets.iter().rposition(|(x, _)| x == n) {
            return Ok((CExpr::Let(k), self.lets[k].1.clone()));
        }
        if let Some(r) = self.run
            && let Some(k) = self.heads[r].locals.iter().position(|(x, _)| x == n)
        {
            return Ok((CExpr::Local(k), self.heads[r].locals[k].1.clone()));
        }
        if self.grammar == Grammar::Library
            && let Some(x) = self.library_name(e, n)?
        {
            return Ok(x);
        }
        if let Some(k) = self.derived.iter().position(|(x, _)| x == n) {
            self.shared(e, n)?;
            return Ok((CExpr::Derived(k), self.derived[k].1.clone()));
        }
        if let Some(k) = sk.state.iter().position(|v| v.name == n) {
            self.shared(e, n)?;
            return match &sk.state[k].ty {
                Ty::Arr(..) => Err((col(e), format!("'{n}' is an array: read it with [index]"))),
                t => Ok((CExpr::Slot(self.state_slot[k]), t.clone())),
            };
        }
        if sk.phases.iter().any(|p| p.name == n) {
            return Err((col(e), format!("'{n}' is a phase: read it with [index]")));
        }
        if let Some(h) = sk.holes.iter().position(|h| h.name == n) {
            let t = if sk.holes[h].flag {
                Ty::Bool
            } else {
                Ty::Hole(h)
            };
            return Ok((CExpr::Hole(h), t));
        }
        if let Some(x) = self.literal(n, want) {
            return Ok(x);
        }
        Err((col(e), format!("unknown name '{n}'")))
    }

    fn expr(&mut self, e: &Expr, want: Option<&Ty>) -> E<(CExpr, Ty)> {
        let c = col(e);
        Ok(match &e.kind {
            ExprKind::Bool(x) => (CExpr::Const(u8::from(*x)), Ty::Bool),
            ExprKind::None => match want {
                Some(t @ Ty::Opt(_)) => (CExpr::Const(0), t.clone()),
                _ => {
                    return Err((
                        c,
                        "none needs a type: compare it with a value that may be none".into(),
                    ));
                }
            },
            ExprKind::New if self.grammar == Grammar::Library => {
                return Err((c, "new is assigned alone: rank[e] = new".into()));
            }
            ExprKind::New => match want {
                Some(Ty::Ordinal) => (CExpr::New, Ty::Ordinal),
                Some(t) if *t == Ty::Opt(Box::new(Ty::Ordinal)) => {
                    (CExpr::Wrap(b(CExpr::New)), t.clone())
                }
                _ => return Err((c, "new is an ordinal: assign it to an ordinal".into())),
            },
            ExprKind::SelfIdx => match self.self_index {
                Some(i) => (CExpr::SelfIdx, Ty::Idx(i)),
                None => return Err((c, "self: there is no index here".into())),
            },
            ExprKind::Name(n) => return self.name(e, n, want),
            ExprKind::Index(a, i) => {
                let ExprKind::Name(n) = &a.kind else {
                    return Err((c, "only a state array or a phase takes [index]".into()));
                };
                if let Some(x) = self.library_index(n, i)? {
                    return Ok(x);
                }
                let (base, over, elem) = self.array_var(a, n)?;
                let ix = self.index_value(i, over)?;
                (CExpr::Arr(base, b(ix)), elem)
            }
            ExprKind::Not(a) => (CExpr::Not(b(self.boolean(a)?)), Ty::Bool),
            ExprKind::Bin(op @ (BinOp::And | BinOp::Or | BinOp::Implies), x, y) => {
                let (x, y) = (self.boolean(x)?, self.boolean(y)?);
                let r = match op {
                    BinOp::And => CExpr::And(b(x), b(y)),
                    BinOp::Or => CExpr::Or(b(x), b(y)),
                    _ => CExpr::Implies(b(x), b(y)),
                };
                (r, Ty::Bool)
            }
            ExprKind::Cond(k, x, y) => {
                let k = self.boolean(k)?;
                let (x, tx) = self.expr(x, want)?;
                let (y, ty) = self.expr(y, Some(want.unwrap_or(&tx)))?;
                let (x, y, t) = self.unify(c, x, tx, y, ty)?;
                (CExpr::Cond(b(k), b(x), b(y)), t)
            }
            ExprKind::Bin(op @ (BinOp::Eq | BinOp::Ne), x, y) => {
                let (x, tx, y, ty) = match self.expr(x, None) {
                    Ok((xc, tx)) => {
                        let (yc, ty) = self.expr(y, Some(&tx))?;
                        (xc, tx, yc, ty)
                    }
                    Err(first) => {
                        let Ok((yc, ty)) = self.expr(y, None) else {
                            return Err(first);
                        };
                        let (xc, tx) = self.expr(x, Some(&ty))?;
                        (xc, tx, yc, ty)
                    }
                };
                if tx == Ty::Num {
                    return Err((c, "numbers are compared with <, <=, > and >=".into()));
                }
                let (x, y, _) = self.unify(c, x, tx, y, ty)?;
                let r = if *op == BinOp::Eq {
                    CExpr::Eq(b(x), b(y))
                } else {
                    CExpr::Ne(b(x), b(y))
                };
                (r, Ty::Bool)
            }
            ExprKind::Bin(op @ (BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge), x, y) => {
                if let Some(r) = self.compared(*op, x, y)? {
                    return Ok((r, Ty::Bool));
                }
                let x = self.ordinal_value(x)?;
                let y = self.ordinal_value(y)?;
                (CExpr::Cmp(order(*op), b(x), b(y)), Ty::Bool)
            }
            ExprKind::Bin(BinOp::In, x, s) => {
                let (s, ts) = self.expr(s, None)?;
                let Ty::Set(i) = ts else {
                    return Err((
                        c,
                        format!("in needs a set, found {}", ty_name(self.sk, &ts)),
                    ));
                };
                let x = self.index_value(x, i)?;
                (CExpr::In(b(x), b(s)), Ty::Bool)
            }
            ExprKind::Bin(op @ (BinOp::Union | BinOp::Diff), x, y) => {
                if let Some(r) = self.added(*op, x, y)? {
                    return Ok((r, Ty::Num));
                }
                let (xc, tx, yc) = match self.expr(x, want) {
                    Ok((xc, tx)) => {
                        let (yc, ty) = self.expr(y, Some(&tx))?;
                        if ty != tx {
                            return Err((col(y), format!("expected {}", ty_name(self.sk, &tx))));
                        }
                        (xc, tx, yc)
                    }
                    Err(first) => {
                        let Ok((yc, ty)) = self.expr(y, want) else {
                            return Err(first);
                        };
                        let (xc, tx) = self.expr(x, Some(&ty))?;
                        (xc, tx, yc)
                    }
                };
                if !matches!(tx, Ty::Set(_)) {
                    return Err((c, "+ and - act on sets only: there is no arithmetic".into()));
                }
                let r = if *op == BinOp::Union {
                    CExpr::Union(b(xc), b(yc))
                } else {
                    CExpr::Diff(b(xc), b(yc))
                };
                (r, tx)
            }
            ExprKind::SetLit(items) => {
                let index = match want {
                    Some(Ty::Set(i)) => *i,
                    _ => match items.first() {
                        Some(first) => match self.expr(first, None)? {
                            (_, Ty::Idx(i)) => i,
                            (_, t) => {
                                return Err((
                                    col(first),
                                    format!("a set holds indices, not {}", ty_name(self.sk, &t)),
                                ));
                            }
                        },
                        None => {
                            return Err((c, "{} needs a type: compare it with a set".into()));
                        }
                    },
                };
                let mut out = Vec::new();
                for x in items {
                    out.push(self.index_value(x, index)?);
                }
                (CExpr::SetLit(out), Ty::Set(index))
            }
            ExprKind::Comp { var, index, body } => {
                let i = self.index_named(e, index)?;
                self.env.push((var.clone(), Ty::Idx(i)));
                let body = self.boolean(body);
                self.env.pop();
                (
                    CExpr::Comp {
                        index: i,
                        body: b(body?),
                    },
                    Ty::Set(i),
                )
            }
            ExprKind::Quant {
                all,
                var,
                index,
                body,
            } => {
                let i = self.index_named(e, index)?;
                self.env.push((var.clone(), Ty::Idx(i)));
                let body = self.boolean(body);
                self.env.pop();
                (
                    CExpr::Quant {
                        all: *all,
                        index: i,
                        body: b(body?),
                    },
                    Ty::Bool,
                )
            }
            ExprKind::Running(r) => {
                self.shared(e, "running")?;
                (CExpr::Running(self.run_at(r)?), Ty::Bool)
            }
            ExprKind::AtFirst(r) => {
                self.shared(e, "at_first")?;
                (CExpr::AtFirst(self.run_at(r)?), Ty::Bool)
            }
            ExprKind::At(r, key) => {
                self.shared(e, "at")?;
                let ra = self.run_at(r)?;
                let Some(pos) = self.heads[ra.run]
                    .keys
                    .iter()
                    .position(|k| k.as_deref() == Some(key.as_str()))
                else {
                    return Err((c, format!("'{key}' is not a step of {}", r.run)));
                };
                (CExpr::At(ra, (pos + 1) as u8), Ty::Bool)
            }
            ExprKind::Str(_) => {
                return Err((c, "text appears only where it is displayed".into()));
            }
            ExprKind::More(_) | ExprKind::Sum { .. } => return self.library_expr(e),
        })
    }

    /// Two values of one type: the same type, or one wrapped into the other's `T?`.
    fn unify(&self, c: usize, x: CExpr, tx: Ty, y: CExpr, ty: Ty) -> E<(CExpr, CExpr, Ty)> {
        if tx == ty {
            return Ok((x, y, tx));
        }
        if let Some(y) = coerce(y.clone(), &ty, &tx) {
            return Ok((x, y, tx));
        }
        if let Some(x) = coerce(x, &tx, &ty) {
            return Ok((x, y, ty));
        }
        Err((
            c,
            format!(
                "{} and {} are different types",
                ty_name(self.sk, &tx),
                ty_name(self.sk, &ty)
            ),
        ))
    }

    fn ordinal_value(&mut self, e: &Expr) -> E<CExpr> {
        let (x, t) = self.expr(e, Some(&Ty::Ordinal))?;
        match t {
            Ty::Ordinal => Ok(x),
            Ty::Opt(t) if *t == Ty::Ordinal => Ok(CExpr::Unwrap(b(x), self.here, col(e))),
            Ty::Idx(_) => Err((col(e), "no order on indices".into())),
            t => Err((
                col(e),
                format!(
                    "<, <=, > and >= compare ordinals, not {}",
                    ty_name(self.sk, &t)
                ),
            )),
        }
    }

    /// An index of `index`.
    fn index_value(&mut self, e: &Expr, index: usize) -> E<CExpr> {
        let (x, t) = self.expr(e, Some(&Ty::Idx(index)))?;
        if t == Ty::Idx(index) {
            Ok(x)
        } else {
            Err((
                col(e),
                format!(
                    "expected an index of {}, found {}",
                    self.sk.indexes[index].name,
                    ty_name(self.sk, &t)
                ),
            ))
        }
    }

    /// A state array or a phase: its first slot, its index and its element type.
    fn array_var(&self, e: &Expr, n: &str) -> E<(usize, usize, Ty)> {
        let sk = self.sk;
        if let Some(k) = sk.state.iter().position(|v| v.name == n) {
            self.shared(e, n)?;
            return match &sk.state[k].ty {
                Ty::Arr(i, t) => Ok((self.state_slot[k], *i, (**t).clone())),
                _ => Err((col(e), format!("'{n}' is not an array"))),
            };
        }
        if let Some(p) = sk.phases.iter().position(|p| p.name == n) {
            self.shared(e, n)?;
            return Ok((self.prog.phase_base[p], sk.phases[p].over, Ty::Phase(p)));
        }
        Err((col(e), format!("unknown array '{n}'")))
    }

    // ---------------------------------------------------------------- statements

    fn stmt(&mut self, s: &Stmt) -> E<CStmt> {
        Ok(match s {
            Stmt::Let(n, e) => {
                let (x, t) = self.expr(e, None)?;
                if t == Ty::Num {
                    return Err((
                        0,
                        "a let does not hold a number: use a derived value".into(),
                    ));
                }
                self.lets.push((n.clone(), t));
                CStmt::Let(self.lets.len() - 1, x)
            }
            Stmt::If(c, s) => {
                let c = self.boolean(c)?;
                CStmt::If(c, Box::new(self.stmt(s)?))
            }
            Stmt::Start(r) | Stmt::Stop(r) => {
                let ra = self.run_at(r)?;
                if self.heads[ra.run].phase.is_some() {
                    return Err((
                        r.span.start,
                        format!("'{}' is bound to a phase: set its phase instead", r.run),
                    ));
                }
                if matches!(s, Stmt::Start(_)) {
                    CStmt::Start(ra)
                } else {
                    CStmt::Stop(ra)
                }
            }
            Stmt::Call(name, arg) => return self.call(name, arg),
            Stmt::Assign {
                target,
                index: Some(i),
                value:
                    Expr {
                        kind: ExprKind::New,
                        ..
                    },
            } if self.grammar == Grammar::Library => return self.new_ordinal(target, i),
            Stmt::Assign {
                target,
                index,
                value,
            } => {
                let sk = self.sk;
                let (tgt, t) = match index {
                    None => {
                        if let Some(r) = self.run
                            && let Some(k) =
                                self.heads[r].locals.iter().position(|(x, _)| x == target)
                        {
                            (Target::Local(k), self.heads[r].locals[k].1.clone())
                        } else if let Some(k) = sk.state.iter().position(|v| v.name == *target) {
                            match &sk.state[k].ty {
                                Ty::Arr(..) => {
                                    return Err((
                                        0,
                                        format!("'{target}' is an array: assign one element"),
                                    ));
                                }
                                t => (Target::Slot(self.state_slot[k]), t.clone()),
                            }
                        } else if self.lets.iter().any(|(x, _)| x == target) {
                            return Err((0, format!("'{target}' is a let: it does not change")));
                        } else {
                            return Err((0, format!("unknown name '{target}'")));
                        }
                    }
                    Some(i) => {
                        let fake = Expr {
                            kind: ExprKind::Name(target.clone()),
                            span: i.span,
                        };
                        let (base, over, elem) = self.array_var(&fake, target)?;
                        let (ix, ti) = self.expr(i, Some(&Ty::Idx(over)))?;
                        let by_set = match ti {
                            Ty::Idx(k) if k == over => false,
                            Ty::Set(k) if k == over => true,
                            t => {
                                return Err((
                                    col(i),
                                    format!(
                                        "expected an index or a set of {}, found {}",
                                        sk.indexes[over].name,
                                        ty_name(sk, &t)
                                    ),
                                ));
                            }
                        };
                        let tgt = match sk.phases.iter().position(|p| p.name == *target) {
                            Some(p) => Target::Phase {
                                phase: p,
                                index: ix,
                                by_set,
                            },
                            None => Target::Arr {
                                base,
                                index: ix,
                                by_set,
                            },
                        };
                        (tgt, elem)
                    }
                };
                let (v, tv) = self.expr(value, Some(&t))?;
                // A `T?` into a `T`: its value, an error when it is none.
                let v = if tv == Ty::Opt(Box::new(t.clone())) {
                    CExpr::Unwrap(b(v), self.here, col(value))
                } else {
                    v
                };
                let tv = if let Ty::Opt(inner) = &tv
                    && **inner == t
                {
                    t.clone()
                } else {
                    tv
                };
                let Some(v) = coerce(v, &tv, &t) else {
                    return Err((
                        col(value),
                        format!(
                            "'{target}' is {}, the value is {}",
                            ty_name(sk, &t),
                            ty_name(sk, &tv)
                        ),
                    ));
                };
                CStmt::Set(tgt, v)
            }
        })
    }

    fn stmts(&mut self, o: &Map<String, Value>, path: &str, key: &str) -> Vec<CStmt> {
        let mut out = Vec::new();
        for (i, v) in self.array(o, path, key).iter().enumerate() {
            let p = item(&at(path, key), i);
            let Some(s) = v.as_str() else {
                self.error(p, "expected a string");
                continue;
            };
            self.at_field(&p);
            match parse_stmt_in(self.grammar, s) {
                Ok(st) => match self.stmt(&st) {
                    Ok(c) => out.push(c),
                    Err(e) => self.at_col(&p, e),
                },
                Err(e) => self.at_col(&p, (e.column - 1, e.reason)),
            }
        }
        out
    }

    fn cond(&mut self, o: &Map<String, Value>, path: &str, key: &str) -> Option<CExpr> {
        let s = self.str_of(o, path, key)?;
        let p = at(path, key);
        self.at_field(&p);
        match parse_expr_in(self.grammar, s) {
            Ok(e) => match self.boolean(&e) {
                Ok(c) => Some(c),
                Err(err) => {
                    self.at_col(&p, err);
                    None
                }
            },
            Err(e) => {
                self.at_col(&p, (e.column - 1, e.reason));
                None
            }
        }
    }

    // ---------------------------------------------------------------- templates

    fn template(&mut self, t: &Template) -> E<CTemplate> {
        let mut out = Vec::new();
        for p in &t.0 {
            out.push(match p {
                Piece::Text(s) => CPiece::Text(s.clone()),
                Piece::Hole(e) => match &e.kind {
                    ExprKind::Name(n)
                        if n == "run" && self.in_run && !self.env.iter().any(|(x, _)| x == n) =>
                    {
                        CPiece::RunTitle
                    }
                    _ => self.display(e)?,
                },
                Piece::For {
                    var,
                    index,
                    cond,
                    item,
                    sep,
                    empty,
                } => {
                    let i = self
                        .sk
                        .indexes
                        .iter()
                        .position(|x| x.name == *index)
                        .ok_or_else(|| (0, format!("unknown index '{index}'")))?;
                    self.env.push((var.clone(), Ty::Idx(i)));
                    let c = cond.as_ref().map(|c| self.boolean(c)).transpose();
                    let it = self.template(item);
                    self.env.pop();
                    CPiece::For {
                        index: i,
                        cond: c?,
                        item: it?,
                        sep: self.template(sep)?,
                        empty: empty.as_ref().map(|t| self.template(t)).transpose()?,
                    }
                }
            });
        }
        Ok(CTemplate(out))
    }

    fn textual(e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Str(_) => true,
            ExprKind::Cond(_, a, b) => Self::textual(a) || Self::textual(b),
            _ => false,
        }
    }

    fn display(&mut self, e: &Expr) -> E<CPiece> {
        if let ExprKind::Name(n) = &e.kind
            && let Some(g) = self.lib.given(n)
        {
            return Ok(CPiece::Given(g));
        }
        if Self::textual(e) {
            return Ok(CPiece::Str(self.text(e)?));
        }
        let (x, t) = self.expr(e, None)?;
        match &t {
            Ty::Ordinal => Err((col(e), "an ordinal is not displayed".into())),
            Ty::Opt(_) => Err((col(e), "a value that may be none is not displayed".into())),
            Ty::Arr(..) => Err((col(e), "an array is not displayed whole".into())),
            Ty::Count => Err((col(e), "a count is not displayed: it stops at many".into())),
            Ty::Key => Err((col(e), "a key is not displayed".into())),
            _ => Ok(CPiece::Value(x, t)),
        }
    }

    fn text(&mut self, e: &Expr) -> E<CStr> {
        match &e.kind {
            ExprKind::Str(t) => Ok(CStr::Lit(self.template(t)?)),
            ExprKind::Cond(c, x, y) => Ok(CStr::Cond(
                self.boolean(c)?,
                Box::new(self.text(x)?),
                Box::new(self.text(y)?),
            )),
            _ => Ok(CStr::Lit(CTemplate(vec![self.display(e)?]))),
        }
    }

    fn template_at(&mut self, path: &str, s: &str) -> CTemplate {
        self.at_field(path);
        match parse_template_in(self.grammar, s) {
            Ok(t) => match self.template(&t) {
                Ok(c) => c,
                Err(e) => {
                    self.at_col(path, e);
                    CTemplate::default()
                }
            },
            Err(e) => {
                self.at_col(path, (e.column - 1, e.reason));
                CTemplate::default()
            }
        }
    }

    // ---------------------------------------------------------------- declarations

    fn derived(&mut self, m: &Map<String, Value>) {
        for (i, v) in self.array(m, "", "derived").iter().enumerate() {
            let p = item("derived", i);
            let Some(o) = self.object(v, &p, &["name", "value"]) else {
                continue;
            };
            let name = self.required(o, &p, "name").to_string();
            let value = self.required(o, &p, "value");
            self.scope(None, None, false);
            self.at_field(&at(&p, "value"));
            let r = parse_expr(value)
                .map_err(|e| (e.column - 1, e.reason))
                .and_then(|e| self.expr(&e, None));
            match r {
                Ok((x, t)) => {
                    self.prog.derived.push(x);
                    self.derived.push((name, t));
                }
                Err(e) => self.at_col(&at(&p, "value"), e),
            }
        }
    }

    /// The values to read at the step being compiled, in the scope of its label. Each case
    /// of the step compiles them again: an error is reported once.
    fn seen(&mut self) -> Vec<CTemplate> {
        let all = self.seen;
        let known = self.errs.len();
        let mut out = Vec::new();
        for s in all {
            if s.step != self.key {
                continue;
            }
            for (path, template) in &s.values {
                out.push(self.template_at(path, template));
            }
        }
        let new = self.errs.split_off(known);
        for e in new {
            if !self.errs.contains(&e) {
                self.errs.push(e);
            }
        }
        out
    }

    /// A step's or an action's `do` and its label or cases.
    fn body(&mut self, o: &Map<String, Value>, path: &str) -> Body {
        let act = self.stmts(o, path, "do");
        let after = self.lets.len();
        let mut lets = after;
        let mut cases = Vec::new();
        match (o.get("label"), o.get("cases")) {
            (Some(_), None) => {
                let label = self.required(o, path, "label");
                let label = self.template_at(&at(path, "label"), label);
                let seen = self.seen();
                cases.push(Case {
                    when: None,
                    act: Vec::new(),
                    label,
                    seen,
                });
            }
            (None, Some(_)) => {
                let list = self.array(o, path, "cases");
                for (j, c) in list.iter().enumerate() {
                    let cp = item(&at(path, "cases"), j);
                    let Some(co) = self.object(c, &cp, &["when", "do", "label"]) else {
                        continue;
                    };
                    let when = self.cond(co, &cp, "when");
                    if co.contains_key("when") != (j + 1 < list.len()) {
                        self.error(&cp, "every case but the last has a when, the last has none");
                    }
                    let act = self.stmts(co, &cp, "do");
                    let label = self.required(co, &cp, "label");
                    let label = self.template_at(&at(&cp, "label"), label);
                    let seen = self.seen();
                    lets = lets.max(self.lets.len());
                    self.lets.truncate(after);
                    cases.push(Case {
                        when,
                        act,
                        label,
                        seen,
                    });
                }
            }
            _ => self.error(path, "expected a label or cases"),
        }
        let lets = lets.max(self.lets.len());
        Body { act, cases, lets }
    }

    fn runs(&mut self, m: &Map<String, Value>) {
        let runs = self.array(m, "", "runs");
        for (i, v) in runs.iter().enumerate() {
            let p = item("runs", i);
            let Some(o) = v.as_object() else { continue };
            if i >= self.heads.len() {
                break;
            }
            let per = self.heads[i].per;
            self.scope(None, per, false);
            let title = self.required(o, &p, "title");
            let title = self.template_at(&at(&p, "title"), title);
            let steady = match self.bool_of(o, &p, "steady") {
                Some(s) => s,
                None => {
                    if !o.contains_key("steady") {
                        self.error(&p, "missing field 'steady'");
                    }
                    false
                }
            };
            let mut items = Vec::new();
            for (j, s) in self.array(o, &p, "steps").iter().enumerate() {
                let sp = item(&at(&p, "steps"), j);
                let Some(so) = s.as_object() else { continue };
                self.scope(Some(i), per, true);
                if so.contains_key("end_if") {
                    self.object(s, &sp, &["end_if"]);
                    self.pure = true;
                    let c = self.cond(so, &sp, "end_if");
                    items.push(Item::EndIf(c.unwrap_or(CExpr::Const(0))));
                    continue;
                }
                self.object(s, &sp, &["key", "text", "if", "do", "label", "cases"]);
                let key = so.get("key").and_then(Value::as_str).unwrap_or("");
                self.pure = true;
                let cond = self.cond(so, &sp, "if");
                self.pure = false;
                self.key = key.to_string();
                let body = self.body(so, &sp);
                items.push(Item::Step {
                    kind: self.kind(key),
                    cond,
                    body,
                });
            }
            self.scope(Some(i), per, true);
            let end = self.stmts(o, &p, "end");
            let run = &mut self.prog.runs[i];
            run.title = title;
            run.steady = steady;
            run.items = items;
            run.end = end;
            run.end_lets = self.lets.len();
            for (j, it) in self.prog.runs[i].items.iter().enumerate() {
                if let Item::Step { kind, .. } = it {
                    while self.prog.kind_runs.len() <= *kind {
                        self.prog.kind_runs.push(None);
                    }
                    self.prog.kind_runs[*kind] = Some(i);
                    let _ = j;
                }
            }
        }
        while self.prog.kind_runs.len() < self.kinds.len() {
            self.prog.kind_runs.push(None);
        }
        self.run_checks(m);
    }

    fn actor(&mut self, o: &Map<String, Value>, path: &str) -> ActorAt {
        let s = self.required(o, path, "actor");
        let p = at(path, "actor");
        let r = match parse_ref(s) {
            Ok(r) => r,
            Err(e) => {
                self.at_col(&p, (e.column - 1, e.reason));
                return ActorAt::Actor(0, None);
            }
        };
        let sk = self.sk;
        if let Some(k) = sk.actors.iter().position(|a| a.name == r.run) {
            let arg = match (&r.arg, sk.actors[k].per) {
                (None, None) => None,
                (Some(a), Some(i)) => match self.index_value(a, i) {
                    Ok(x) => Some(x),
                    Err(e) => {
                        self.at_col(&p, e);
                        None
                    }
                },
                _ => {
                    self.error(&p, format!("'{}': the actor's index does not match", r.run));
                    None
                }
            };
            return ActorAt::Actor(k, arg);
        }
        match self.run_at(&r) {
            Ok(ra) => ActorAt::Run(ra),
            Err(_) => {
                self.error(&p, format!("unknown actor '{}'", r.run));
                ActorAt::Actor(0, None)
            }
        }
    }

    fn action(&mut self, o: &Map<String, Value>, path: &str, fault: bool) -> Action {
        let allowed: &[&str] = if fault {
            &["for", "actor", "guard", "do", "label", "cases"]
        } else {
            &[
                "key", "text", "for", "actor", "steady", "lowest", "guard", "do", "label", "cases",
            ]
        };
        for k in o.keys() {
            if k != "note" && !allowed.contains(&k.as_str()) {
                self.error(at(path, k), format!("unknown field '{k}'"));
            }
        }
        self.scope(None, None, false);
        let mut index = None;
        if let Some(f) = self.str_of(o, path, "for") {
            match parse_binding(f) {
                Ok((var, ix)) => match self.sk.indexes.iter().position(|x| x.name == ix) {
                    Some(i) => {
                        self.env.push((var, Ty::Idx(i)));
                        index = Some(i);
                    }
                    None => self.error(at(path, "for"), format!("unknown index '{ix}'")),
                },
                Err(e) => self.at_col(&at(path, "for"), (e.column - 1, e.reason)),
            }
        }
        let lowest = self.bool_of(o, path, "lowest").unwrap_or(false);
        if lowest && index.is_none() {
            self.error(
                at(path, "lowest"),
                "lowest needs for: it picks among indices",
            );
        }
        let steady = if fault {
            false
        } else {
            match self.bool_of(o, path, "steady") {
                Some(s) => s,
                None => {
                    self.error(path, "missing field 'steady'");
                    false
                }
            }
        };
        let actor = self.actor(o, path);
        if !o.contains_key("guard") {
            self.error(path, "missing field 'guard'");
        }
        let guard = self.cond(o, path, "guard").unwrap_or(CExpr::Const(0));
        let key = o.get("key").and_then(Value::as_str).unwrap_or("");
        // A fault's actions share the fault's key, set by `faults`.
        if !fault {
            self.key = key.to_string();
        }
        let body = self.body(o, path);
        if !fault && key.is_empty() {
            self.error(path, "an action with no key");
        }
        Action {
            kind: self.kind(key),
            index,
            actor,
            steady,
            lowest,
            guard,
            body,
        }
    }

    fn actions(&mut self, m: &Map<String, Value>, path: &str, fault: bool) -> Vec<ActionItem> {
        let mut out = Vec::new();
        let (parent, key) = match path.rsplit_once('.') {
            Some((a, b)) => (a.to_string(), b.to_string()),
            None => (String::new(), path.to_string()),
        };
        for (i, v) in self.array(m, &parent, &key).iter().enumerate() {
            let p = item(path, i);
            let Some(o) = v.as_object() else {
                self.error(&p, "expected an object");
                continue;
            };
            if let Some(r) = o.get("spawn") {
                if fault {
                    self.error(&p, "a fault cannot spawn: its actions take one step each");
                    continue;
                }
                self.object(v, &p, &["spawn", "guard"]);
                if !o.contains_key("guard") {
                    self.error(&p, "missing field 'guard'");
                }
                let name = r.as_str().unwrap_or("");
                let Some(run) = self.heads.iter().position(|h| h.name == name) else {
                    self.error(at(&p, "spawn"), format!("unknown run '{name}'"));
                    continue;
                };
                if self.heads[run].per.is_some() {
                    self.error(
                        at(&p, "spawn"),
                        format!("'{name}' has per: spawn starts a unique run"),
                    );
                }
                self.scope(None, None, false);
                let guard = self.cond(o, &p, "guard").unwrap_or(CExpr::Const(0));
                out.push(ActionItem::Spawn { run, guard });
            } else if let Some(Value::Array(inner)) = o.get("actions") {
                self.object(v, &p, &["for", "actions"]);
                let f = self.required(o, &p, "for");
                let (var, ix) = match parse_binding(f) {
                    Ok(x) => x,
                    Err(e) => {
                        self.at_col(&at(&p, "for"), (e.column - 1, e.reason));
                        continue;
                    }
                };
                let Some(index) = self.sk.indexes.iter().position(|x| x.name == ix) else {
                    self.error(at(&p, "for"), format!("unknown index '{ix}'"));
                    continue;
                };
                let mut acts = Vec::new();
                for (j, a) in inner.iter().enumerate() {
                    let ap = item(&at(&p, "actions"), j);
                    let Some(ao) = a.as_object() else { continue };
                    if ao.contains_key("for") {
                        self.error(
                            at(&ap, "for"),
                            "an action of a group takes the group's index",
                        );
                    }
                    let mut copy = ao.clone();
                    copy.insert("for".into(), Value::String(format!("{var} in {ix}")));
                    let act = self.action(&copy, &ap, fault);
                    acts.push(act);
                }
                out.push(ActionItem::Group {
                    index,
                    actions: acts,
                });
            } else {
                out.push(ActionItem::One(self.action(o, &p, fault)));
            }
        }
        out
    }

    fn faults(&mut self, m: &Map<String, Value>) {
        let list = self.array(m, "", "faults");
        for (i, v) in list.iter().enumerate() {
            let p = item("faults", i);
            let Some(o) = self.object(v, &p, &["name", "key", "text", "budget", "actions"]) else {
                continue;
            };
            let key = o.get("key").and_then(Value::as_str).unwrap_or("");
            let kind = self.kind(key);
            let budget = match o.get("budget").and_then(Value::as_u64) {
                Some(n) if (1..=100).contains(&n) => n as u8,
                _ => {
                    self.error(at(&p, "budget"), "expected a budget from 1 to 100");
                    1
                }
            };
            self.key = key.to_string();
            let actions = self.actions(o, &at(&p, "actions"), true);
            if let Some(f) = self.prog.faults.get_mut(i) {
                f.kind = kind;
                f.budget = budget;
                f.actions = actions;
            }
        }
    }

    fn hypotheses(&mut self, m: &Map<String, Value>) {
        let list = self.array(m, "", "hypotheses");
        let keys: Vec<String> = list
            .iter()
            .map(|h| {
                h.get("key")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            })
            .collect();
        for (i, v) in list.iter().enumerate() {
            let p = item("hypotheses", i);
            let Some(o) = self.object(
                v,
                &p,
                &["key", "statement", "blocks", "steps", "while", "implies"],
            ) else {
                continue;
            };
            let key = self.required(o, &p, "key").to_string();
            if keys[..i].contains(&key) {
                self.error(at(&p, "key"), format!("key '{key}' used twice"));
            }
            let statement = self.required(o, &p, "statement").to_string();
            let blocks = self.required(o, &p, "blocks");
            let Some(run) = self.heads.iter().position(|h| h.name == blocks) else {
                self.error(at(&p, "blocks"), format!("unknown run '{blocks}'"));
                continue;
            };
            let steps = match o.get("steps") {
                None => None,
                Some(_) => {
                    let mut out = Vec::new();
                    for (j, s) in self.array(o, &p, "steps").iter().enumerate() {
                        let k = s.as_str().unwrap_or("");
                        match self.heads[run]
                            .keys
                            .iter()
                            .position(|x| x.as_deref() == Some(k))
                        {
                            Some(pos) => out.push((pos + 1) as u8),
                            None => self.error(
                                item(&at(&p, "steps"), j),
                                format!("unknown step '{k}' of run '{blocks}'"),
                            ),
                        }
                    }
                    Some(out)
                }
            };
            self.scope(None, self.heads[run].per, false);
            let cond = self.cond(o, &p, "while").unwrap_or(CExpr::Const(0));
            if !o.contains_key("while") {
                self.error(&p, "missing field 'while'");
            }
            let mut implies = Vec::new();
            for (j, x) in self.array(o, &p, "implies").iter().enumerate() {
                let k = x.as_str().unwrap_or("");
                match keys.iter().position(|y| y == k) {
                    Some(t) => implies.push(t),
                    None => self.error(
                        item(&at(&p, "implies"), j),
                        format!("unknown hypothesis '{k}'"),
                    ),
                }
            }
            self.prog.hypotheses.push(Hypothesis {
                key,
                statement,
                rule: Rule::Blocks { run, steps, cond },
                implies,
            });
        }
        // A cycle among implies.
        let n = self.prog.hypotheses.len();
        let mut reach = vec![vec![false; n]; n];
        for (i, h) in self.prog.hypotheses.iter().enumerate() {
            for &t in &h.implies {
                if t < n {
                    reach[i][t] = true;
                }
            }
        }
        for k in 0..n {
            for a in 0..n {
                for c in 0..n {
                    if reach[a][k] && reach[k][c] {
                        reach[a][c] = true;
                    }
                }
            }
        }
        if (0..n).any(|a| reach[a][a]) {
            self.error("hypotheses", "a cycle among implies");
        }
    }

    fn properties(&mut self, m: &Map<String, Value>) {
        for (i, v) in self.array(m, "", "properties").iter().enumerate() {
            let p = item("properties", i);
            let Some(o) = self.object(v, &p, &["name", "always", "converge", "ends_by", "needs"])
            else {
                continue;
            };
            let name = self.required(o, &p, "name").to_string();
            self.scope(None, None, false);
            let kind = if o.contains_key("always") {
                let c = self.cond(o, &p, "always").unwrap_or(CExpr::Const(1));
                PropKind::Always(c)
            } else if o.contains_key("converge") {
                let c = self.cond(o, &p, "converge").unwrap_or(CExpr::Const(1));
                let mut ends_by = Vec::new();
                for (j, e) in self.array(o, &p, "ends_by").iter().enumerate() {
                    let ep = item(&at(&p, "ends_by"), j);
                    let Some(eo) = self.object(e, &ep, &["name", "value"]) else {
                        continue;
                    };
                    let en = self.required(eo, &ep, "name").to_string();
                    let ev = self.required(eo, &ep, "value");
                    self.at_field(&at(&ep, "value"));
                    let r = parse_expr(ev)
                        .map_err(|e| (e.column - 1, e.reason))
                        .and_then(|e| self.expr(&e, None));
                    match r {
                        Ok((x, t)) => ends_by.push((en, x, t)),
                        Err(e) => self.at_col(&at(&ep, "value"), e),
                    }
                }
                PropKind::Converge { holds: c, ends_by }
            } else {
                self.error(&p, "expected always or converge");
                continue;
            };
            let mut needs = Vec::new();
            for (j, x) in self.array(o, &p, "needs").iter().enumerate() {
                let a = x.as_str().unwrap_or("");
                match self
                    .sk
                    .actors
                    .iter()
                    .position(|y| y.name == a && y.optional)
                {
                    Some(k) => needs.push(k),
                    None => self.error(
                        item(&at(&p, "needs"), j),
                        format!("'{a}' is not an optional actor"),
                    ),
                }
            }
            self.prog.properties.push(Property { name, kind, needs });
        }
    }

    fn scenarios(&mut self) {
        let sk = self.sk;
        for (i, s) in sk.scenarios.iter().enumerate() {
            let p = item("scenarios", i);
            if !self.prog.properties.iter().any(|x| x.name == s.property) {
                self.error(
                    at(&p, "property"),
                    format!("unknown property '{}'", s.property),
                );
            }
            for (j, f) in s.faults.iter().enumerate() {
                if !sk.faults.iter().any(|x| x.name == *f) {
                    self.error(item(&at(&p, "faults"), j), format!("unknown fault '{f}'"));
                }
            }
            for (j, a) in s.actors.iter().enumerate() {
                if !sk.actors.iter().any(|x| x.name == *a && x.optional) {
                    self.error(
                        item(&at(&p, "actors"), j),
                        format!("'{a}' is not an optional actor"),
                    );
                }
            }
            // Without them the property could hold for want of anything to check.
            let property = self.prog.properties.iter().find(|x| x.name == s.property);
            for k in property.map(|x| x.needs.clone()).unwrap_or_default() {
                let name = &sk.actors[k].name;
                if !s.actors.contains(name) {
                    self.error(
                        at(&p, "actors"),
                        format!("the property '{}' needs the actor '{name}'", s.property),
                    );
                }
            }
        }
    }

    /// Index display names: text and {n} only.
    fn index_shows(&mut self) {
        let sk = self.sk;
        for (i, x) in sk.indexes.iter().enumerate() {
            let mut out = Vec::new();
            for p in &x.show.0 {
                match p {
                    Piece::Text(s) => out.push(CPiece::Text(s.clone())),
                    Piece::Hole(e) if matches!(&e.kind, ExprKind::Name(n) if n == "n") => {
                        out.push(CPiece::Number)
                    }
                    _ => self.error(
                        at(&item("index", i), "show"),
                        "an index's show holds text and {n} only",
                    ),
                }
            }
            self.prog.index_show.push(CTemplate(out));
        }
    }

    fn texts(&mut self, m: &Map<String, Value>) {
        let sk = self.sk;
        self.index_shows();
        for (i, a) in sk.actors.iter().enumerate() {
            self.scope(None, a.per, false);
            let t = self.template_at(&at(&item("actors", i), "title"), &a.title);
            self.prog.actor_titles.push(t);
        }
        self.scope(None, None, false);
        let describe = match m.get("describe").and_then(Value::as_str) {
            Some(s) => s,
            None => {
                self.error("", "missing field 'describe'");
                ""
            }
        };
        self.prog.describe = self.template_at("describe", describe);
        // The report's size: text and parameters.
        match parse_template(&sk.report.size) {
            Ok(t) => {
                let mut out = Vec::new();
                for p in &t.0 {
                    match p {
                        Piece::Text(s) => out.push(CPiece::Text(s.clone())),
                        Piece::Hole(Expr {
                            kind: ExprKind::Name(n),
                            ..
                        }) if sk.params.iter().any(|x| x.name == *n) => out.push(CPiece::Param(
                            sk.params.iter().position(|x| x.name == *n).unwrap_or(0),
                        )),
                        _ => self.error("report.size", "the size holds text and parameters only"),
                    }
                }
                self.prog.report_size = CTemplate(out);
            }
            Err(e) => self.at_col("report.size", (e.column - 1, e.reason)),
        }
    }

    /// A variable named like a value, a hole or another declaration would be resolved
    /// silently in place of the other: refused.
    fn clashes(&mut self, m: &Map<String, Value>) {
        let sk = self.sk;
        let mut values: Vec<(String, String)> = Vec::new(); // name, what it is
        for e in &sk.enums {
            for v in &e.values {
                values.push((v.clone(), format!("a value of enum '{}'", e.name)));
            }
        }
        for p in &sk.phases {
            for v in &p.values {
                values.push((v.clone(), format!("a value of phase '{}'", p.name)));
            }
        }
        for h in sk.holes.iter().filter(|h| !h.flag) {
            for v in &h.options {
                values.push((v.clone(), format!("an option of hole '{}'", h.name)));
            }
        }
        for h in &sk.holes {
            values.push((h.name.clone(), "a hole".into()));
        }
        let mut vars: Vec<(String, String)> = Vec::new(); // name, path
        for (i, v) in sk.state.iter().enumerate() {
            vars.push((v.name.clone(), at(&item("state", i), "name")));
        }
        for (i, v) in sk.phases.iter().enumerate() {
            vars.push((v.name.clone(), at(&item("phases", i), "name")));
        }
        for (i, h) in self.heads.iter().enumerate() {
            for (j, (n, _)) in h.locals.iter().enumerate() {
                vars.push((
                    n.clone(),
                    at(&item(&at(&item("runs", i), "locals"), j), "name"),
                ));
            }
        }
        for (i, (n, _)) in self.derived.iter().enumerate() {
            vars.push((n.clone(), at(&item("derived", i), "name")));
        }
        for (n, path) in &vars {
            if let Some((_, what)) = values.iter().find(|(v, _)| v == n) {
                self.error(path.clone(), format!("'{n}' is also {what}"));
            }
        }
        // Hypothesis keys: unique among every name of the file.
        let mut names: Vec<(String, String)> = values;
        for (n, _) in &vars {
            names.push((n.clone(), "a variable".into()));
        }
        for h in &self.heads {
            names.push((h.name.clone(), "a run".into()));
        }
        for x in &sk.indexes {
            names.push((x.name.clone(), "an index".into()));
        }
        for x in &sk.enums {
            names.push((x.name.clone(), "an enum".into()));
        }
        for x in &sk.actors {
            names.push((x.name.clone(), "an actor".into()));
        }
        for x in &sk.faults {
            names.push((x.name.clone(), "a fault".into()));
        }
        for x in &sk.params {
            names.push((x.name.clone(), "a parameter".into()));
        }
        let list = self.array(m, "", "hypotheses");
        for (i, h) in list.iter().enumerate() {
            let k = h.get("key").and_then(Value::as_str).unwrap_or("");
            if let Some((_, what)) = names.iter().find(|(n, _)| n == k) {
                self.error(
                    at(&item("hypotheses", i), "key"),
                    format!("'{k}' is also the name of {what}"),
                );
            }
        }
    }

    /// Checks on the runs for each valid design: a step whose `if` no design meets, a
    /// program that is empty in some design, a phase-bound run whose `end` stays in its
    /// phase.
    fn run_checks(&mut self, m: &Map<String, Value>) {
        let sk = self.sk;
        let designs = sk.designs.clone();
        let runs = self.array(m, "", "runs");
        for (i, v) in runs.iter().enumerate() {
            let p = item("runs", i);
            let Some(o) = v.as_object() else { continue };
            let steps = o
                .get("steps")
                .and_then(Value::as_array)
                .map_or(&[][..], |v| v);
            // The `if` of each step, parsed; `None`: no `if`, or an `end_if`.
            let ifs: Vec<(bool, Option<Expr>)> = steps
                .iter()
                .map(|s| {
                    let is_step = !s.get("end_if").is_some();
                    let c = s
                        .get("if")
                        .and_then(Value::as_str)
                        .and_then(|x| parse_expr(x).ok());
                    (is_step, c)
                })
                .collect();
            for (j, (is_step, c)) in ifs.iter().enumerate() {
                if let (true, Some(c)) = (is_step, c)
                    && !designs.is_empty()
                    && designs
                        .iter()
                        .all(|d| hole_tri(c, &sk.holes, d) == Some(false))
                {
                    self.error(
                        at(&item(&at(&p, "steps"), j), "if"),
                        "no valid design runs this step",
                    );
                }
            }
            if let Some(d) = designs.iter().find(|d| {
                !ifs.iter().any(|(is_step, c)| {
                    *is_step
                        && c.as_ref()
                            .is_none_or(|c| hole_tri(c, &sk.holes, d) != Some(false))
                })
            }) {
                let code = sk.code(d);
                let design = if code.is_empty() || *d == sk.as_built() {
                    "the design as built".to_string()
                } else {
                    format!("design {code}")
                };
                self.error(&p, format!("an empty program in {design}"));
            }
            if let Some((phase, value)) = self.heads.get(i).and_then(|h| h.phase) {
                self.end_leaves(o, &p, phase, value);
            }
        }
    }

    fn end_leaves(&mut self, o: &Map<String, Value>, p: &str, phase: usize, value: u8) {
        let sk = self.sk;
        let name = &sk.phases[phase].name;
        let bound = &sk.phases[phase].values[usize::from(value)];
        let mut leaves = false;
        for s in o
            .get("end")
            .and_then(Value::as_array)
            .map_or(&[][..], |v| v)
        {
            let Some(Ok(Stmt::Assign {
                target,
                index: Some(ix),
                value,
            })) = s.as_str().map(parse_stmt)
            else {
                continue;
            };
            if target != *name || !matches!(ix.kind, ExprKind::SelfIdx) {
                continue;
            }
            let mut out = Vec::new();
            if literals(&value, &mut out) && !out.iter().any(|x| x == bound) {
                leaves = true;
            }
        }
        if !leaves {
            self.error(
                at(p, "end"),
                format!("the run's end does not leave the phase {bound}: set {name}[self] to another value"),
            );
        }
    }
}

/// The values a phase assignment can take, when they are all literals.
fn literals(e: &Expr, out: &mut Vec<String>) -> bool {
    match &e.kind {
        ExprKind::Name(n) => {
            out.push(n.clone());
            true
        }
        ExprKind::Cond(_, a, b) => literals(a, out) && literals(b, out),
        _ => false,
    }
}
