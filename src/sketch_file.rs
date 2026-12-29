//! Sketch files: reading, checking and compiling a sketch written in the sketch format
//! (docs/sketch-format.md).
//!
//! The file is read as a JSON value and walked by hand, so that each error names the path
//! of its field (`holes[1].as_built`). Every error is collected: `keel sketch check` lists
//! them all at once.

mod compile;
pub(crate) use compile::library;
pub(crate) mod ir;

use crate::sketch_lang::{BinOp, Expr, ExprKind, Template, parse_expr, parse_template};
use serde_json::{Map, Value};

/// A sketch file error: the path of the field and what is wrong with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckError {
    pub path: String,
    pub reason: String,
}

impl std::fmt::Display for CheckError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.path, self.reason)
    }
}

/// A size the command line can set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Param {
    pub name: String,
    pub min: usize,
    pub max: usize,
    pub default: usize,
}

/// A design: one option index per hole, in hole order. A flag is 0 off and 1 on.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Design(pub Vec<u8>);

/// The case's own report texts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub title: String,
    pub size: String,
    pub columns: String,
    pub stays_wrong: String,
}

/// The most indices a set can range over: a set is a bitmask in one byte.
pub(crate) const MAX_INDEX: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Ty {
    Bool,
    Enum(usize),
    Ordinal,
    /// A value of an index, for bound variables only.
    Idx(usize),
    /// A phase's value.
    Phase(usize),
    /// A hole's option, compared with option names.
    Hole(usize),
    Opt(Box<Ty>),
    Set(usize),
    Arr(usize, Box<Ty>),
    /// None, one or more: a counter that stops at `many` (libraries).
    Count,
    /// A number, never stored: constants of the problem and their sums (libraries).
    Num,
    /// A constant that is only compared with `==` (libraries).
    Key,
}

#[derive(Clone, Debug)]
pub(crate) struct Index {
    pub name: String,
    pub param: usize,
    /// Its positions are interchangeable: the explorer keeps one state per class.
    pub symmetric: bool,
    pub show: Template,
}

