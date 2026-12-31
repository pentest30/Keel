//! Compiling a library (`format: 2`, docs/sketch-format.md, section 16): stores, state,
//! and the elements a design is made of. Nothing here names an element.
//!
//! The expressions, statements and texts are those of the sketches, compiled by the same
//! `Compiler`; this module adds what only a library declares, and its checks. What fails
//! at each step is deduced when a design is linked (`crate::library`).

use super::super::{CheckError, Ctx, Enum, Param, Report, Sketch, Ty, Var, parse_type};
use super::{Compiler, E, Expr, at, b, col, item, order};
use crate::sketch_file::ir::*;
use crate::sketch_file::{Hole, Index};
use crate::sketch_lang::{BinOp, ExprKind, Grammar, Stmt, parse_binding, parse_stmt_in};
use serde_json::{Map, Value};
use std::collections::BTreeSet;

/// The variables the engine keeps for each operation, before those of the file: how the
/// request stands, and the step it is at.
pub(crate) const REQUEST: usize = 0;
pub(crate) const POSITION: usize = 1;
const REQUEST_VALUES: [&str; 5] = ["running", "completed", "rejected", "failed", "crashed"];
pub(crate) const RUNNING: u8 = 0;
pub(crate) const COMPLETED: u8 = 1;
pub(crate) const FAILED: u8 = 3;
pub(crate) const CRASHED: u8 = 4;

/// Names with a meaning of their own.
const RESERVED: &[&str] = &[
    "request",
    "running",
    "completed",
    "rejected",
    "failed",
    "crashed",
    "zero",
    "one",
    "many",
    "label",
    "done",
    "lost",
    "nothing_done",
    "facts",
    "authority",
    "self",
    "none",
    "new",
    "true",
    "false",
    "sum",
    "more",
];

/// What a library adds to the scope of an expression.
#[derive(Default)]
pub(super) struct Scope {
    /// The parameters of the element being compiled, as holes.
    params: Vec<(String, usize)>,
    constants: Vec<Constant>,
    /// Per derived value: it has one value per operation.
    per_op: Vec<bool>,
    defs: Vec<String>,
    /// Per state variable: the key constant within which its ordinals are numbered.
    within: Vec<Option<usize>>,
    /// The words of the engine the text being compiled may use.
    given: Vec<Given>,
}