#[derive(Clone, Debug)]
pub(crate) struct Enum {
    pub name: String,
    pub values: Vec<String>,
    /// The display text of each value.
    pub shown: Vec<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct Phase {
    pub name: String,
    pub over: usize,
    pub values: Vec<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct Var {
    pub name: String,
    pub ty: Ty,
}

#[derive(Clone, Debug)]
pub(crate) struct Hole {
    pub name: String,
    pub flag: bool,
    /// The options; for a flag, `off` and `on`.
    pub options: Vec<String>,
    pub as_built: u8,
    /// `within[a][b]`: option `a` is within option `b` through the declared pairs.
    pub within: Vec<Vec<bool>>,
}

#[derive(Clone, Debug)]
pub(crate) struct Actor {
    pub name: String,
    pub per: Option<usize>,
    pub title: String,
    pub optional: bool,
    pub flag: Option<String>,
    pub phrase: String,
}

#[derive(Clone, Debug)]
pub(crate) struct FaultDecl {
    pub name: String,
}

#[derive(Clone, Debug)]
pub(crate) struct Scenario {
    pub name: String,
    pub property: String,
    pub faults: Vec<String>,
    pub actors: Vec<String>,
}

/// A compiled sketch.
#[derive(Clone, Debug)]
pub struct Sketch {
    pub(crate) name: String,
    pub(crate) params: Vec<Param>,
    pub(crate) max_states: usize,
    pub(crate) indexes: Vec<Index>,
    pub(crate) enums: Vec<Enum>,
    pub(crate) phases: Vec<Phase>,
    pub(crate) state: Vec<Var>,
    pub(crate) holes: Vec<Hole>,
    pub(crate) constraints: Vec<Expr>,
    pub(crate) actors: Vec<Actor>,
    pub(crate) faults: Vec<FaultDecl>,
    pub(crate) scenarios: Vec<Scenario>,
    pub(crate) report: Report,
    pub(crate) designs: Vec<Design>,
    pub(crate) program: ir::Program,
}

impl Sketch {
    /// Kinds of step: key and text, in file order.
    pub fn kinds(&self) -> Vec<(String, String)> {
        self.program.kinds.clone()
    }

    pub fn hypotheses(&self) -> Vec<&str> {
        self.program
            .hypotheses
            .iter()
            .map(|h| h.key.as_str())
            .collect()
    }

    pub fn properties(&self) -> Vec<&str> {
        self.program
            .properties
            .iter()
            .map(|p| p.name.as_str())
            .collect()
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn params(&self) -> &[Param] {
        &self.params
    }

    /// Every valid design, the design as built first, then by number of changes.
    pub fn designs(&self) -> Vec<Design> {
        self.designs.clone()
    }

    /// The choices joined with `+`, then `+name` for each flag that is on.
    pub fn code(&self, d: &Design) -> String {
        let mut parts: Vec<&str> = Vec::new();
        for (h, &o) in self.holes.iter().zip(&d.0) {
            if !h.flag {
                parts.push(&h.options[usize::from(o)]);
            }
        }
        for (h, &o) in self.holes.iter().zip(&d.0) {
            if h.flag && o == 1 {
                parts.push(&h.name);
            }
        }
        parts.join("+")
    }

    pub fn parse_code(&self, code: &str) -> Option<Design> {
        self.designs.iter().find(|d| self.code(d) == code).cloned()
    }

    /// Every change of `a` is also made by `b`, hole by hole.
    pub fn within(&self, a: &Design, b: &Design) -> bool {
        self.holes
            .iter()
            .zip(a.0.iter().zip(&b.0))
            .all(|(h, (&x, &y))| {
                x == h.as_built || x == y || h.within[usize::from(x)][usize::from(y)]
            })
    }

    /// The number of holes whose value differs from the design as built.
    pub fn changes(&self, d: &Design) -> usize {
        self.holes
            .iter()
            .zip(&d.0)
            .filter(|(h, o)| **o != h.as_built)
            .count()
    }

    pub fn faults(&self) -> Vec<&str> {
        self.faults.iter().map(|f| f.name.as_str()).collect()
    }

    /// The command-line flags of the optional actors (`manual`).
    pub fn actor_flags(&self) -> Vec<&str> {
        self.actors
            .iter()
            .filter_map(|a| a.flag.as_deref())
            .collect()
    }

    pub fn report(&self) -> &Report {
        &self.report
    }

    pub(crate) fn as_built(&self) -> Design {
        Design(self.holes.iter().map(|h| h.as_built).collect())
    }
}

/// Reads and compiles a sketch file.
pub fn load(path: &str) -> Result<Sketch, Vec<CheckError>> {
    let text = std::fs::read_to_string(path).map_err(|e| {
        vec![CheckError {
            path: String::new(),
            reason: format!("cannot read {path}: {e}"),
        }]
    })?;
    compile(&text)
}

/// Values to read each time a step is taken: templates in the scope of the step's label.
/// They come from outside the sketch file (a replay's map), and change nothing it does.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    /// The step's key.
    pub step: String,
    /// Each template, with the path that names it in an error.
    pub values: Vec<(String, String)>,
}

/// Reads and compiles a sketch file from its text.
pub fn compile(json: &str) -> Result<Sketch, Vec<CheckError>> {
    compile_seen(json, &[])
}

/// Compiles a sketch file, and the values to read at some of its steps.
pub fn compile_seen(json: &str, seen: &[Seen]) -> Result<Sketch, Vec<CheckError>> {
    let v: Value = serde_json::from_str(json).map_err(|e| {
        vec![CheckError {
            path: String::new(),
            reason: format!("not JSON: {e}"),
        }]
    })?;
    let mut c = Ctx {
        seen: seen.to_vec(),
        ..Ctx::default()
    };
    let sk = c.sketch(&v);
    if c.errs.is_empty() {
        for (run, d) in crate::sketch_interp::runs_without_a_step(&sk) {
            let design = if d == sk.as_built() {
                "the design as built".to_string()
            } else {
                format!("design {}", sk.code(&d))
            };
            c.error(
                item("runs", run),
                format!("the run ends as it starts, with no step taken, in {design}"),
            );
        }
    }
    if c.errs.is_empty() {
        Ok(sk)
    } else {
        Err(c.errs)
    }
}

/// The options of `keel sketch <file>` that a name of the file could hide: its sizes and the
/// flags of its actors are options too.
const OPTIONS: &[&str] = &[
    "design",
    "faults",
    "assume",
    "withdraw",
    "json",
    "sources",
    "export",
    "predictions",
];

const TOP: &[&str] = &[
    "format",
    "sketch",
    "params",
    "max_states",
    "index",
    "enums",
    "phases",
    "state",
    "holes",
    "constraints",
    "actors",
    "runs",
    "actions",
    "faults",
    "hypotheses",
    "derived",
    "properties",
    "scenarios",
    "describe",
    "report",
];

#[derive(Default)]
struct Ctx {
    errs: Vec<CheckError>,
    seen: Vec<Seen>,
}

fn at(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_string()
    } else {
        format!("{path}.{key}")
    }
}

fn item(path: &str, i: usize) -> String {
    format!("{path}[{i}]")
}

/// The value of a hole expression: a boolean, a hole's option, or a bare name to compare
/// with an option.
#[derive(Clone, Debug, PartialEq)]
enum HoleValue {
    Bool(bool),
    Opt(usize, u8),
    Sym(String),
}

impl Ctx {
    fn error(&mut self, path: impl Into<String>, reason: impl Into<String>) {
        self.errs.push(CheckError {
            path: path.into(),
            reason: reason.into(),
        });
    }

    /// The object at `path`, with its unknown fields reported. `note` is always allowed.
    fn object<'v>(
        &mut self,
        v: &'v Value,
        path: &str,
        allowed: &[&str],
    ) -> Option<&'v Map<String, Value>> {
        let Some(m) = v.as_object() else {
            self.error(path, "expected an object");
            return None;
        };
        for k in m.keys() {
            if k != "note" && !allowed.contains(&k.as_str()) {
                self.error(at(path, k), format!("unknown field '{k}'"));
            }
        }
        Some(m)
    }

    fn array<'v>(&mut self, m: &'v Map<String, Value>, path: &str, key: &str) -> &'v [Value] {
        match m.get(key) {
            None => &[],
            Some(Value::Array(a)) => a,
            Some(_) => {
                self.error(at(path, key), "expected an array");
                &[]
            }
        }
    }

    fn string(
        &mut self,
        m: &Map<String, Value>,
        path: &str,
        key: &str,
        required: bool,
    ) -> Option<String> {
        match m.get(key) {
            None if required => {
                self.error(path, format!("missing field '{key}'"));
                None
            }
            None => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(_) => {
                self.error(at(path, key), "expected a string");
                None
            }
        }
    }

    fn number(&mut self, m: &Map<String, Value>, path: &str, key: &str) -> Option<usize> {
        match m.get(key) {
            None => {
                self.error(path, format!("missing field '{key}'"));
                None
            }
            Some(v) => match v.as_u64() {
                Some(n) => Some(n as usize),
                None => {
                    self.error(at(path, key), "expected a whole number");
                    None
                }
            },
        }
    }

    fn flag(&mut self, m: &Map<String, Value>, path: &str, key: &str) -> bool {
        match m.get(key) {
            None => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => {
                self.error(at(path, key), "expected true or false");
                false
            }
        }
    }

    fn strings(&mut self, m: &Map<String, Value>, path: &str, key: &str) -> Vec<String> {
        let mut out = Vec::new();
        for (i, v) in self.array(m, path, key).iter().enumerate() {
            match v.as_str() {
                Some(s) => out.push(s.to_string()),
                None => self.error(item(&at(path, key), i), "expected a string"),
            }
        }
        out
    }

    fn template(&mut self, path: &str, s: &str) -> Template {
        parse_template(s).unwrap_or_else(|e| {
            self.error(path, e.to_string());
            Template(Vec::new())
        })
    }

    /// Reports a name declared twice in one collection.
    fn unique<'n>(&mut self, path: &str, names: impl IntoIterator<Item = &'n str>) {
        let mut seen: Vec<&str> = Vec::new();
        for (i, n) in names.into_iter().enumerate() {
            if seen.contains(&n) {
                self.error(at(&item(path, i), "name"), format!("'{n}' declared twice"));
            }
            seen.push(n);
        }
    }

    fn sketch(&mut self, v: &Value) -> Sketch {
        let empty = Map::new();
        let m = self.object(v, "", TOP).unwrap_or(&empty);
        match m.get("format").and_then(Value::as_u64) {
            Some(1) => {}
            _ => self.error("format", "expected 1"),
        }
        let name = self.string(m, "", "sketch", true).unwrap_or_default();
        let params = self.params(m);
        let max_states = self.number(m, "", "max_states").unwrap_or(1);
        if max_states == 0 {
            self.error("max_states", "expected a positive number");
        }
        let indexes = self.indexes(m, &params);
        let enums = self.enums(m);
        let mut types: Vec<&str> = indexes.iter().map(|i| i.name.as_str()).collect();
        for (i, e) in enums.iter().enumerate() {
            if types.contains(&e.name.as_str()) {
                self.error(
                    at(&item("enums", i), "name"),
                    format!("'{}' declared twice", e.name),
                );
            }
            types.push(&e.name);
        }
        let phases = self.phases(m, &indexes);
        let state = self.state(m, &indexes, &enums);
        let holes = self.holes(m);
        let actors = self.actors(m, &indexes);
        let faults = self.faults(m);
        let scenarios = self.scenarios(m);
        let report = self.report(m);
        let mut sk = Sketch {
            name,
            params,
            max_states,
            indexes,
            enums,
            phases,
            state,
            holes,
            constraints: Vec::new(),
            actors,
            faults,
            scenarios,
            report,
            designs: Vec::new(),
            program: ir::Program::default(),
        };
        self.designs(m, &mut sk);
        if self.errs.is_empty() || !sk.designs.is_empty() {
            sk.program = compile::Compiler::new(&sk, &mut self.errs, &self.seen).program(m);
        }
        sk
    }

    fn not_an_option(&mut self, path: &str, name: &str) {
        if OPTIONS.contains(&name) {
            self.error(path, format!("--{name} is an option of keel sketch"));
        }
    }

    fn params(&mut self, m: &Map<String, Value>) -> Vec<Param> {
        let mut out = Vec::new();
        for (i, v) in self.array(m, "", "params").iter().enumerate() {
            let p = item("params", i);
            let Some(o) = self.object(v, &p, &["name", "min", "max", "default"]) else {
                continue;
            };
            let name = self.string(o, &p, "name", true).unwrap_or_default();
            self.not_an_option(&at(&p, "name"), &name);
            let (Some(min), Some(max), Some(default)) = (
                self.number(o, &p, "min"),
                self.number(o, &p, "max"),
                self.number(o, &p, "default"),
            ) else {
                continue;
            };
            if !(1 <= min && min <= default && default <= max) {
                self.error(&p, "expected 1 <= min <= default <= max");
            }
            out.push(Param {
                name,
                min,
                max,
                default,
            });
        }
        self.unique("params", out.iter().map(|p| p.name.as_str()));
        out
    }

    fn indexes(&mut self, m: &Map<String, Value>, params: &[Param]) -> Vec<Index> {
        let mut out = Vec::new();
        for (i, v) in self.array(m, "", "index").iter().enumerate() {
            let p = item("index", i);
            let Some(o) = self.object(v, &p, &["name", "size", "symmetric", "show"]) else {
                continue;
            };
            let name = self.string(o, &p, "name", true).unwrap_or_default();
            let size = self.string(o, &p, "size", true).unwrap_or_default();
            let Some(param) = params.iter().position(|x| x.name == size) else {
                self.error(at(&p, "size"), format!("unknown parameter '{size}'"));
                continue;
            };
            if params[param].max > MAX_INDEX {
                self.error(
                    &p,
                    format!(
                        "'{name}' can have more than {MAX_INDEX} indices ('{size}' goes up to {}): a set of indices is kept in one byte",
                        params[param].max
                    ),
                );
            }
            let symmetric = self.flag(o, &p, "symmetric");
            let show = self
                .string(o, &p, "show", false)
                .unwrap_or_else(|| format!("{name}{{n}}"));
            let show = self.template(&at(&p, "show"), &show);
            out.push(Index {
                name,
                param,
                symmetric,
                show,
            });
        }
        self.unique("index", out.iter().map(|x| x.name.as_str()));
        out
    }

    fn enums(&mut self, m: &Map<String, Value>) -> Vec<Enum> {
        let mut out = Vec::new();
        for (i, v) in self.array(m, "", "enums").iter().enumerate() {
            let p = item("enums", i);
            let Some(o) = self.object(v, &p, &["name", "values", "show"]) else {
                continue;
            };
            let name = self.string(o, &p, "name", true).unwrap_or_default();
            let values = self.strings(o, &p, "values");
            if values.is_empty() {
                self.error(at(&p, "values"), "an enum needs at least one value");
            }
            if values.len() > 255 {
                self.error(at(&p, "values"), "more than 255 values");
            }
            let mut shown = values.clone();
            if let Some(s) = o.get("show") {
                match s.as_object() {
                    Some(map) => {
                        for (k, t) in map {
                            match (values.iter().position(|x| x == k), t.as_str()) {
                                (Some(j), Some(t)) => shown[j] = t.to_string(),
                                (None, _) => self.error(
                                    at(&at(&p, "show"), k),
                                    format!("'{k}' is not a value of '{name}'"),
                                ),
                                (_, None) => {
                                    self.error(at(&at(&p, "show"), k), "expected a string")
                                }
                            }
                        }
                    }
                    None => self.error(at(&p, "show"), "expected an object"),
                }
            }
            out.push(Enum {
                name,
                values,
                shown,
            });
        }
        // Duplicates are reported against every type name in `sketch`.
        out
    }

    fn index_of(&mut self, path: &str, name: &str, indexes: &[Index]) -> Option<usize> {
        let r = indexes.iter().position(|x| x.name == name);
        if r.is_none() {
            self.error(path, format!("unknown index '{name}'"));
        }
        r
    }

    fn phases(&mut self, m: &Map<String, Value>, indexes: &[Index]) -> Vec<Phase> {
        let mut out = Vec::new();
        for (i, v) in self.array(m, "", "phases").iter().enumerate() {
            let p = item("phases", i);
            let Some(o) = self.object(v, &p, &["name", "over", "values"]) else {
                continue;
            };
            let name = self.string(o, &p, "name", true).unwrap_or_default();
            let over = self.string(o, &p, "over", true).unwrap_or_default();
            let Some(over) = self.index_of(&at(&p, "over"), &over, indexes) else {
                continue;
            };
            let values = self.strings(o, &p, "values");
            if values.is_empty() || values.len() > 255 {
                self.error(at(&p, "values"), "expected 1 to 255 values");
            }
            out.push(Phase { name, over, values });
        }
        self.unique("phases", out.iter().map(|x| x.name.as_str()));
        out
    }

    fn state(&mut self, m: &Map<String, Value>, indexes: &[Index], enums: &[Enum]) -> Vec<Var> {
        let mut out = Vec::new();
        for (i, v) in self.array(m, "", "state").iter().enumerate() {
            let p = item("state", i);
            let Some(o) = self.object(v, &p, &["name", "type"]) else {
                continue;
            };
            let name = self.string(o, &p, "name", true).unwrap_or_default();
            let ty = self.string(o, &p, "type", true).unwrap_or_default();
            match parse_type(&ty, indexes, enums) {
                Ok(ty) => out.push(Var { name, ty }),
                Err(e) => self.error(at(&p, "type"), e),
            }
        }
        self.unique("state", out.iter().map(|x| x.name.as_str()));
        out
    }

    fn holes(&mut self, m: &Map<String, Value>) -> Vec<Hole> {
        let mut out = Vec::new();
        for (i, v) in self.array(m, "", "holes").iter().enumerate() {
            let p = item("holes", i);
            let Some(o) = self.object(v, &p, &["name", "options", "as_built", "within", "flag"])
            else {
                continue;
            };
            let name = self.string(o, &p, "name", true).unwrap_or_default();
            if self.flag(o, &p, "flag") {
                if o.contains_key("options") || o.contains_key("as_built") {
                    self.error(&p, "a flag has no options and is off as built");
                }
                out.push(Hole {
                    name,
                    flag: true,
                    options: vec!["off".into(), "on".into()],
                    as_built: 0,
                    within: vec![vec![false; 2]; 2],
                });
                continue;
            }
            let options = self.strings(o, &p, "options");
            if options.is_empty() || options.len() > 255 {
                self.error(at(&p, "options"), "expected 1 to 255 options");
                continue;
            }
            let as_built = self.string(o, &p, "as_built", true).unwrap_or_default();
            let Some(as_built) = options.iter().position(|x| *x == as_built) else {
                self.error(
                    at(&p, "as_built"),
                    format!("'{as_built}' is not an option of '{name}'"),
                );
                continue;
            };
            let n = options.len();
            let mut within = vec![vec![false; n]; n];
            for (j, pair) in self.array(o, &p, "within").iter().enumerate() {
                let pp = item(&at(&p, "within"), j);
                let pair: Vec<Option<usize>> = pair
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|x| x.as_str().and_then(|s| options.iter().position(|o| o == s)))
                            .collect()
                    })
                    .unwrap_or_default();
                match pair[..] {
                    [Some(a), Some(b)] => within[a][b] = true,
                    _ => self.error(pp, format!("expected a pair of options of '{name}'")),
                }
            }
            for k in 0..n {
                for a in 0..n {
                    for b in 0..n {
                        if within[a][k] && within[k][b] {
                            within[a][b] = true;
                        }
                    }
                }
            }
            if (0..n).any(|a| within[a][a]) {
                self.error(at(&p, "within"), "a cycle among the within pairs");
            }
            out.push(Hole {
                name,
                flag: false,
                options,
                as_built: as_built as u8,
                within,
            });
        }
        self.unique("holes", out.iter().map(|x| x.name.as_str()));
        out
    }

    fn actors(&mut self, m: &Map<String, Value>, indexes: &[Index]) -> Vec<Actor> {
        let mut out = Vec::new();
        for (i, v) in self.array(m, "", "actors").iter().enumerate() {
            let p = item("actors", i);
            let Some(o) = self.object(
                v,
                &p,
                &["name", "per", "title", "optional", "flag", "phrase"],
            ) else {
                continue;
            };
            let name = self.string(o, &p, "name", true).unwrap_or_default();
            let per = match self.string(o, &p, "per", false) {
                Some(x) => match self.index_of(&at(&p, "per"), &x, indexes) {
                    Some(k) => Some(k),
                    None => continue,
                },
                None => None,
            };
            let title = self.string(o, &p, "title", true).unwrap_or_default();
            self.template(&at(&p, "title"), &title);
            let optional = self.flag(o, &p, "optional");
            let flag = self.string(o, &p, "flag", false);
            if flag.is_some() && !optional {
                self.error(at(&p, "flag"), "only an optional actor has a flag");
            }
            if let Some(f) = &flag {
                self.not_an_option(&at(&p, "flag"), f);
            }
            let phrase = self.string(o, &p, "phrase", false).unwrap_or_default();
            out.push(Actor {
                name,
                per,
                title,
                optional,
                flag,
                phrase,
            });
        }
        self.unique("actors", out.iter().map(|x| x.name.as_str()));
        out
    }

    /// The faults' names and keys; their actions are read with the runs.
    fn faults(&mut self, m: &Map<String, Value>) -> Vec<FaultDecl> {
        let mut out = Vec::new();
        for (i, v) in self.array(m, "", "faults").iter().enumerate() {
            let p = item("faults", i);
            let Some(o) = v.as_object() else {
                self.error(&p, "expected an object");
                continue;
            };
            let name = self.string(o, &p, "name", true).unwrap_or_default();
            // The key is required; the compiled fault keeps its kind of step.
            self.string(o, &p, "key", true);
            out.push(FaultDecl { name });
        }
        self.unique("faults", out.iter().map(|x| x.name.as_str()));
        out
    }

    fn scenarios(&mut self, m: &Map<String, Value>) -> Vec<Scenario> {
        let mut out = Vec::new();
        for (i, v) in self.array(m, "", "scenarios").iter().enumerate() {
            let p = item("scenarios", i);
            let Some(o) = self.object(v, &p, &["name", "property", "faults", "actors"]) else {
                continue;
            };
            out.push(Scenario {
                name: self.string(o, &p, "name", true).unwrap_or_default(),
                property: self.string(o, &p, "property", true).unwrap_or_default(),
                faults: self.strings(o, &p, "faults"),
                actors: self.strings(o, &p, "actors"),
            });
        }
        self.unique("scenarios", out.iter().map(|x| x.name.as_str()));
        out
    }

    fn report(&mut self, m: &Map<String, Value>) -> Report {
        let Some(v) = m.get("report") else {
            self.error("", "missing field 'report'");
            return Report::default();
        };
        let Some(o) = self.object(v, "report", &["title", "size", "columns", "stays_wrong"]) else {
            return Report::default();
        };
        let mut get = |k: &str| self.string(o, "report", k, true).unwrap_or_default();
        Report {
            title: get("title"),
            size: get("size"),
            columns: get("columns"),
            stays_wrong: get("stays_wrong"),
        }
    }

    /// The constraints, then the valid designs: the product of the holes in order, those
    /// that meet every constraint, sorted stably by number of changes.
    fn designs(&mut self, m: &Map<String, Value>, sk: &mut Sketch) {
        let texts = self.strings(m, "", "constraints");
        let mut ok = true;
        for (i, t) in texts.iter().enumerate() {
            let p = item("constraints", i);
            match parse_expr(t) {
                Ok(e) => match check_hole_expr(&e, &sk.holes) {
                    Ok(()) => sk.constraints.push(e),
                    Err(r) => {
                        self.error(p, r);
                        ok = false;
                    }
                },
                Err(e) => {
                    self.error(p, e.to_string());
                    ok = false;
                }
            }
        }
        if !ok {
            return;
        }
        let mut all = vec![Design(Vec::new())];
        for h in &sk.holes {
            all = all
                .into_iter()
                .flat_map(|d| {
                    (0..h.options.len() as u8).map(move |o| {
                        let mut x = d.0.clone();
                        x.push(o);
                        Design(x)
                    })
                })
                .collect();
        }
        let holds = |e: &Expr, d: &Design| hole_bool(e, &sk.holes, d).unwrap_or(false);
        let mut reported = vec![false; sk.constraints.len()];
        for (i, e) in sk.constraints.iter().enumerate() {
            if !all.iter().any(|d| holds(e, d)) {
                self.error(
                    item("constraints", i),
                    "no design satisfies this constraint",
                );
                reported[i] = true;
            }
        }
        let built = sk.as_built();
        for (i, e) in sk.constraints.iter().enumerate() {
            if !reported[i] && !holds(e, &built) {
                self.error(
                    "constraints",
                    format!("the design as built breaks constraint {}", texts[i]),
                );
            }
        }
        let mut valid: Vec<Design> = all
            .into_iter()
            .filter(|d| sk.constraints.iter().all(|e| holds(e, d)))
            .collect();
        if valid.is_empty() && !reported.iter().any(|r| *r) {
            self.error("constraints", "no design satisfies every constraint");
        }
        valid.sort_by_key(|d| sk.changes(d));
        sk.designs = valid;
    }
}