impl Scope {
    pub(super) fn given(&self, n: &str) -> Option<Given> {
        let g = match n {
            "label" => Given::Label,
            "done" => Given::Done,
            "lost" => Given::Lost,
            _ => return None,
        };
        self.given.contains(&g).then_some(g)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Constant {
    pub name: String,
    pub per_op: bool,
    pub key: bool,
}

/// Where a variable is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    Store(usize),
    /// The store of the design's authority: any operation may write it.
    Authority,
    /// For the properties only: no program can read it.
    Facts,
    /// The engine's own.
    Engine,
}

#[derive(Clone, Debug)]
pub(crate) struct Store {
    pub name: String,
    pub refuses: Option<CExpr>,
    pub outcome_known: Option<CExpr>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Then {
    Stop,
    Leave,
    Ignore,
}

/// What a program does with an error.
#[derive(Clone, Debug)]
pub(crate) struct Reaction {
    pub when: Option<CExpr>,
    pub act: Vec<CStmt>,
    pub then: Then,
    pub loses: Option<String>,
    pub text: Option<CTemplate>,
    pub unknown: Option<CTemplate>,
}

#[derive(Clone, Debug)]
pub(crate) struct Write {
    pub cond: Option<CExpr>,
    pub name: String,
    /// It goes with the transaction, and never fails alone.
    pub always: bool,
    pub act: Vec<CStmt>,
}

/// The store of an operation, or the one a step asks, when it is `authority`: the store the
/// design's authority names, known when a design is linked.
pub(crate) const AUTHORITY: usize = usize::MAX;

#[derive(Clone, Debug)]
pub(crate) struct Operation {
    pub store: usize,
    pub act: Vec<CStmt>,
    pub writes: Vec<Write>,
    pub on_write_error: Vec<Reaction>,
    pub refuses: Option<CExpr>,
    pub outcome_known: Option<CExpr>,
    pub on_error: Vec<Reaction>,
}

/// The texts of the deduced steps.
#[derive(Clone, Debug, Default)]
pub(crate) struct Texts {
    pub refused: Option<CTemplate>,
    pub unknown: Option<CTemplate>,
    pub lost_ack: Option<CTemplate>,
    pub crash: Option<CTemplate>,
}

#[derive(Clone, Debug)]
pub(crate) struct Outcome {
    pub when: Option<CExpr>,
    /// Once per operation, which the outcome reads as bound variable 0.
    pub each: bool,
    pub asks: Option<usize>,
    pub operations: Vec<Operation>,
    /// Sets the request.
    pub act: Vec<CStmt>,
    pub label: CTemplate,
    pub fair: bool,
    pub loses: Option<String>,
    pub text: Texts,
}

/// The first case that holds is taken, with every outcome of it that holds.
#[derive(Clone, Debug)]
pub(crate) struct CaseOf {
    pub when: Option<CExpr>,
    pub outcomes: Vec<Outcome>,
}

#[derive(Clone, Debug)]
pub(crate) struct Element {
    pub name: String,
    /// Each parameter, and its hole.
    pub params: Vec<(String, usize)>,
    /// Values read before the step.
    pub lets: Vec<(usize, CExpr)>,
    pub guard: Option<CExpr>,
    pub cases: Vec<CaseOf>,
    pub text: Texts,
    /// How many `let`s it binds.
    pub slots: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Primitive,
    Client,
    Other,
}

/// A library compiled for one number of operations.
#[derive(Clone, Debug)]
pub(crate) struct Compiled {
    pub sk: Sketch,
    /// The first slot of each variable.
    pub slots: Vec<usize>,
    pub settings: Vec<(String, usize)>,
    pub hypotheses: Vec<(String, usize)>,
    pub constants: Vec<Constant>,
    pub places: Vec<Place>,
    pub within: Vec<Option<usize>>,
    pub stores: Vec<Store>,
    pub defs: Vec<Vec<CStmt>>,
    pub primitives: Vec<Element>,
    pub workers: Vec<Element>,
    pub consumer: Vec<Element>,
    pub client: Vec<Element>,
    pub environment: Vec<Element>,
    /// Every documented loss an outcome or a reaction names.
    pub losses: Vec<String>,
}

const TOP: &[&str] = &[
    "format",
    "library",
    "index",
    "enums",
    "constants",
    "settings",
    "hypotheses",
    "stores",
    "state",
    "derived",
    "defs",
    "primitives",
    "workers",
    "consumer",
    "client",
    "environment",
];

const LEAF: &[&str] = &[
    "when",
    "for",
    "asks",
    "operations",
    "do",
    "label",
    "fair",
    "loses",
    "text",
];

fn flag(name: String) -> Hole {
    Hole {
        name,
        flag: true,
        options: vec!["off".into(), "on".into()],
        as_built: 0,
        within: vec![vec![true; 2]; 2],
    }
}

/// Compiles the library `v` for `ops` operations. The errors do not depend on `ops`.
pub(crate) fn compile(v: &Value, ops: usize) -> Result<Compiled, Vec<CheckError>> {
    let mut c = Ctx::default();
    let empty = Map::new();
    let m = c.object(v, "", TOP).unwrap_or(&empty);
    match m.get("format").and_then(Value::as_u64) {
        Some(2) => {}
        _ => c.error("format", "expected 2: the format of a library"),
    }
    let name = c.string(m, "", "library", true).unwrap_or_default();
    let mut indexes = Vec::new();
    for (i, v) in c.array(m, "", "index").iter().enumerate() {
        let p = item("index", i);
        let Some(o) = c.object(v, &p, &["name", "show"]) else {
            continue;
        };
        let name = c.string(o, &p, "name", true).unwrap_or_default();
        let show = c
            .string(o, &p, "show", false)
            .unwrap_or_else(|| format!("{name}{{n}}"));
        let show = c.template(&at(&p, "show"), &show);
        indexes.push(Index {
            name,
            param: 0,
            symmetric: false,
            show,
        });
    }
    if indexes.len() != 1 {
        c.error("index", "a library has one index: the operations");
        return Err(c.errs);
    }
    let values: Vec<String> = REQUEST_VALUES.map(String::from).to_vec();
    let mut enums = vec![Enum {
        name: "request".into(),
        shown: values.clone(),
        values,
    }];
    enums.extend(c.enums(m));

    // Constants, settings, hypotheses, stores.
    let mut constants: Vec<Constant> = Vec::new();
    for (i, v) in c.array(m, "", "constants").iter().enumerate() {
        let p = item("constants", i);
        let Some(o) = c.object(v, &p, &["name", "type"]) else {
            continue;
        };
        let name = c.string(o, &p, "name", true).unwrap_or_default();
        let ty = c.string(o, &p, "type", true).unwrap_or_default();
        let (per_op, of) = match ty.split_once("->") {
            Some((i, t)) if i.trim() == indexes[0].name => (true, t.trim()),
            Some((i, _)) => {
                c.error(at(&p, "type"), format!("unknown index '{}'", i.trim()));
                continue;
            }
            None => (false, ty.trim()),
        };
        let key = match of {
            "number" => false,
            "key" if per_op => true,
            _ => {
                c.error(at(&p, "type"), "a constant is a number, or a key per index");
                continue;
            }
        };
        constants.push(Constant { name, per_op, key });
    }
    let mut holes: Vec<Hole> = Vec::new();
    let mut named = |c: &mut Ctx, key: &str| -> Vec<(String, usize)> {
        let names = c.strings(m, "", key);
        let from = holes.len();
        holes.extend(names.iter().cloned().map(flag));
        names.into_iter().zip(from..).collect()
    };
    let settings = named(&mut c, "settings");
    let hypotheses = named(&mut c, "hypotheses");
    let store_names: Vec<String> = c
        .array(m, "", "stores")
        .iter()
        .enumerate()
        .filter_map(|(i, v)| {
            let p = item("stores", i);
            let o = c.object(v, &p, &["name", "refuses", "outcome_known"])?;
            c.string(o, &p, "name", true)
        })
        .collect();

    // The state: the engine's variables, then the file's.
    let status = Ty::Arr(0, Box::new(Ty::Enum(0)));
    let mut state = vec![
        Var {
            name: "request".into(),
            ty: status,
        },
        Var {
            name: "(position)".into(),
            ty: Ty::Arr(0, Box::new(Ty::Count)),
        },
    ];
    let mut places = vec![Place::Engine; 2];
    let mut within = vec![None; 2];
    for (i, v) in c.array(m, "", "state").iter().enumerate() {
        let p = item("state", i);
        let Some(o) = c.object(v, &p, &["name", "type", "in", "per"]) else {
            continue;
        };
        let name = c.string(o, &p, "name", true).unwrap_or_default();
        let ty = c.string(o, &p, "type", true).unwrap_or_default();
        let ty = match ty.split_once("->") {
            Some((i, t)) if i.trim() == indexes[0].name && t.trim() == "count" => {
                Ok(Ty::Arr(0, Box::new(Ty::Count)))
            }
            _ => parse_type(&ty, &indexes, &enums),
        };
        let ty = match ty {
            Ok(t @ Ty::Arr(..)) => t,
            Ok(_) => {
                c.error(at(&p, "type"), "a variable has one value per operation");
                continue;
            }
            Err(e) => {
                c.error(at(&p, "type"), e);
                continue;
            }
        };
        let place = match c.string(o, &p, "in", true).as_deref() {
            Some("facts") => Place::Facts,
            Some("authority") => Place::Authority,
            Some(s) => match store_names.iter().position(|x| x == s) {
                Some(k) => Place::Store(k),
                None => {
                    c.error(at(&p, "in"), format!("unknown store '{s}'"));
                    continue;
                }
            },
            None => continue,
        };
        let per = c.string(o, &p, "per", false).and_then(|k| {
            let found = constants.iter().position(|x| x.key && x.name == k);
            if found.is_none() {
                c.error(
                    at(&p, "per"),
                    format!("'{k}' is not a constant of type key"),
                );
            }
            found
        });
        state.push(Var { name, ty });
        places.push(place);
        within.push(per);
    }

    // The parameters of every element, so that each is a hole of the sketch.
    let mut params: Vec<Vec<(String, usize)>> = Vec::new();
    let mut elements: Vec<(&'static str, Kind, String, &Value)> = Vec::new();
    for (key, kind) in [
        ("primitives", Kind::Primitive),
        ("workers", Kind::Other),
        ("consumer", Kind::Other),
        ("client", Kind::Client),
        ("environment", Kind::Other),
    ] {
        match m.get(key) {
            Some(Value::Array(a)) => {
                for (i, v) in a.iter().enumerate() {
                    elements.push((key, kind, item(key, i), v));
                }
            }
            Some(v) => elements.push((key, kind, key.to_string(), v)),
            None => {}
        }
    }
    for (_, _, p, v) in &elements {
        let Some(o) = v.as_object() else {
            params.push(Vec::new());
            continue;
        };
        let element = o.get("name").and_then(Value::as_str).unwrap_or("");
        let names = c.strings(o, p, "params");
        c.unique(&at(p, "params"), names.iter().map(String::as_str));
        params.push(
            names
                .into_iter()
                .map(|n| {
                    holes.push(flag(format!("{element}.{n}")));
                    (n, holes.len() - 1)
                })
                .collect(),
        );
    }

    names_once(&mut c, m, &enums, &constants, &state, &params);

    let mut sk = Sketch {
        name,
        params: vec![Param {
            name: indexes[0].name.clone(),
            min: ops,
            max: ops,
            default: ops,
        }],
        max_states: 0,
        indexes,
        enums,
        phases: Vec::new(),
        state,
        holes,
        constraints: Vec::new(),
        actors: Vec::new(),
        faults: Vec::new(),
        scenarios: Vec::new(),
        report: Report::default(),
        designs: Vec::new(),
        program: Program::default(),
    };
    let mut errs = c.errs;
    let mut out = Compiled {
        sk: sk.clone(),
        slots: Vec::new(),
        settings,
        hypotheses,
        constants: constants.clone(),
        places,
        within: within.clone(),
        stores: Vec::new(),
        defs: Vec::new(),
        primitives: Vec::new(),
        workers: Vec::new(),
        consumer: Vec::new(),
        client: Vec::new(),
        environment: Vec::new(),
        losses: Vec::new(),
    };
    let mut c = Compiler::new(&sk, &mut errs, &[]);
    c.grammar = Grammar::Library;
    c.lib.constants = constants;
    c.lib.within = within;
    c.layout(&empty);
    c.index_shows();
    c.derived_values(m);
    c.stores(m, &mut out);
    c.defs(m, &mut out);
    for ((key, kind, path, v), params) in elements.into_iter().zip(params) {
        let Some(e) = c.element(v, &path, kind, params, &store_names, &mut out.losses) else {
            continue;
        };
        c.check(&e, &path, kind, &out.places, &out.defs, &store_names);
        let list = match key {
            "primitives" => &mut out.primitives,
            "workers" => &mut out.workers,
            "consumer" => &mut out.consumer,
            "client" => &mut out.client,
            _ => &mut out.environment,
        };
        if list.iter().any(|x| x.name == e.name) {
            c.error(at(&path, "name"), format!("'{}' declared twice", e.name));
        }
        list.push(e);
    }
    out.slots = std::mem::take(&mut c.state_slot);
    let program = std::mem::take(&mut c.prog);
    if !errs.is_empty() {
        return Err(errs);
    }
    sk.program = program;
    out.sk = sk;
    Ok(out)
}

/// A name declared twice, or that already means something, would be read silently in place
/// of the other: refused.
fn names_once(
    c: &mut Ctx,
    m: &Map<String, Value>,
    enums: &[Enum],
    constants: &[Constant],
    state: &[Var],
    params: &[Vec<(String, usize)>],
) {
    let mut seen: Vec<String> = Vec::new();
    let mut once = |c: &mut Ctx, path: String, n: &str| {
        if RESERVED.contains(&n) {
            c.error(path, format!("'{n}' has a meaning of its own"));
        } else if seen.iter().any(|x| x == n) {
            c.error(path, format!("'{n}' declared twice"));
        } else {
            seen.push(n.to_string());
        }
    };
    let mut values: Vec<&str> = Vec::new();
    for e in &enums[1..] {
        for v in &e.values {
            // Two enums may share a value: the type expected says which.
            if !values.contains(&v.as_str()) && !REQUEST_VALUES.contains(&v.as_str()) {
                once(c, "enums".into(), v);
                values.push(v);
            }
        }
    }
    for x in constants {
        once(c, "constants".into(), &x.name);
    }
    for key in ["settings", "hypotheses"] {
        for n in c.strings(m, "", key) {
            once(c, key.into(), &n);
        }
    }
    for v in &state[2..] {
        once(c, "state".into(), &v.name);
    }
    for (i, v) in c.array(m, "", "derived").iter().enumerate() {
        let n = v.get("name").and_then(Value::as_str).unwrap_or("");
        once(c, at(&item("derived", i), "name"), n);
    }
    for (n, _) in params.iter().flatten() {
        if RESERVED.contains(&n.as_str()) || seen.iter().any(|x| x == n) {
            c.error("params", format!("'{n}' is also declared by the library"));
        }
    }
}

impl Compiler<'_> {
    /// A name only a library has.
    pub(super) fn library_name(&mut self, e: &Expr, n: &str) -> E<Option<(CExpr, Ty)>> {
        if let Some((_, h)) = self.lib.params.iter().find(|(x, _)| x == n) {
            return Ok(Some((CExpr::Hole(*h), Ty::Bool)));
        }
        if let Some(k) = self.lib.constants.iter().position(|x| x.name == n) {
            if self.lib.constants[k].per_op {
                return Err((col(e), format!("'{n}' is an array: read it with [index]")));
            }
            return Ok(Some((num(NExpr::Param(k, None)), Ty::Num)));
        }
        if let Some(k) = self.derived.iter().position(|(x, _)| x == n)
            && self.lib.per_op[k]
        {
            return Err((col(e), format!("'{n}' is an array: read it with [index]")));
        }
        if n == "nothing_done" && self.lib.given.contains(&Given::Done) {
            return Ok(Some((CExpr::NothingDone, Ty::Bool)));
        }
        let count = ["zero", "one", "many"].iter().position(|x| *x == n);
        Ok(count.map(|v| (CExpr::Const(v as u8), Ty::Count)))
    }

    /// `quantity[e]`, `available[e]`: a constant or a derived value of one operation.
    pub(super) fn library_index(&mut self, n: &str, i: &Expr) -> E<Option<(CExpr, Ty)>> {
        if let Some(k) = self
            .lib
            .constants
            .iter()
            .position(|x| x.name == n && x.per_op)
        {
            let ix = self.index_value(i, 0)?;
            return Ok(Some(if self.lib.constants[k].key {
                (CExpr::Key(k, b(ix)), Ty::Key)
            } else {
                (num(NExpr::Param(k, Some(ix))), Ty::Num)
            }));
        }
        if let Some(k) = self.derived.iter().position(|(x, _)| x == n)
            && self.lib.per_op.get(k) == Some(&true)
        {
            let ix = self.index_value(i, 0)?;
            return Ok(Some((
                CExpr::DerivedAt(k, b(ix)),
                self.derived[k].1.clone(),
            )));
        }
        Ok(None)
    }

    /// An order between two counts or two numbers.
    pub(super) fn compared(&mut self, op: BinOp, x: &Expr, y: &Expr) -> E<Option<CExpr>> {
        if self.grammar == Grammar::Sketch {
            return Ok(None);
        }
        let (Ok((xc, tx)), Ok((yc, ty))) = (self.expr(x, None), self.expr(y, None)) else {
            return Ok(None);
        };
        match (tx, ty) {
            (Ty::Num, Ty::Num) => Ok(Some(CExpr::NumCmp(
                order(op),
                Box::new(number(xc)),
                Box::new(number(yc)),
            ))),
            (Ty::Count, Ty::Count) => Ok(Some(CExpr::Cmp(order(op), b(xc), b(yc)))),
            (Ty::Num | Ty::Count, _) | (_, Ty::Num | Ty::Count) => Err((
                col(x),
                "a number is compared with a number, a count with a count".into(),
            )),
            _ => Ok(None),
        }
    }

    /// The sum or the difference of two numbers.
    pub(super) fn added(&mut self, op: BinOp, x: &Expr, y: &Expr) -> E<Option<CExpr>> {
        if self.grammar == Grammar::Sketch {
            return Ok(None);
        }
        let Ok((xc, Ty::Num)) = self.expr(x, None) else {
            return Ok(None);
        };
        let yc = self.numeric(y)?;
        let xc = Box::new(number(xc));
        Ok(Some(num(if op == BinOp::Union {
            NExpr::Add(xc, Box::new(yc))
        } else {
            NExpr::Sub(xc, Box::new(yc))
        })))
    }

    fn numeric(&mut self, e: &Expr) -> E<NExpr> {
        match self.expr(e, None)? {
            (x, Ty::Num) => Ok(number(x)),
            (_, t) => Err((
                col(e),
                format!("expected a number, found {}", super::ty_name(self.sk, &t)),
            )),
        }
    }

    pub(super) fn library_expr(&mut self, e: &Expr) -> E<(CExpr, Ty)> {
        match &e.kind {
            ExprKind::More(x) => match self.expr(x, Some(&Ty::Count))? {
                (c, Ty::Count) => Ok((CExpr::More(b(c)), Ty::Count)),
                _ => Err((col(x), "more(x) needs a count".into())),
            },
            ExprKind::Sum {
                var,
                index,
                cond,
                body,
            } => {
                let i = self.index_named(e, index)?;
                self.env.push((var.clone(), Ty::Idx(i)));
                let cond = cond.as_ref().map(|c| self.boolean(c)).transpose();
                let body = self.numeric(body);
                self.env.pop();
                let (cond, body) = (cond?, body?);
                let body = match cond {
                    Some(c) => NExpr::If(c, Box::new(body)),
                    None => body,
                };
                Ok((num(NExpr::Sum(Box::new(body))), Ty::Num))
            }
            _ => Err((col(e), "not an expression of a library".into())),
        }
    }

    /// `tell(self)`.
    pub(super) fn call(&mut self, name: &str, arg: &Expr) -> E<CStmt> {
        let Some(k) = self.lib.defs.iter().position(|d| d == name) else {
            return Err((0, format!("unknown statement '{name}'")));
        };
        Ok(CStmt::Call(k, self.index_value(arg, 0)?))
    }

    /// `rank[self] = new`: above the ordinals it is numbered with.
    pub(super) fn new_ordinal(&mut self, target: &str, i: &Expr) -> E<CStmt> {
        let Some(k) = self.sk.state.iter().position(|v| v.name == target) else {
            return Err((0, format!("unknown array '{target}'")));
        };
        let ord = Ty::Arr(0, Box::new(Ty::Ordinal));
        let opt = Ty::Arr(0, Box::new(Ty::Opt(Box::new(Ty::Ordinal))));
        let ty = &self.sk.state[k].ty;
        if *ty != ord && *ty != opt {
            return Err((0, "new is an ordinal: assign it to an ordinal".into()));
        }
        let index = self.index_value(i, 0)?;
        let new = CExpr::NewIn(k, b(index.clone()));
        Ok(CStmt::Set(
            Target::Arr {
                base: self.state_slot[k],
                index,
                by_set: false,
            },
            if *ty == opt { CExpr::Wrap(b(new)) } else { new },
        ))
    }

    fn derived_values(&mut self, m: &Map<String, Value>) {
        for (i, v) in self.array(m, "", "derived").iter().enumerate() {
            let p = item("derived", i);
            let Some(o) = self.object(v, &p, &["name", "for", "value"]) else {
                continue;
            };
            let name = self.required(o, &p, "name").to_string();
            let value = self.required(o, &p, "value");
            self.scope(None, None, false);
            let per_op = self.bound(o, &p);
            self.at_field(&at(&p, "value"));
            let r = super::parse_expr_in(self.grammar, value)
                .map_err(|e| (e.column - 1, e.reason))
                .and_then(|e| self.expr(&e, None));
            match r {
                Ok((x, t)) => {
                    self.prog.derived.push(x);
                    self.derived.push((name, t));
                    self.lib.per_op.push(per_op);
                }
                Err(e) => self.at_col(&at(&p, "value"), e),
            }
        }
    }

    /// Binds the variable of `for`, if there is one.
    fn bound(&mut self, o: &Map<String, Value>, path: &str) -> bool {
        let Some(f) = self.str_of(o, path, "for") else {
            return false;
        };
        match parse_binding(f) {
            Ok((v, i)) if i == self.sk.indexes[0].name => {
                self.env.push((v, Ty::Idx(0)));
                true
            }
            Ok((_, i)) => {
                self.error(at(path, "for"), format!("unknown index '{i}'"));
                false
            }
            Err(e) => {
                self.error(at(path, "for"), e.to_string());
                false
            }
        }
    }

    fn stores(&mut self, m: &Map<String, Value>, out: &mut Compiled) {
        let list = self.array(m, "", "stores");
        for (i, v) in list.iter().enumerate() {
            let p = item("stores", i);
            let Some(o) = v.as_object() else { continue };
            self.scope(None, None, false);
            let name = self.required(o, &p, "name").to_string();
            if name == "facts" || name == "authority" {
                self.error(at(&p, "name"), format!("'{name}' has a meaning of its own"));
            }
            if out.stores.iter().any(|s| s.name == name) {
                self.error(at(&p, "name"), format!("'{name}' declared twice"));
            }
            let refuses = self.cond(o, &p, "refuses");
            let outcome_known = self.cond(o, &p, "outcome_known");
            for (key, c) in [("refuses", &refuses), ("outcome_known", &outcome_known)] {
                if c.as_ref().is_some_and(|c| !self.vars(c).is_empty()) {
                    self.error(at(&p, key), "a store answers the same in every state");
                }
            }
            out.stores.push(Store {
                name,
                refuses,
                outcome_known,
            });
        }
    }

    fn defs(&mut self, m: &Map<String, Value>, out: &mut Compiled) {
        for (i, v) in self.array(m, "", "defs").iter().enumerate() {
            let p = item("defs", i);
            let Some(o) = self.object(v, &p, &["def", "do"]) else {
                continue;
            };
            self.scope(None, None, false);
            let head = self.required(o, &p, "def").to_string();
            let parsed = head
                .strip_suffix(')')
                .and_then(|h| h.split_once('('))
                .and_then(|(n, a)| Some((n.trim().to_string(), parse_binding(a).ok()?)));
            let Some((name, (var, index))) = parsed else {
                self.error(at(&p, "def"), "expected name(e in <index>)");
                continue;
            };
            if index != self.sk.indexes[0].name {
                self.error(at(&p, "def"), format!("unknown index '{index}'"));
            }
            if self.lib.defs.contains(&name) {
                self.error(at(&p, "def"), format!("'{name}' declared twice"));
            }
            self.env.push((var, Ty::Idx(0)));
            // Declared after its body is read: a list cannot call itself.
            let act = self.stmts(o, &p, "do");
            if !self.lets.is_empty() {
                self.error(at(&p, "do"), "no let in a named list of statements");
            }
            self.lib.defs.push(name);
            out.defs.push(act);
        }
    }

    fn element(
        &mut self,
        v: &Value,
        path: &str,
        kind: Kind,
        params: Vec<(String, usize)>,
        stores: &[String],
        losses: &mut Vec<String>,
    ) -> Option<Element> {
        let mut allowed = vec!["name", "params", "let", "guard", "cases", "outcomes"];
        allowed.extend(LEAF.iter().filter(|k| **k != "when"));
        let o = self.object(v, path, &allowed)?;
        let name = self.required(o, path, "name").to_string();
        self.scope(None, Some(0), false);
        self.lib.params = params.clone();
        self.lib.given.clear();
        let lp = at(path, "let");
        let mut lets = Vec::new();
        for (i, l) in self.array(o, path, "let").iter().enumerate() {
            let p = item(&lp, i);
            self.at_field(&p);
            let r = parse_stmt_in(Grammar::Library, l.as_str().unwrap_or(""))
                .map_err(|e| (e.column - 1, e.reason))
                .and_then(|s| match s {
                    Stmt::Let(..) => self.stmt(&s),
                    _ => Err((0, "expected let name = value".into())),
                });
            match r {
                Ok(CStmt::Let(k, x)) => lets.push((k, x)),
                Ok(_) => {}
                Err(e) => self.at_col(&p, e),
            }
        }
        let guard = self.cond(o, path, "guard");
        let mut e = Element {
            name,
            params,
            lets,
            guard,
            cases: Vec::new(),
            text: Texts::default(),
            slots: self.lets.len(),
        };
        let mut slots = e.slots;
        let has: Vec<&str> = ["cases", "outcomes", "label"]
            .into_iter()
            .filter(|k| o.contains_key(*k))
            .collect();
        match has[..] {
            ["cases"] => {
                e.text = self.texts_of(o, path);
                let list = self.array(o, path, "cases");
                for (i, c) in list.iter().enumerate() {
                    let p = item(&at(path, "cases"), i);
                    let mut allowed = LEAF.to_vec();
                    allowed.push("outcomes");
                    let Some(co) = self.object(c, &p, &allowed) else {
                        continue;
                    };
                    if co.contains_key("when") != (i + 1 < list.len()) {
                        self.error(&p, "every case but the last has a when, the last has none");
                    }
                    let when = self.cond(co, &p, "when");
                    let outcomes = if co.contains_key("outcomes") {
                        for k in co.keys() {
                            if !matches!(k.as_str(), "when" | "outcomes" | "note") {
                                self.error(at(&p, k), "belongs to one of the outcomes");
                            }
                        }
                        self.outcomes(co, &p, stores, losses, &mut slots)
                    } else {
                        vec![self.outcome(co, &p, stores, losses, &mut slots, false)]
                    };
                    e.cases.push(CaseOf { when, outcomes });
                }
            }
            ["outcomes"] => {
                e.text = self.texts_of(o, path);
                let outcomes = self.outcomes(o, path, stores, losses, &mut slots);
                e.cases.push(CaseOf {
                    when: None,
                    outcomes,
                });
            }
            ["label"] => {
                let outcomes = vec![self.outcome(o, path, stores, losses, &mut slots, false)];
                e.cases.push(CaseOf {
                    when: None,
                    outcomes,
                });
            }
            _ => self.error(path, "expected a label, cases or outcomes"),
        }
        if !matches!(has[..], ["label"]) {
            for k in ["for", "asks", "operations", "do", "fair", "loses"] {
                if o.contains_key(k) {
                    self.error(at(path, k), "belongs to one of the cases or outcomes");
                }
            }
        }
        if kind != Kind::Primitive && kind != Kind::Client {
            let acts = e.cases.iter().flat_map(|c| &c.outcomes);
            if acts.clone().any(|o| !o.act.is_empty()) {
                self.error(path, "only a program of the request sets the request");
            }
        }
        e.slots = slots;
        Some(e)
    }

    fn outcomes(
        &mut self,
        o: &Map<String, Value>,
        path: &str,
        stores: &[String],
        losses: &mut Vec<String>,
        slots: &mut usize,
    ) -> Vec<Outcome> {
        let mut out = Vec::new();
        for (i, v) in self.array(o, path, "outcomes").iter().enumerate() {
            let p = item(&at(path, "outcomes"), i);
            if let Some(o) = self.object(v, &p, LEAF) {
                out.push(self.outcome(o, &p, stores, losses, slots, true));
            }
        }
        out
    }

    fn outcome(
        &mut self,
        o: &Map<String, Value>,
        path: &str,
        stores: &[String],
        losses: &mut Vec<String>,
        slots: &mut usize,
        own_when: bool,
    ) -> Outcome {
        let env = self.env.len();
        let each = self.bound(o, path);
        let when = if own_when {
            self.cond(o, path, "when")
        } else {
            None
        };
        let store = |c: &mut Self, o: &Map<String, Value>, path: &str, key: &str| {
            let s = c.str_of(o, path, key)?;
            if s == "authority" {
                return Some(AUTHORITY);
            }
            let k = stores.iter().position(|x| x == s);
            if k.is_none() {
                c.error(at(path, key), format!("unknown store '{s}'"));
            }
            k
        };
        let asks = store(self, o, path, "asks");
        let mut operations = Vec::new();
        for (i, v) in self.array(o, path, "operations").iter().enumerate() {
            let p = item(&at(path, "operations"), i);
            let allowed = [
                "in",
                "do",
                "writes",
                "on_write_error",
                "refuses",
                "outcome_known",
                "on_error",
            ];
            let Some(op) = self.object(v, &p, &allowed) else {
                continue;
            };
            if !op.contains_key("in") {
                self.error(&p, "missing field 'in'");
            }
            let store = store(self, op, &p, "in").unwrap_or(0);
            let lets = self.lets.len();
            let act = self.stmts(op, &p, "do");
            let mut writes = Vec::new();
            for (j, w) in self.array(op, &p, "writes").iter().enumerate() {
                let wp = item(&at(&p, "writes"), j);
                let Some(wo) = self.object(w, &wp, &["if", "name", "always", "do"]) else {
                    continue;
                };
                // A write may be made without the one before: it does not read its names.
                let lets = self.lets.len();
                writes.push(Write {
                    cond: self.cond(wo, &wp, "if"),
                    name: self.required(wo, &wp, "name").to_string(),
                    always: self.bool_of(wo, &wp, "always").unwrap_or(false),
                    act: self.stmts(wo, &wp, "do"),
                });
                *slots = (*slots).max(self.lets.len());
                self.lets.truncate(lets);
            }
            *slots = (*slots).max(self.lets.len());
            self.lets.truncate(lets);
            let on_write_error = self.reactions(op, &p, "on_write_error", losses, slots);
            if on_write_error.iter().any(|r| r.then != Then::Ignore) {
                self.error(
                    at(&p, "on_write_error"),
                    "a write that fails is ignored, or the whole operation fails: then is ignore",
                );
            }
            if i > 0 && (op.contains_key("refuses") || op.contains_key("on_error")) {
                let key = if op.contains_key("refuses") {
                    "refuses"
                } else {
                    "on_error"
                };
                self.error(at(&p, key), "only the first operation can refuse");
            }
            operations.push(Operation {
                store,
                act,
                writes,
                on_write_error,
                refuses: self.cond(op, &p, "refuses"),
                outcome_known: self.cond(op, &p, "outcome_known"),
                on_error: self.reactions(op, &p, "on_error", losses, slots),
            });
        }
        if asks.is_some() && !operations.is_empty() {
            self.error(at(path, "asks"), "the operations already say which store");
        }
        let lets = self.lets.len();
        let act = self.stmts(o, path, "do");
        *slots = (*slots).max(self.lets.len());
        self.lets.truncate(lets);
        let request = self.state_slot[REQUEST];
        for (i, s) in act.iter().enumerate() {
            let own = matches!(s, CStmt::Set(Target::Arr { base, index: CExpr::SelfIdx, .. }, _)
                if *base == request);
            if !own {
                self.error(
                    item(&at(path, "do"), i),
                    "outside the operations, a step only sets request[self]",
                );
            }
        }
        if operations.iter().any(|x| !x.writes.is_empty()) {
            self.lib.given.push(Given::Done);
        }
        let label = self.words(o, path, "label").unwrap_or_else(|| {
            if !o.contains_key("label") {
                self.error(path, "missing field 'label'");
            }
            CTemplate::default()
        });
        let text = self.texts_of(o, path);
        self.lib.given.clear();
        let fair = self.bool_of(o, path, "fair").unwrap_or(true);
        let loses = self.loses(o, path, losses);
        self.env.truncate(env);
        Outcome {
            when,
            each,
            asks,
            operations,
            act,
            label,
            fair,
            loses,
            text,
        }
    }

    fn loses(
        &mut self,
        o: &Map<String, Value>,
        path: &str,
        losses: &mut Vec<String>,
    ) -> Option<String> {
        let l = self.str_of(o, path, "loses")?.to_string();
        if !losses.contains(&l) {
            losses.push(l.clone());
        }
        Some(l)
    }

    fn reactions(
        &mut self,
        o: &Map<String, Value>,
        path: &str,
        key: &str,
        losses: &mut Vec<String>,
        slots: &mut usize,
    ) -> Vec<Reaction> {
        let mut out = Vec::new();
        for (i, v) in self.array(o, path, key).iter().enumerate() {
            let p = item(&at(path, key), i);
            let allowed = ["when", "do", "then", "loses", "text", "unknown"];
            let Some(r) = self.object(v, &p, &allowed) else {
                continue;
            };
            let then = match self.str_of(r, &p, "then") {
                None | Some("stop") => Then::Stop,
                Some("leave") => Then::Leave,
                Some("ignore") => Then::Ignore,
                Some(_) => {
                    self.error(at(&p, "then"), "expected stop, leave or ignore");
                    Then::Stop
                }
            };
            let when = self.cond(r, &p, "when");
            let lets = self.lets.len();
            let act = self.stmts(r, &p, "do");
            *slots = (*slots).max(self.lets.len());
            self.lets.truncate(lets);
            self.lib.given = vec![Given::Label];
            if key == "on_write_error" {
                self.lib.given.extend([Given::Done, Given::Lost]);
            }
            let text = self.words(r, &p, "text");
            self.lib.given = vec![Given::Label];
            let unknown = self.words(r, &p, "unknown");
            self.lib.given.clear();
            out.push(Reaction {
                when,
                act,
                then,
                loses: self.loses(r, &p, losses),
                text,
                unknown,
            });
        }
        out
    }

    fn words(&mut self, o: &Map<String, Value>, path: &str, key: &str) -> Option<CTemplate> {
        let s = self.str_of(o, path, key)?;
        let text = self.template_at(&at(path, key), s);
        if text.0.iter().any(|p| matches!(p, CPiece::For { .. })) {
            self.error(
                at(path, key),
                "a list is not displayed in the label of a library",
            );
        }
        Some(text)
    }

    fn texts_of(&mut self, o: &Map<String, Value>, path: &str) -> Texts {
        let Some(v) = o.get("text") else {
            return Texts::default();
        };
        let p = at(path, "text");
        let Some(t) = self.object(v, &p, &["refused", "unknown", "cut"]) else {
            return Texts::default();
        };
        let given = std::mem::replace(&mut self.lib.given, vec![Given::Label]);
        let mut out = Texts {
            refused: self.words(t, &p, "refused"),
            unknown: self.words(t, &p, "unknown"),
            ..Texts::default()
        };
        if let Some(cut) = t.get("cut") {
            let cp = at(&p, "cut");
            if let Some(c) = self.object(cut, &cp, &["lost_ack", "crash"]) {
                out.lost_ack = self.words(c, &cp, "lost_ack");
                out.crash = self.words(c, &cp, "crash");
            }
        }
        self.lib.given = given;
        out
    }

    // ---------------------------------------------------------------- checks

    /// The state variables an expression reads, through the derived values.
    fn vars(&self, e: &CExpr) -> Vec<usize> {
        let mut out = Vec::new();
        self.reads(e, &mut out);
        out
    }

    fn reads(&self, e: &CExpr, out: &mut Vec<usize>) {
        match e {
            CExpr::Slot(k) | CExpr::Arr(k, _) => out.push(self.var_of(*k)),
            CExpr::NewIn(k, _) => out.push(*k),
            CExpr::Derived(k) | CExpr::DerivedAt(k, _) => self.reads(&self.prog.derived[*k], out),
            _ => {}
        }
        each(e, &mut |x| self.reads(x, out));
    }

    fn var_of(&self, slot: usize) -> usize {
        self.state_slot
            .iter()
            .rposition(|&s| s <= slot)
            .unwrap_or(0)
    }

    fn check(
        &mut self,
        e: &Element,
        path: &str,
        kind: Kind,
        places: &[Place],
        defs: &[Vec<CStmt>],
        stores: &[String],
    ) {
        let place = |v: usize| places.get(v).copied().unwrap_or(Place::Engine);
        let mut errs: Vec<String> = Vec::new();
        let ops = e.cases.iter().flat_map(|c| &c.outcomes);
        let mut writes = ops.flat_map(|o| &o.operations).flat_map(|o| &o.writes);
        if writes.any(|w| w.cond.as_ref().is_some_and(|c| !self.vars(c).is_empty())) {
            errs.push("whether a write is made depends on parameters and constants only".into());
        }
        for o in e.cases.iter().flat_map(|c| &c.outcomes) {
            let read = |k: usize| kind == Kind::Primitive && k + 1 == o.operations.len();
            let mut all = o.operations.iter().enumerate();
            if all.any(|(k, op)| op.outcome_known.is_some() && !read(k)) {
                errs.push("outcome_known: only a program reads it, on its last operation".into());
            }
        }
        // What a program decides on.
        let mut decides: Vec<&CExpr> = e.lets.iter().map(|l| &l.1).collect();
        decides.extend(&e.guard);
        // What was read when an outcome is reached.
        let mut before: Vec<usize> = e
            .lets
            .iter()
            .map(|l| &l.1)
            .chain(&e.guard)
            .flat_map(|x| self.vars(x))
            .collect();
        for c in &e.cases {
            decides.extend(&c.when);
            before.extend(c.when.iter().flat_map(|w| self.vars(w)));
            for o in &c.outcomes {
                decides.extend(&o.when);
                for op in &o.operations {
                    decides.extend(&op.refuses);
                    decides.extend(&op.outcome_known);
                    decides.extend(op.writes.iter().filter_map(|w| w.cond.as_ref()));
                    let reactions = op.on_error.iter().chain(&op.on_write_error);
                    decides.extend(reactions.filter_map(|r| r.when.as_ref()));
                }
                // A call that answers "no" is a call.
                let mut read = before.clone();
                read.extend(o.when.iter().flat_map(|w| self.vars(w)));
                let mut facts = BTreeSet::new();
                for s in &o.act {
                    self.writes(
                        s,
                        false,
                        defs,
                        &mut |v, fact| {
                            if fact {
                                errs.push(format!(
                                    "'{}' is written from a fact, which no program can read",
                                    self.sk.state[v].name
                                ));
                            }
                        },
                        places,
                        &mut facts,
                    );
                }
                let stored = |v: &usize| matches!(place(*v), Place::Store(_) | Place::Authority);
                if kind == Kind::Primitive
                    && o.operations.is_empty()
                    && o.asks.is_none()
                    && read.iter().any(stored)
                {
                    errs.push(
                        "a case reads a store, and has neither an operation nor asks: say which store it asks"
                            .into(),
                    );
                }
                for op in &o.operations {
                    let mut acts: Vec<&CStmt> = op.act.iter().collect();
                    acts.extend(op.writes.iter().flat_map(|w| &w.act));
                    let mut facts = BTreeSet::new();
                    for s in acts {
                        self.writes(
                            s,
                            false,
                            defs,
                            &mut |v, fact| {
                                let name = &self.sk.state[v].name;
                                match place(v) {
                                    Place::Store(k) if k != op.store => errs.push(format!(
                                        "an operation in '{}' writes '{name}', which is in '{}'",
                                        if op.store == AUTHORITY {
                                            "authority"
                                        } else {
                                            stores.get(op.store).map_or("?", String::as_str)
                                        },
                                        stores.get(k).map_or("?", String::as_str),
                                    )),
                                    Place::Engine => errs.push(format!(
                                        "an operation writes '{name}': set it in the step's own do"
                                    )),
                                    Place::Facts => {}
                                    _ if fact => errs.push(format!(
                                        "'{name}' is written from a fact, which no program can read"
                                    )),
                                    _ => {}
                                }
                            },
                            places,
                            &mut facts,
                        );
                    }
                    let reactions = op.on_error.iter().chain(&op.on_write_error);
                    for s in reactions.flat_map(|r| &r.act) {
                        self.writes(
                            s,
                            false,
                            defs,
                            &mut |v, fact| {
                                if fact || place(v) == Place::Engine {
                                    errs.push(format!(
                                        "on_error writes '{}' from a fact, or sets the request",
                                        self.sk.state[v].name
                                    ));
                                }
                            },
                            places,
                            &mut facts,
                        );
                    }
                }
            }
        }
        for d in decides {
            for v in self.vars(d) {
                if place(v) == Place::Facts {
                    errs.push(format!(
                        "'{}' is a fact, kept for the properties: no program can read it",
                        self.sk.state[v].name
                    ));
                }
            }
        }
        errs.sort();
        errs.dedup();
        for r in errs {
            self.error(path, r);
        }
    }

    /// Calls `f` with each variable a statement writes, and whether a fact decides it: `facts`
    /// holds the names given (`let`) from a fact.
    fn writes(
        &self,
        s: &CStmt,
        fact: bool,
        defs: &[Vec<CStmt>],
        f: &mut dyn FnMut(usize, bool),
        places: &[Place],
        facts: &mut BTreeSet<usize>,
    ) {
        let reads = |e: &CExpr, facts: &BTreeSet<usize>| {
            let is_fact = |v: usize| places.get(v) == Some(&Place::Facts);
            fact || names(e).iter().any(|k| facts.contains(k))
                || self.vars(e).into_iter().any(is_fact)
        };
        match s {
            CStmt::If(c, s) => {
                let fact = reads(c, facts);
                self.writes(s, fact, defs, f, places, facts);
            }
            CStmt::Set(t, v) => {
                let (slot, by_index) = match t {
                    Target::Slot(k) => (*k, false),
                    Target::Arr { base, index, .. } => (*base, reads(index, facts)),
                    Target::Local(_) | Target::Phase { .. } => return,
                };
                f(self.var_of(slot), by_index || reads(v, facts));
            }
            CStmt::Call(k, arg) => {
                let fact = reads(arg, facts);
                for s in defs.get(*k).into_iter().flatten() {
                    self.writes(s, fact, defs, f, places, facts);
                }
            }
            // A slot may be used again: the last name given counts.
            CStmt::Let(k, e) if reads(e, facts) => {
                facts.insert(*k);
            }
            CStmt::Let(k, _) => {
                facts.remove(k);
            }
            CStmt::Block(all) => {
                for s in all {
                    self.writes(s, fact, defs, f, places, facts);
                }
            }
            CStmt::Start(_) | CStmt::Stop(_) => {}
        }
    }
}

/// The names (`let`) an expression reads.
fn names(e: &CExpr) -> Vec<usize> {
    let mut out = Vec::new();
    if let CExpr::Let(k) = e {
        out.push(*k);
    }
    each(e, &mut |x| out.extend(names(x)));
    out
}

fn num(n: NExpr) -> CExpr {
    CExpr::Num(Box::new(n))
}

/// A value of type number, as a number.
fn number(e: CExpr) -> NExpr {
    match e {
        CExpr::Num(n) => *n,
        e => NExpr::Derived(e),
    }
}

/// Calls `f` on each part of an expression.
fn each(e: &CExpr, f: &mut dyn FnMut(&CExpr)) {
    match e {
        CExpr::Arr(_, a)
        | CExpr::Not(a)
        | CExpr::Unwrap(a, ..)
        | CExpr::Wrap(a)
        | CExpr::More(a)
        | CExpr::NewIn(_, a)
        | CExpr::Key(_, a)
        | CExpr::DerivedAt(_, a)
        | CExpr::Comp { body: a, .. }
        | CExpr::Quant { body: a, .. } => f(a),
        CExpr::And(a, b)
        | CExpr::Or(a, b)
        | CExpr::Implies(a, b)
        | CExpr::Eq(a, b)
        | CExpr::Ne(a, b)
        | CExpr::Cmp(_, a, b)
        | CExpr::In(a, b)
        | CExpr::Union(a, b)
        | CExpr::Diff(a, b) => {
            f(a);
            f(b);
        }
        CExpr::Cond(a, b, c) => {
            f(a);
            f(b);
            f(c);
        }
        CExpr::SetLit(v) => v.iter().for_each(f),
        CExpr::Num(n) => each_number(n, f),
        CExpr::NumCmp(_, a, b) => {
            each_number(a, f);
            each_number(b, f);
        }
        CExpr::Const(_)
        | CExpr::Hole(_)
        | CExpr::Slot(_)
        | CExpr::Local(_)
        | CExpr::Let(_)
        | CExpr::Bound(_)
        | CExpr::SelfIdx
        | CExpr::Derived(_)
        | CExpr::Running(_)
        | CExpr::AtFirst(_)
        | CExpr::At(..)
        | CExpr::New
        | CExpr::NewOf(_)
        | CExpr::NothingDone => {}
    }
}

fn each_number(n: &NExpr, f: &mut dyn FnMut(&CExpr)) {
    match n {
        NExpr::Const(_) | NExpr::Param(_, None) => {}
        NExpr::Param(_, Some(e)) | NExpr::Derived(e) => f(e),
        NExpr::Add(a, b) | NExpr::Sub(a, b) => {
            each_number(a, f);
            each_number(b, f);
        }
        NExpr::If(c, a) => {
            f(c);
            each_number(a, f);
        }
        NExpr::Sum(a) => each_number(a, f),
    }
}