/// Parses a type: `bool`, an enum, `ordinal`, `T?`, `set I`, `I -> T`.
pub(crate) fn parse_type(s: &str, indexes: &[Index], enums: &[Enum]) -> Result<Ty, String> {
    let s = s.trim();
    let index = |n: &str| {
        indexes
            .iter()
            .position(|x| x.name == n)
            .ok_or_else(|| format!("unknown index '{n}'"))
    };
    if let Some((i, t)) = s.split_once("->") {
        return Ok(Ty::Arr(
            index(i.trim())?,
            Box::new(parse_type(t, indexes, enums)?),
        ));
    }
    if let Some(i) = s.strip_prefix("set ") {
        return Ok(Ty::Set(index(i.trim())?));
    }
    if let Some(t) = s.strip_suffix('?') {
        return match parse_type(t, indexes, enums)? {
            t @ (Ty::Ordinal | Ty::Enum(_)) => Ok(Ty::Opt(Box::new(t))),
            _ => Err(format!("'{s}': only an ordinal or an enum can be none")),
        };
    }
    match s {
        "bool" => Ok(Ty::Bool),
        "ordinal" => Ok(Ty::Ordinal),
        _ => enums
            .iter()
            .position(|e| e.name == s)
            .map(Ty::Enum)
            .ok_or_else(|| format!("unknown type '{s}'")),
    }
}

/// Checks that an expression is over the holes only: names are holes or their options,
/// and each comparison sets a hole against one of its options.
pub(crate) fn check_hole_expr(e: &Expr, holes: &[Hole]) -> Result<(), String> {
    let hole = |n: &str| holes.iter().position(|h| h.name == n);
    let is_option = |n: &str| {
        holes
            .iter()
            .any(|h| !h.flag && h.options.iter().any(|o| o == n))
    };
    match &e.kind {
        ExprKind::Bool(_) => Ok(()),
        ExprKind::Name(n) => match hole(n) {
            Some(h) if holes[h].flag => Ok(()),
            Some(_) => Err(format!("'{n}' is not a flag: compare it with an option")),
            None => Err(format!("unknown name '{n}': only holes are known here")),
        },
        ExprKind::Not(a) => check_hole_expr(a, holes),
        ExprKind::Cond(c, a, b) => {
            check_hole_expr(c, holes)?;
            check_hole_expr(a, holes)?;
            check_hole_expr(b, holes)
        }
        ExprKind::Bin(BinOp::Eq | BinOp::Ne, a, b) => match (&a.kind, &b.kind) {
            (ExprKind::Name(x), ExprKind::Name(y)) => {
                let (h, o) = match (hole(x), hole(y)) {
                    (Some(h), None) => (h, y),
                    (None, Some(h)) => (h, x),
                    (Some(_), Some(_)) => return Ok(()),
                    (None, None) => {
                        return Err(format!("unknown name '{x}': only holes are known here"));
                    }
                };
                if holes[h].flag {
                    Err(format!(
                        "'{}' is a flag: use it as a condition",
                        holes[h].name
                    ))
                } else if holes[h].options.iter().any(|x| x == o) {
                    Ok(())
                } else if is_option(o) || hole(o).is_none() {
                    Err(format!("'{o}' is not an option of '{}'", holes[h].name))
                } else {
                    Ok(())
                }
            }
            _ => Err("compare a hole with one of its options".into()),
        },
        ExprKind::Bin(BinOp::And | BinOp::Or | BinOp::Implies, a, b) => {
            check_hole_expr(a, holes)?;
            check_hole_expr(b, holes)
        }
        _ => Err(
            "only holes, their options, and !, &&, ||, =>, ==, != and ? : are known here".into(),
        ),
    }
}

fn hole_value(e: &Expr, holes: &[Hole], d: &Design) -> Result<HoleValue, String> {
    Ok(match &e.kind {
        ExprKind::Name(n) => match holes.iter().position(|h| &h.name == n) {
            Some(h) if holes[h].flag => HoleValue::Bool(d.0[h] == 1),
            Some(h) => HoleValue::Opt(h, d.0[h]),
            None => HoleValue::Sym(n.clone()),
        },
        _ => HoleValue::Bool(hole_bool(e, holes, d)?),
    })
}

/// Evaluates an expression over the holes, for a design.
pub(crate) fn hole_bool(e: &Expr, holes: &[Hole], d: &Design) -> Result<bool, String> {
    Ok(match &e.kind {
        ExprKind::Bool(b) => *b,
        ExprKind::Name(_) => match hole_value(e, holes, d)? {
            HoleValue::Bool(b) => b,
            _ => return Err("expected a condition".into()),
        },
        ExprKind::Not(a) => !hole_bool(a, holes, d)?,
        ExprKind::Cond(c, a, b) => {
            if hole_bool(c, holes, d)? {
                hole_bool(a, holes, d)?
            } else {
                hole_bool(b, holes, d)?
            }
        }
        ExprKind::Bin(BinOp::And, a, b) => hole_bool(a, holes, d)? && hole_bool(b, holes, d)?,
        ExprKind::Bin(BinOp::Or, a, b) => hole_bool(a, holes, d)? || hole_bool(b, holes, d)?,
        ExprKind::Bin(BinOp::Implies, a, b) => !hole_bool(a, holes, d)? || hole_bool(b, holes, d)?,
        ExprKind::Bin(op @ (BinOp::Eq | BinOp::Ne), a, b) => {
            let eq = match (hole_value(a, holes, d)?, hole_value(b, holes, d)?) {
                (HoleValue::Opt(h, o), HoleValue::Sym(s))
                | (HoleValue::Sym(s), HoleValue::Opt(h, o)) => {
                    holes[h].options[usize::from(o)] == s
                }
                (x, y) => x == y,
            };
            eq == (*op == BinOp::Eq)
        }
        _ => return Err("not an expression over the holes".into()),
    })
}

/// Evaluates a condition over the holes for a design, in three values: `None` when it
/// depends on more than the holes (locals, `self`).
pub(crate) fn hole_tri(e: &Expr, holes: &[Hole], d: &Design) -> Option<bool> {
    let hole = |n: &str| holes.iter().position(|h| h.name == n);
    match &e.kind {
        ExprKind::Bool(b) => Some(*b),
        ExprKind::Name(n) => match hole(n) {
            Some(h) if holes[h].flag => Some(d.0[h] == 1),
            _ => None,
        },
        ExprKind::Not(a) => hole_tri(a, holes, d).map(|x| !x),
        ExprKind::Bin(BinOp::And, a, b) => match (hole_tri(a, holes, d), hole_tri(b, holes, d)) {
            (Some(false), _) | (_, Some(false)) => Some(false),
            (Some(true), Some(true)) => Some(true),
            _ => None,
        },
        ExprKind::Bin(BinOp::Or, a, b) => match (hole_tri(a, holes, d), hole_tri(b, holes, d)) {
            (Some(true), _) | (_, Some(true)) => Some(true),
            (Some(false), Some(false)) => Some(false),
            _ => None,
        },
        ExprKind::Bin(BinOp::Implies, a, b) => {
            match (hole_tri(a, holes, d), hole_tri(b, holes, d)) {
                (Some(false), _) | (_, Some(true)) => Some(true),
                (Some(true), Some(false)) => Some(false),
                _ => None,
            }
        }
        ExprKind::Cond(c, a, b) => match hole_tri(c, holes, d) {
            Some(true) => hole_tri(a, holes, d),
            Some(false) => hole_tri(b, holes, d),
            None => match (hole_tri(a, holes, d), hole_tri(b, holes, d)) {
                (Some(x), Some(y)) if x == y => Some(x),
                _ => None,
            },
        },
        ExprKind::Bin(op @ (BinOp::Eq | BinOp::Ne), a, b) => {
            let (ExprKind::Name(x), ExprKind::Name(y)) = (&a.kind, &b.kind) else {
                return None;
            };
            let (h, o) = match (hole(x), hole(y)) {
                (Some(h), None) => (h, y),
                (None, Some(h)) => (h, x),
                _ => return None,
            };
            if holes[h].flag {
                return None;
            }
            let eq = holes[h].options[usize::from(d.0[h])] == *o;
            Some(eq == (*op == BinOp::Eq))
        }
        _ => None,
    }
}
