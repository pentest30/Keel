//! Order and conditions of the effects: what runs before what, on which condition, and what can
//! stop the program between two lasting writes.
//!
//! The reader of the code gives the ways through each method (`flows`, docs/effects-format.md);
//! the catalogue says which calls write. Everything is told in the method where two writes part,
//! and composed through the ids of the paths. In doubt the answer is `maybe` or `unknown` with
//! the reason. It is about ways through the code, not values: two tests of one value are two
//! tests. Nothing here is a guarantee on the program.

use crate::effects::{Call, Form, Inventory, kind_of};
use serde::Serialize;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::rc::Rc;

/// What the report does not see, printed with it.
pub const SCOPE: &str = "Read from the ways through the code, not from a run: two tests of the same value count as two, so some windows cannot happen. What a library or a framework runs around a method (a retry, a transaction, a mediator's behaviours) is not seen. A window is not a defect, and no window is not a proof. The process may stop anywhere, in every window.";

const NOWHERE: &str = "no way through the code leads to it";
const SAME_CALL: &str = "run by the same call";

// ---------------------------------------------------------------- what the reader gives

#[derive(Clone, Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Fork {
    to: usize,
    why: String,
}

/// The calls that found nothing under the same key, and those that read what is kept.
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Fills {
    read: Vec<String>,
    from: Vec<String>,
}

/// One point of a flow: 0 is the start, 1 the normal end, 2 the end by an exception.
#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields, default)]
pub(crate) struct Point {
    line: u32,
    /// All of these run here.
    calls: Vec<String>,
    /// One of these runs here.
    one_of: Vec<String>,
    /// These may run here.
    maybe: Vec<String>,
    quote: Option<String>,
    /// These calls keep in a cache what was read because the cache held nothing.
    fills: Option<Fills>,
    /// Why the calls are not over when the point is left.
    later: Option<String>,
    /// The calls that are over when the point is left.
    over: Vec<String>,
    /// The calls that give the sequence this point moves on.
    reads: Vec<String>,
    waits: Option<String>,
    cancel: bool,
    test: Option<String>,
    is: Vec<String>,
    #[serde(rename = "loop")]
    turns: bool,
    catch: Option<String>,
    yields: Option<String>,
    again: bool,
    forks: Vec<Fork>,
    next: Vec<usize>,
    throws: Vec<usize>,
}

impl Point {
    fn hops(&self) -> impl Iterator<Item = &String> {
        self.calls.iter().chain(&self.one_of).chain(&self.maybe)
    }

    fn all(&self) -> impl Iterator<Item = usize> {
        let forks = self.forks.iter().map(|f| f.to);
        self.next.iter().chain(&self.throws).copied().chain(forks)
    }
}

/// The ways through one method.
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Flow {
    pub(crate) of: String,
    place: Option<String>,
    source: String,
    #[serde(default)]
    leads: BTreeMap<String, String>,
    #[serde(default)]
    points: Vec<Point>,
    #[serde(default)]
    unplaced: Vec<String>,
    unknown: Option<String>,
}

impl Flow {
    fn place(&self) -> &str {
        self.place.as_deref().unwrap_or(&self.of)
    }
}

/// Checks what the types do not say: every index and every name leads somewhere.
pub(crate) fn check(flows: &[Flow]) -> Result<(), String> {
    let mut names = HashSet::new();
    for (i, f) in flows.iter().enumerate() {
        if !names.insert(f.of.as_str()) {
            return Err(format!("flows[{i}].of: '{}' given twice", f.of));
        }
    }
    for (i, f) in flows.iter().enumerate() {
        if let Some(to) = f.leads.values().find(|to| !names.contains(to.as_str())) {
            return Err(format!("flows[{i}].leads: no flow is of '{to}'"));
        }
        if f.unknown.is_some() != f.points.is_empty() {
            return Err(format!("flows[{i}]: points, or why they are unknown"));
        }
        if f.unknown.is_none() && f.points.len() < 3 {
            return Err(format!(
                "flows[{i}].points: the start and the two ends are missing"
            ));
        }
        for (j, p) in f.points.iter().enumerate() {
            if p.all().any(|to| to >= f.points.len()) {
                return Err(format!("flows[{i}].points[{j}]: leads to no point"));
            }
            if p.is.len() != if p.test.is_some() { p.next.len() } else { 0 } {
                return Err(format!(
                    "flows[{i}].points[{j}].is: one for each way of the test"
                ));
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- the answers

/// How a call stands to another one that starts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Before {
    /// No way reaches the second without the first being over.
    Always,
    /// Some way has the first over, then the second.
    Maybe,
    /// The second may start while the first runs, or the reader does not know when one runs.
    Unknown(String),
}

/// Two lasting writes of an entry, by their ids.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Pair<'a> {
    pub first: &'a str,
    pub then: &'a str,
    pub order: Before,
}

/// A test and the side that leads to the write.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Condition {
    pub test: String,
    pub is: String,
    pub line: u32,
}

/// What a call of the method ends up writing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Effect {
    pub callee: String,
    pub kind: String,
    pub source: String,
    pub line: u32,
    /// It only keeps in a cache what a query read, because the cache held nothing.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub fill: bool,
}

/// A call of the method that writes, itself or further down. When several classes may answer one
/// call, there is one for each class that writes, with the same letter.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Write {
    pub call: String,
    /// Its name in the text.
    pub letter: String,
    pub line: u32,
    /// The call as it is written, when several classes may answer it, and how many may.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub one_of: Option<usize>,
    /// Whatever the class that answers, all it writes only fills a cache after a miss.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub fill: bool,
    pub effects: Vec<Effect>,
    pub conditions: Vec<Condition>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StopKind {
    /// A test, and the side that leaves.
    Leaves,
    /// A call that may throw.
    Throws,
    /// The first call may fail once it has written.
    AfterWrite,
    /// The reader of the sequence may not ask for more.
    Yields,
}

/// A way out between two writes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Stop {
    pub what: String,
    pub line: u32,
    pub kind: StopKind,
    /// It is given a cancellation token.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cancel: bool,
}

/// Two writes with none in between, and what can stop the program there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Window {
    pub first: String,
    pub then: String,
    /// The second never starts without the first being over.
    pub always: bool,
    /// Only when an exception was caught on the way.
    pub after_exception: bool,
    /// From one turn of a loop to the next.
    pub next_turn: bool,
    /// The line where the transaction around both is opened.
    pub transaction: Option<u32>,
    /// Every way between them runs again the function that opens the transaction of the first
    /// one: the line where it is opened. What commits on its own is kept all the same.
    pub retry: Option<u32>,
    /// One of the two only fills a cache after a miss. The writes before and after it have a
    /// window of their own, as if it was not there.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub fill: bool,
    pub stops: Vec<Stop>,
}

/// Why a window is counted, not told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Apart {
    Retry,
    Fill,
}

impl Window {
    fn apart(&self) -> Option<Apart> {
        match self {
            w if w.retry.is_some() => Some(Apart::Retry),
            // In a transaction that is undone, the cache would keep what was never saved.
            w if w.fill && w.transaction.is_none() => Some(Apart::Fill),
            _ => None,
        }
    }
}

/// Two writes whose order the reader does not know.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Overlap {
    pub first: String,
    pub then: String,
    pub why: String,
}

/// One method: its writes, their windows, the orders that are not known.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Method {
    pub method: String,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unknown: Option<String>,
    pub writes: Vec<Write>,
    pub windows: Vec<Window>,
    pub overlaps: Vec<Overlap>,
    /// The same by letters: one for two calls, whatever the number of classes that answer them.
    #[serde(skip)]
    pub told: Told,
    /// The calls from here on down that the catalogue does not know: they may write too.
    pub may_write: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Told {
    pub windows: Vec<Window>,
    pub overlaps: Vec<Overlap>,
}

/// Where to start reading for an entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Start {
    pub entry: String,
    /// The entry itself or, when no write follows another there, the methods that its writes
    /// lead to, and so on down. None: no write is known to follow another anywhere below.
    pub methods: Vec<String>,
    /// How many calls on its paths the catalogue does not know, and what they call: they may
    /// write too, what matters most first. With one of them, the absence of a window says nothing.
    pub unknown: usize,
    pub may_write: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub program: String,
    pub commit: String,
    pub sha256: String,
    pub entries: Vec<String>,
    pub starts: Vec<Start>,
    /// The methods where a lasting write may follow another; callers before what they call.
    pub methods: Vec<Method>,
    /// The other methods that write: once, or one write or another.
    pub quiet: Vec<String>,
    /// The calls the catalogue does not know: they may write too.
    pub may_write: Vec<String>,
    /// Those that only log or print, and are not counted among them.
    pub only_say: Vec<String>,
    /// Those that run a function told where it is written, at least once.
    pub told_elsewhere: Vec<String>,
    pub scope: &'static str,
}

// ---------------------------------------------------------------- one method

const NOT: u64 = 1;
const OVER: u64 = 2;

/// For one call, how it may stand when each point is entered: not over, over, or still running
/// for the reason of each further bit.
struct States {
    at: Vec<u64>,
    whys: Vec<String>,
}

impl States {
    fn order(&self, bits: u64) -> Option<Before> {
        if bits > (NOT | OVER) {
            let first = (bits >> 2).trailing_zeros() as usize;
            return Some(Before::Unknown(self.whys[first].clone()));
        }
        match bits {
            OVER => Some(Before::Always),
            b if b & OVER != 0 => Some(Before::Maybe),
            _ => None,
        }
    }
}

/// The transactions of a method, point by point.
struct Transactions {
    /// The line that opened the one that is open here, whatever the way.
    open: Vec<Option<u32>>,
    opens: Vec<bool>,
    closes: HashSet<usize>,
}

/// The classes that may answer one call.
#[derive(Clone, Copy)]
struct Choice<'a> {
    hops: &'a [String],
    quote: Option<&'a str>,
    /// One of them runs: there is no other.
    sure: bool,
}

impl Choice<'_> {
    fn holds(&self, hop: &str) -> bool {
        has(self.hops, hop)
    }
}

struct Body<'a> {
    flow: &'a Flow,
    /// The points that hold each hop; none for one the reader could not place.
    at: BTreeMap<&'a str, Vec<usize>>,
    /// The hops that run from each fork on.
    forked: HashMap<usize, HashSet<&'a str>>,
    /// For a call or, with `true`, for whichever class answers it.
    states: RefCell<HashMap<(&'a str, bool), Rc<States>>>,
}

fn has(hops: &[String], hop: &str) -> bool {
    hops.iter().any(|h| h == hop)
}

/// The points reached from `from` through `to`.
fn reached(
    n: usize,
    from: impl IntoIterator<Item = usize>,
    to: impl Fn(usize) -> Vec<usize>,
) -> Vec<bool> {
    let mut seen = vec![false; n];
    let mut next: Vec<usize> = from.into_iter().collect();
    while let Some(p) = next.pop() {
        if !std::mem::replace(&mut seen[p], true) {
            next.extend(to(p));
        }
    }
    seen
}

/// The edges of `to`, the other way round.
fn back(n: usize, to: impl Fn(usize) -> Vec<usize>) -> Vec<Vec<usize>> {
    let mut from = vec![Vec::new(); n];
    for p in 0..n {
        for t in to(p) {
            from[t].push(p);
        }
    }
    from
}

impl<'a> Body<'a> {
    fn new(flow: &'a Flow) -> Body<'a> {
        let points = &flow.points;
        let mut at: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for hop in flow.unplaced.iter().chain(flow.leads.keys()) {
            at.entry(hop).or_default();
        }
        for (i, p) in points.iter().enumerate() {
            for hop in p.hops() {
                at.entry(hop).or_default().push(i);
            }
        }
        let mut forked = HashMap::new();
        for f in points.iter().flat_map(|p| &p.forks) {
            let inside = reached(points.len(), [f.to], |p| {
                points[p].all().filter(|t| *t > 2).collect()
            });
            let hops = (0..points.len())
                .filter(|p| inside[*p])
                .flat_map(|p| points[p].hops());
            forked.insert(f.to, hops.map(String::as_str).collect());
        }
        Body {
            flow,
            at,
            forked,
            states: RefCell::default(),
        }
    }

    fn points(&self) -> &'a [Point] {
        &self.flow.points
    }

    fn held(&self, hop: &str) -> &[usize] {
        self.at.get(hop).map_or(&[], Vec::as_slice)
    }

    /// The classes among which one answers the call that this one answers, if there are several.
    /// Next to a call that runs, what `maybe` runs is not another answer to it.
    fn choice(&self, hop: &str) -> Option<Choice<'a>> {
        let held = self.held(hop);
        let of = |i: &usize| {
            let p = &self.points()[*i];
            let sure = has(&p.one_of, hop);
            let alone = p.calls.is_empty() && p.one_of.is_empty() && has(&p.maybe, hop);
            (sure || alone).then(|| Choice {
                hops: if sure { &p.one_of } else { &p.maybe },
                quote: p.quote.as_deref(),
                sure,
            })
        };
        let first = held.first().and_then(of)?;
        let same = |c: Choice| (c.hops, c.quote, c.sure) == (first.hops, first.quote, first.sure);
        let one = first.hops.len() > 1
            && held.iter().all(|p| of(p).is_some_and(same))
            && first.hops.iter().all(|h| self.held(h) == held);
        one.then_some(first)
    }

    fn states(&self, hop: &'a str, whoever: bool) -> Rc<States> {
        let key = (hop, whoever);
        if let Some(known) = self.states.borrow().get(&key) {
            return known.clone();
        }
        let choice = self.choice(hop).filter(|_| whoever);
        let found = Rc::new(self.follow(hop, choice));
        self.states.borrow_mut().insert(key, found.clone());
        found
    }

    /// Follows every way from the start with how the call stands; with `whoever`, whichever
    /// class answers it.
    fn follow(&self, hop: &str, whoever: Option<Choice>) -> States {
        let points = self.points();
        let mut whys: Vec<String> = Vec::new();
        let mut running = |why: &str| {
            let i = whys.iter().position(|w| w == why).unwrap_or_else(|| {
                whys.push(why.to_string());
                whys.len() - 1
            });
            1u64 << (2 + i.min(61))
        };
        let mut at = vec![0u64; points.len()];
        let mut next = vec![(0usize, NOT)];
        while let Some((i, state)) = next.pop() {
            if at[i] & state != 0 {
                continue;
            }
            at[i] |= state;
            let p = &points[i];
            let (runs, may) = (
                has(&p.calls, hop) || (has(&p.one_of, hop) && whoever.is_some_and(|c| c.sure)),
                has(&p.one_of, hop) || has(&p.maybe, hop),
            );
            let mut left = vec![state];
            if runs || may {
                let after = p.later.as_deref().map_or(OVER, &mut running);
                left = if runs {
                    vec![after]
                } else {
                    vec![state, after]
                };
            }
            let mut failed = state;
            if has(&p.over, hop) {
                left.iter_mut()
                    .filter(|s| **s > OVER)
                    .for_each(|s| *s = OVER);
                if failed > OVER {
                    failed = NOT;
                }
            }
            for f in &p.forks {
                if self.forked[&f.to].contains(hop) {
                    left = vec![running(&f.why)];
                    failed = left[0];
                }
            }
            for f in &p.forks {
                let other = p
                    .forks
                    .iter()
                    .find(|o| o.to != f.to && self.forked[&o.to].contains(hop));
                next.push((f.to, other.map_or(state, |o| running(&o.why))));
            }
            next.extend(p.next.iter().flat_map(|t| left.iter().map(|s| (*t, *s))));
            next.extend(p.throws.iter().map(|t| (*t, failed)));
        }
        States { at, whys }
    }

    /// How `a` stands when `b` starts.
    fn order(&self, a: &'a str, b: &'a str) -> Option<Before> {
        self.order_of(a, false, b)
    }

    /// The same; with `whoever`, for whichever class answers the first call.
    fn order_of(&self, a: &'a str, whoever: bool, b: &'a str) -> Option<Before> {
        if let Some(why) = &self.flow.unknown {
            return (a < b).then(|| Before::Unknown(format!("{}: {why}", self.flow.of)));
        }
        if self.held(a).is_empty() || self.held(b).is_empty() {
            return (a < b).then(|| Before::Unknown(NOWHERE.into()));
        }
        let states = self.states(a, whoever);
        let bits = self.held(b).iter().fold(0, |bits, p| bits | states.at[*p]);
        let together = self.held(b).iter().map(|p| &self.points()[*p]).any(|p| {
            let place = |hop: &str| p.hops().position(|h| h == hop);
            let either = has(&p.one_of, a) && has(&p.one_of, b)
                || self.choice(a).is_some_and(|c| c.holds(b));
            a != b && !either && place(a) < place(b) && place(a).is_some()
        });
        match states.order(bits) {
            Some(Before::Unknown(why)) => Some(Before::Unknown(why)),
            _ if together => Some(Before::Unknown(SAME_CALL.into())),
            known => known,
        }
    }

    /// How the call stands when the method ends normally.
    fn ended(&self, hop: &'a str) -> Option<Before> {
        if self.flow.unknown.is_some() || self.held(hop).is_empty() {
            return Some(Before::Maybe);
        }
        let states = self.states(hop, false);
        // A method that never ends normally lets nothing follow.
        if states.at[1] == 0 {
            Some(Before::Always)
        } else {
            states.order(states.at[1])
        }
    }

    // ------------------------------------------------------------ conditions

    /// The ways of a choice: the next points, and the catches that an exception leads to. Each
    /// with the condition it stands for, when it has one.
    fn choices(&self, i: usize, caught: &[Option<usize>]) -> Vec<(usize, Option<Condition>)> {
        let p = &self.points()[i];
        let mut all: Vec<_> = p
            .next
            .iter()
            .enumerate()
            .map(|(k, to)| {
                let condition = |test: &String| Condition {
                    test: test.clone(),
                    is: p.is[k].clone(),
                    line: p.line,
                };
                (*to, p.test.as_ref().map(condition))
            })
            .collect();
        all.extend(p.forks.iter().map(|f| (f.to, None)));
        all.extend(p.throws.iter().filter_map(|t| {
            let c = &self.points()[caught[*t]?];
            Some((
                *t,
                Some(Condition {
                    test: c.catch.clone()?,
                    is: "caught".into(),
                    line: c.line,
                }),
            ))
        }));
        if all.is_empty() {
            all.extend(p.throws.iter().map(|t| (*t, None)));
        }
        all
    }

    /// What the calls depend on: the tests with a side that always leads to them and another
    /// that may not, and what these tests depend on.
    fn conditions(&self, hop: &str) -> Vec<Condition> {
        let points = self.points();
        let n = points.len();
        // The first catch that an exception leads to from each point. Where the next run starts,
        // the exception is over: a catch met from there is the one of another exception.
        let caught: Vec<Option<usize>> = (0..n)
            .map(|p| {
                let seen = reached(n, [p], |q| {
                    if points[q].catch.is_some() || points[q].again {
                        vec![]
                    } else {
                        points[q].all().collect()
                    }
                });
                (0..n).find(|q| seen[*q] && points[*q].catch.is_some())
            })
            .collect();
        let choices: Vec<_> = (0..n).map(|p| self.choices(p, &caught)).collect();
        // A call that fails goes elsewhere: this is told for the call. It does not make a condition
        // of the tests before it. A `throw` is a way like another.
        let fails = |p: usize, to: usize| {
            let p = &points[p];
            p.throws.contains(&to) && !p.next.is_empty() && !p.next.contains(&to)
        };
        let from = back(n, |p| {
            let ways = choices[p].iter().map(|c| c.0);
            ways.filter(|to| !fails(p, *to)).collect()
        });
        let functions: HashSet<usize> =
            points.iter().flat_map(|p| &p.forks).map(|f| f.to).collect();
        let ends = |p: usize| {
            choices[p].is_empty()
                || (points[p].again && choices[p].iter().all(|c| functions.contains(&c.0)))
        };
        // A test read only after them, as in the next turn of a loop, does not decide whether they run.
        let before = reached(n, functions.iter().copied().chain([0]), |p| {
            if self.held(hop).contains(&p) {
                vec![]
            } else {
                choices[p].iter().map(|c| c.0).collect()
            }
        });
        let mut found: BTreeMap<usize, Condition> = BTreeMap::new();
        // The calls, then with them the points that decide whether they run: a test whose two sides
        // lead to one of these decides nothing.
        let mut set: HashSet<usize> = self.held(hop).iter().copied().collect();
        loop {
            let leads = reached(n, set.iter().copied(), |p| from[p].clone());
            // A function that is only given on the way, and does not lead there, avoids nothing:
            // the way goes on without it.
            let given =
                |p: usize, to: usize| !leads[to] && points[p].forks.iter().any(|f| f.to == to);
            let avoids = reached(n, (0..n).filter(|p| ends(*p) && !set.contains(p)), |p| {
                let on_way = from[p].iter().copied();
                on_way
                    .filter(|q| !set.contains(q) && !given(*q, p))
                    .collect()
            });
            let sure = |to: usize| leads[to] && (set.contains(&to) || !avoids[to]);
            let may_not = |p: usize, to: usize| avoids[to] && !given(p, to) && !fails(p, to);
            let decide: Vec<usize> = (0..n)
                .filter(|p| before[*p] && !set.contains(p))
                .filter(|p| choices[*p].iter().any(|c| sure(c.0)))
                .filter(|p| choices[*p].iter().any(|c| may_not(*p, c.0)))
                .collect();
            if decide.is_empty() {
                break;
            }
            for p in &decide {
                let sides = choices[*p].iter().filter(|c| sure(c.0));
                let sides: Vec<_> = sides.filter_map(|c| c.1.clone()).collect();
                // A way that no test chooses has no text.
                if let Some(first) = sides.first().cloned() {
                    let same = sides.iter().filter(|s| s.test == first.test);
                    let is: Vec<_> = same.map(|s| s.is.as_str()).collect();
                    let is = is.join(" or ");
                    found.insert(*p, Condition { is, ..first });
                }
            }
            set.extend(decide);
        }
        let held = self.held(hop).iter().map(|p| &points[*p]);
        let chosen = held.filter(|p| has(&p.one_of, hop)).map(|p| Condition {
            test: p.quote.clone().unwrap_or_default(),
            is: bare(hop),
            line: p.line,
        });
        // Several ways may lead to one catch: it is told once.
        let mut all: Vec<Condition> = Vec::new();
        for c in found.into_values().chain(chosen) {
            if !all.contains(&c) {
                all.push(c);
            }
        }
        all
    }
}

/// A hop without its number and what leads to it.
fn bare(hop: &str) -> String {
    let name = shown(hop);
    name.rsplit_once('#').map_or(name, |(n, _)| n).to_string()
}

fn shown(hop: &str) -> &str {
    hop.strip_prefix(" > ").unwrap_or(hop)
}

// ---------------------------------------------------------------- the whole inventory

pub struct Orders<'a> {
    inventory: &'a Inventory,
    bodies: BTreeMap<&'a str, Body<'a>>,
    calls: HashMap<&'a str, &'a Call>,
}

/// Whether the catalogue leaves open what a call does: it may write. A mediator's send whose
/// handler is followed does not count, nor a call that a person has said where it leads.
fn may_write(c: &Call) -> bool {
    kind_of(c) == "unknown" && !c.handled && c.leads_to.is_empty() && !only_says(c)
}

/// Whether a call only gives a line to a log or to the console. Where that line goes is the
/// business of the log: it is no state of the program.
fn only_says(c: &Call) -> bool {
    let Some((class, name)) = c.callee.rsplit_once('.') else {
        return false;
    };
    let levels = [
        "Verbose",
        "Trace",
        "Debug",
        "Info",
        "Information",
        "Warn",
        "Warning",
        "Error",
        "Fatal",
    ];
    let leveled = |suffix: &str| levels.contains(&name.strip_suffix(suffix).unwrap_or(name));
    match class {
        "Microsoft.Extensions.Logging.LoggerExtensions" => {
            name.starts_with("Log") || name == "BeginScope"
        }
        "Microsoft.Extensions.Logging.ILogger" => {
            ["Log", "IsEnabled", "BeginScope"].contains(&name)
        }
        "Serilog.Log" | "Serilog.ILogger" => {
            leveled("") || ["Write", "IsEnabled", "ForContext"].contains(&name)
        }
        "NLog.Logger" | "NLog.ILogger" | "NLog.ILoggerBase" => {
            leveled("") || ["Log", "IsEnabled"].contains(&name)
        }
        "log4net.ILog" => leveled("Format"),
        "System.Console" => name == "Write" || name == "WriteLine",
        _ => false,
    }
}

/// Which unknown calls to name first: a send to code that was not found, then what may reach
/// another program or runs a function from elsewhere, and last what is named like a read or mostly
/// turns text and streams into values.
fn weight(c: &Call) -> usize {
    let mut parts = c.callee.rsplit('.');
    let name = parts.next().unwrap_or_default();
    let class = parts.next().unwrap_or_default();
    let class = &class[..class.find('<').unwrap_or(class.len())];
    let name = name.strip_suffix("Async").unwrap_or(name);
    let starts = |of: &[&str]| of.iter().any(|l| c.callee.starts_with(l));
    // `IsIn` asks, `Issue` does.
    let asks = [
        "Get", "Find", "Read", "Exists", "Is", "Has", "Contains", "Try",
    ]
    .iter()
    .filter_map(|a| name.strip_prefix(a))
    .any(|left| !left.starts_with(char::is_lowercase));
    if ["Send", "Publish", "Dispatch"].contains(&name) {
        0
    } else if c.unresolved.is_some()
        || name == "Invoke"
        || starts(&["System.Net."])
        || class.starts_with("ExecutionStrategy")
        || class == "IExecutionStrategy"
        || ["Client", "Channel", "Proxy"]
            .iter()
            .any(|e| class.ends_with(e))
    {
        1
    } else if asks
        || starts(&[
            "System.IO.",
            "System.Text.",
            "System.Xml.",
            "Newtonsoft.Json.",
            // It runs the converters of the code, which are not followed.
            "AutoMapper.",
        ])
    {
        3
    } else {
        2
    }
}

/// Whether a write to a cache that other programs share stays: Redis, `IDistributedCache`,
/// `HybridCache`. What a program keeps in its own memory goes with it.
fn stays_in_cache(callee: &str, name: &str) -> bool {
    let name = name.strip_suffix("Async").unwrap_or(name);
    if !callee.starts_with("StackExchange.Redis.") {
        let shared = ["Distributed.", "Hybrid."]
            .iter()
            .any(|l| callee.starts_with(&format!("Microsoft.Extensions.Caching.{l}")));
        return shared && !name.starts_with("Get") && name != "Refresh";
    }
    // In doubt a command writes: only these leave everything as it is.
    let begins = [
        "HashScan",
        "HashRandomField",
        "SetRandomMember",
        "SortedSetRandomMember",
        "SortedSetLength",
        "StreamPending",
        "StringLongestCommonSubsequence",
    ];
    let reads = [
        "StringGet",
        "StringGetBit",
        "StringGetLease",
        "StringGetRange",
        "StringGetWithExpiry",
        "StringLength",
        "StringBitCount",
        "StringBitPosition",
        "HashGet",
        "HashGetAll",
        "HashGetLease",
        "HashExists",
        "HashKeys",
        "HashValues",
        "HashLength",
        "HashStringLength",
        "HashFieldGetExpireDateTime",
        "HashFieldGetTimeToLive",
        "KeyExists",
        "KeyType",
        "KeyTimeToLive",
        "KeyExpireTime",
        "KeyIdleTime",
        "KeyDump",
        "KeyEncoding",
        "KeyFrequency",
        "KeyRefCount",
        "KeyRandom",
        "ListRange",
        "ListGetByIndex",
        "ListLength",
        "ListPosition",
        "ListPositions",
        "SetMembers",
        "SetContains",
        "SetLength",
        "SetScan",
        "SetCombine",
        "SetIntersectionLength",
        "SortedSetRangeByRank",
        "SortedSetRangeByRankWithScores",
        "SortedSetRangeByScore",
        "SortedSetRangeByScoreWithScores",
        "SortedSetRangeByValue",
        "SortedSetRank",
        "SortedSetScore",
        "SortedSetScores",
        "SortedSetScan",
        "SortedSetCombine",
        "SortedSetCombineWithScores",
        "SortedSetIntersectionLength",
        "StreamRead",
        "StreamRange",
        "StreamInfo",
        "StreamGroupInfo",
        "StreamConsumerInfo",
        "StreamLength",
        "GeoDistance",
        "GeoHash",
        "GeoPosition",
        "GeoRadius",
        "GeoSearch",
        "HyperLogLogLength",
        "Sort",
        "LockQuery",
        "ScriptEvaluateReadOnly",
        "DebugObject",
        "IdentifyEndpoint",
        "IsConnected",
        "Ping",
        "CreateBatch",
        "CreateTransaction",
    ];
    !reads.contains(&name) && !begins.iter().any(|b| name.starts_with(b))
}

/// Whether what a call does stays when the program stops. In doubt it does.
fn lasts(c: &Call) -> bool {
    let kind = kind_of(c);
    let name = c.callee.rsplit('.').next().unwrap_or_default();
    if c.lock.is_some() {
        return false;
    }
    if kind == "cache" {
        return stays_in_cache(&c.callee, name);
    }
    // Hangfire and Quartz keep their jobs in a database.
    let job = matches!(kind, "background" | "timer")
        && ["Hangfire.", "Quartz."]
            .iter()
            .any(|l| c.callee.starts_with(l));
    if let Some(request) = &c.request {
        return !["GET ", "HEAD ", "OPTIONS "]
            .iter()
            .any(|verb| request.starts_with(verb));
    }
    let reads = [
        "Get",
        "Read",
        "OpenRead",
        "OpenText",
        "Exists",
        "Enumerate",
        "Download",
        "Peek",
        "Receive",
        "Consume",
        "Subscribe",
        "BasicGet",
        "BasicConsume",
        "Start",
        "Seek",
        "Dispose",
        "Close",
    ];
    let kept = [
        "http",
        "db.write",
        "message.publish",
        "message.consume",
        "file",
    ]
    .contains(&kind)
        || job;
    kept && (name == "GetTempFileName"
        || name == "GetRequestStream"
        || !reads.iter().any(|r| name.starts_with(r)))
}

impl<'a> Orders<'a> {
    pub fn new(inventory: &'a Inventory) -> Result<Orders<'a>, String> {
        if inventory.flows.is_empty() {
            return Err(
                "the inventory has no flows: read the code again with a reader that writes them"
                    .into(),
            );
        }
        Ok(Orders {
            inventory,
            bodies: inventory
                .flows
                .iter()
                .map(|f| (f.of.as_str(), Body::new(f)))
                .collect(),
            calls: inventory
                .calls
                .iter()
                // One place may send what is handled on one path, and what is not on another.
                .filter(|c| c.handled)
                .chain(inventory.calls.iter().filter(|c| !c.handled))
                .map(|c| (c.place.as_str(), c))
                .collect(),
        })
    }

    fn call(&self, body: &Body, hop: &str) -> Option<&'a Call> {
        self.calls
            .get(format!("{}{hop}", body.flow.place()).as_str())
            .copied()
    }

    /// The flow of an entry.
    fn entry(&self, place: &str) -> Option<&Body<'a>> {
        let alone = self.bodies.get(place);
        alone.or_else(|| self.bodies.get(format!("{place} after {place}").as_str()))
    }

    /// The calls that write under a hop, itself or further down, each once.
    fn writes(&self, body: &Body<'a>, hop: &str) -> Vec<&'a Call> {
        self.under(body, hop, lasts)
    }

    // ------------------------------------------------------------ caches filled after a miss

    /// Whether a call only keeps in a cache what a query read, because the cache held nothing.
    /// The reader of the code knows the key, the test and the value; what each call does is
    /// checked here.
    fn fills(&self, body: &Body<'a>, hop: &str) -> bool {
        let ends = |c: &Call, names: &[&str]| {
            let name = c.callee.rsplit('.').next().unwrap_or_default();
            names.contains(&name.strip_suffix("Async").unwrap_or(name))
        };
        let filled = |f: &Fills| {
            let writes = self.writes(body, hop);
            let sets = !writes.is_empty()
                && writes
                    .iter()
                    .all(|c| kind_of(c) == "cache" && ends(c, &["Set", "SetString", "StringSet"]));
            let reads = |hops: &[String], kind: &str| {
                !hops.is_empty()
                    && hops.iter().all(|h| {
                        let all = self.under(body, h, |_| true);
                        all.iter().any(|c| kind_of(c) == kind) && !all.iter().any(|c| lasts(c))
                    })
            };
            sets && reads(&f.read, "cache") && reads(&f.from, "db.read")
        };
        let held = body.held(hop);
        !held.is_empty()
            && held
                .iter()
                .all(|p| body.points()[*p].fills.as_ref().is_some_and(filled))
    }

    /// The writes under a hop that do more than fill a cache after a miss.
    fn more_than_fills(&self, body: &Body<'a>, hop: &str) -> HashSet<&'a str> {
        let mut found = HashSet::new();
        let mut seen = HashSet::new();
        let mut next = vec![(body, hop.to_string())];
        while let Some((body, hop)) = next.pop() {
            if !seen.insert((body.flow.of.as_str(), hop.clone())) || self.fills(body, &hop) {
                continue;
            }
            if let Some(c) = self.call(body, &hop).filter(|c| lasts(c)) {
                found.insert(c.place.as_str());
            }
            if let Some(to) = body.flow.leads.get(&hop) {
                let to = &self.bodies[to.as_str()];
                next.extend(to.at.keys().map(|h| (to, h.to_string())));
            }
        }
        found
    }

    /// The calls of a kind under a hop, itself or further down, each once.
    fn under(&self, body: &Body<'a>, hop: &str, is: fn(&Call) -> bool) -> Vec<&'a Call> {
        let mut found: Vec<&Call> = self.call(body, hop).filter(|c| is(c)).into_iter().collect();
        let mut seen = HashSet::new();
        let mut next: Vec<&str> = body
            .flow
            .leads
            .get(hop)
            .map(String::as_str)
            .into_iter()
            .collect();
        while let Some(of) = next.pop() {
            if seen.insert(of) {
                let b = &self.bodies[of];
                let own =
                    b.at.keys()
                        .filter_map(|h| self.call(b, h))
                        .filter(|c| is(c));
                found.extend(own);
                next.extend(b.flow.leads.values().map(String::as_str));
            }
        }
        found.sort_by_key(|c| (&c.source, c.line, &c.place));
        found.dedup_by_key(|c| &c.place);
        found
    }

    // ------------------------------------------------------------ paths

    /// The body and the hop of each step of a path.
    fn steps(&self, entry: &Call, id: &'a str) -> Vec<(&Body<'a>, &'a str)> {
        let mut steps = Vec::new();
        let mut rest = &id[entry.id.len()..];
        let mut body = self.entry(&entry.place);
        while let Some(b) = body {
            let on_way = |hop: &&&str| {
                rest.strip_prefix(**hop)
                    .is_some_and(|r| r.is_empty() || r.starts_with(" > "))
            };
            let hop =
                b.at.keys()
                    .filter(on_way)
                    .filter(|h| h.len() == rest.len() || b.flow.leads.contains_key(**h))
                    .max_by_key(|h| h.len())
                    .map_or(rest, |h| *h);
            let hop = &rest[..hop.len()];
            steps.push((b, hop));
            rest = &rest[hop.len()..];
            body = if rest.is_empty() {
                None
            } else {
                b.flow.leads.get(hop).map(|of| &self.bodies[of.as_str()])
            };
        }
        steps
    }

    fn compare(&self, a: &[(&Body<'a>, &'a str)], b: &[(&Body<'a>, &'a str)]) -> Option<Before> {
        let common = a.iter().zip(b).take_while(|(x, y)| x.1 == y.1).count();
        let (Some(x), Some(y)) = (a.get(common), b.get(common)) else {
            return None;
        };
        // How the first write stands when the call that leads to it is over.
        let ended = |steps: &[(&Body<'a>, &'a str)]| {
            let each: Vec<_> = steps.iter().map(|(body, hop)| body.ended(hop)).collect();
            let unknown = |e: &&Option<Before>| matches!(e, Some(Before::Unknown(_)));
            if let Some(why) = each.iter().find(unknown) {
                return why.clone();
            }
            if each.contains(&None) {
                return None;
            }
            let always = each.iter().all(|e| *e == Some(Before::Always));
            Some(if always {
                Before::Always
            } else {
                Before::Maybe
            })
        };
        let here = match (x.0.order(x.1, y.1), ended(&a[common + 1..])) {
            (Some(Before::Unknown(why)), _) => Some(Before::Unknown(why)),
            (None, _) | (_, None) => None,
            (_, Some(Before::Unknown(why))) => Some(Before::Unknown(why)),
            (Some(Before::Always), Some(Before::Always)) => Some(Before::Always),
            _ => Some(Before::Maybe),
        };
        // A method above that runs again brings the second after the first of the turn before.
        here.or_else(|| {
            (0..common).find_map(
                |i| match (a[i].0.order(a[i].1, a[i].1)?, ended(&a[i + 1..])?) {
                    (Before::Unknown(why), _) | (_, Before::Unknown(why)) => {
                        Some(Before::Unknown(why))
                    }
                    _ => Some(Before::Maybe),
                },
            )
        })
    }

    /// Every two lasting writes of an entry where the first may come before the second. An
    /// unknown order is told once, from the one that starts first.
    pub fn pairs(&self, entry: &str) -> Vec<Pair<'a>> {
        let calls = &self.inventory.calls;
        let Some(entry) = calls
            .iter()
            .find(|c| c.form == Form::Entry && c.id == entry)
        else {
            return Vec::new();
        };
        let within = format!("{} > ", entry.id);
        let writes: Vec<_> = calls
            .iter()
            .filter(|c| c.id.starts_with(&within) && lasts(c))
            .map(|c| (c.id.as_str(), self.steps(entry, &c.id)))
            .collect();
        let mut pairs = Vec::new();
        for (first, a) in &writes {
            for (then, b) in writes.iter().filter(|w| w.0 != *first) {
                if let Some(order) = self.compare(a, b) {
                    pairs.push(Pair { first, then, order });
                }
            }
        }
        pairs
    }

    /// The pairs of every entry.
    pub fn all_pairs(&self) -> Vec<Pair<'a>> {
        let entries = self
            .inventory
            .calls
            .iter()
            .filter(|c| c.form == Form::Entry);
        entries.flat_map(|c| self.pairs(&c.id)).collect()
    }

    // ------------------------------------------------------------ windows

    /// Whether the method may still fail after its last write.
    fn fails_after(&self, of: &'a str, seen: &mut HashSet<&'a str>) -> bool {
        let body = &self.bodies[of];
        if !seen.insert(of) {
            return false;
        }
        if body.flow.unknown.is_some() {
            return true;
        }
        let points = body.points();
        let writers: Vec<&str> = body
            .at
            .keys()
            .copied()
            .filter(|h| !self.writes(body, h).is_empty())
            .collect();
        writers.iter().any(|hop| {
            let after = reached(points.len(), over_exits(body, hop), |p| {
                points[p].all().collect()
            });
            let leaves = |p: &usize| points[*p].throws.contains(&2);
            after[2]
                || body.held(hop).iter().any(leaves)
                    && body
                        .flow
                        .leads
                        .get(*hop)
                        .is_some_and(|to| self.fails_after(to, seen))
        })
    }

    /// Whether an iterator may throw once it has given an item.
    fn fails_between_items(&self, body: &Body<'a>, hop: &str) -> bool {
        let Some(to) = body.flow.leads.get(hop) else {
            return true;
        };
        let points = self.bodies[to.as_str()].points();
        let given = (0..points.len()).filter(|p| points[*p].yields.is_some());
        let after = reached(points.len(), given, |p| points[p].all().collect());
        points.is_empty()
            || (0..points.len()).any(|p| after[p] && p > 2 && !points[p].throws.is_empty())
    }

    /// The line of the transaction that is open on every way to a point.
    fn transactions(&self, body: &Body<'a>) -> Transactions {
        let points = body.points();
        let kind = |p: &Point, names: &[&str]| {
            p.hops()
                .chain(&p.over)
                .filter_map(|h| self.call(body, h))
                .any(|c| {
                    let name = c.callee.rsplit('.').next().unwrap_or_default();
                    kind_of(c) == "db.transaction" && names.iter().any(|n| name.starts_with(n))
                })
        };
        let opens: Vec<bool> = points.iter().map(|p| kind(p, &["Begin", "new"])).collect();
        let closes: HashSet<usize> = (0..points.len())
            .filter(|p| kind(&points[*p], &["Commit", "Rollback", "Complete", "Dispose"]))
            .collect();
        // 1: none open, 2: one open.
        let (mut at, mut line) = (vec![0u8; points.len()], vec![0; points.len()]);
        let mut next = vec![(0usize, 1u8, 0u32)];
        while let Some((p, state, opened)) = next.pop() {
            if at[p] & state != 0 {
                continue;
            }
            at[p] |= state;
            line[p] = opened;
            let after = if closes.contains(&p) {
                (1, 0)
            } else if opens[p] {
                (2, points[p].line)
            } else {
                (state, opened)
            };
            next.extend(points[p].next.iter().map(|t| (*t, after.0, after.1)));
            let failed = if closes.contains(&p) {
                (1, 0)
            } else {
                (state, opened)
            };
            next.extend(
                points[p]
                    .throws
                    .iter()
                    .chain(points[p].forks.iter().map(|f| &f.to))
                    .map(|t| (*t, failed.0, failed.1)),
            );
        }
        Transactions {
            open: (0..points.len())
                .map(|p| (at[p] == 2).then_some(line[p]))
                .collect(),
            opens,
            closes,
        }
    }

    fn windows(&self, body: &Body<'a>, writers: &[&'a str]) -> Vec<Window> {
        let points = body.points();
        let n = points.len();
        let writes = |p: usize| points[p].hops().any(|h| writers.contains(&h.as_str()));
        // Past another write, there is a nearer window; past one that failed, there is not.
        let near = |p: usize| -> Vec<usize> {
            let all = &points[p];
            let forks = all.forks.iter().map(|f| f.to);
            if writes(p) {
                all.throws.clone()
            } else {
                all.next
                    .iter()
                    .chain(&all.throws)
                    .copied()
                    .chain(forks)
                    .collect()
            }
        };
        let from_near = back(n, near);
        let from_all = back(n, |p| points[p].all().collect());
        let Transactions {
            open,
            opens,
            closes,
        } = self.transactions(body);
        // Where a function starts again because it failed: a loop is not thrown into its next turn.
        let thrown: HashSet<usize> = points.iter().flat_map(|p| &p.throws).copied().collect();
        let retakes = |p: usize| points[p].again && thrown.contains(&p);
        let mut found = Vec::new();
        for a in writers {
            let start = over_exits(body, a);
            let after = reached(n, start.iter().copied(), near);
            for b in writers {
                let to = body.held(b);
                if !to.iter().any(|p| after[*p]) {
                    continue;
                }
                let always = match body.order(a, b) {
                    Some(Before::Unknown(_)) | None => continue,
                    Some(order) => {
                        order == Before::Always
                            && body
                                .flow
                                .leads
                                .get(*a)
                                .is_none_or(|of| self.always_writes(of, &mut HashSet::new()))
                    }
                };
                // The loops that hold the second write.
                let turns: HashSet<usize> = (0..n)
                    .filter(|p| points[*p].again)
                    .filter(|p| {
                        let heads = &points[*p].next;
                        let inside = reached(n, [*p], |q| {
                            if heads.contains(&q) {
                                vec![]
                            } else {
                                from_all[q].clone()
                            }
                        });
                        to.iter().any(|b| inside[*b])
                    })
                    .collect();
                let way = |throws: bool, turn: bool| {
                    let step = |p: usize| -> Vec<usize> {
                        if !turn && turns.contains(&p) {
                            return Vec::new();
                        }
                        if throws {
                            near(p)
                        } else if writes(p) {
                            Vec::new()
                        } else {
                            points[p]
                                .next
                                .iter()
                                .copied()
                                .chain(points[p].forks.iter().map(|f| f.to))
                                .collect()
                        }
                    };
                    let seen = reached(n, start.iter().copied(), step);
                    to.iter().any(|p| seen[*p])
                };
                let (after_exception, next_turn) = if way(false, false) {
                    (false, false)
                } else if way(false, true) {
                    (false, true)
                } else if way(true, false) {
                    (true, false)
                } else {
                    (true, true)
                };
                let before = reached(n, to.iter().copied(), |p| {
                    from_near[p]
                        .iter()
                        .copied()
                        .filter(|q| !to.contains(q))
                        .collect()
                });
                let still = reached(n, to.iter().copied(), |p| from_all[p].clone());
                let between: Vec<usize> = (0..n)
                    .filter(|p| after[*p] && before[*p] && !to.contains(p))
                    .collect();
                let mut stops = Vec::new();
                if body
                    .held(a)
                    .iter()
                    .any(|p| points[*p].throws.iter().any(|t| !still[*t]))
                    && body
                        .flow
                        .leads
                        .get(*a)
                        .is_some_and(|of| self.fails_after(of, &mut HashSet::new()))
                {
                    stops.push(Stop {
                        what: shown(a).into(),
                        line: points[body.held(a)[0]].line,
                        kind: StopKind::AfterWrite,
                        cancel: false,
                    });
                }
                for p in &between {
                    self.stops(body, &points[*p], &still, &before, next_turn, &mut stops);
                }
                stops.dedup();
                let opened = body.held(a).first().and_then(|p| open[*p]).filter(|_| {
                    body.held(a).iter().all(|p| open[*p].is_some())
                        && !between.iter().any(|p| closes.contains(p))
                });
                // Without the points of `closed`, whether a way is left.
                let left = |closed: &dyn Fn(usize) -> bool| {
                    let free = |all: Vec<usize>| -> Vec<usize> {
                        all.into_iter().filter(|p| !closed(*p)).collect()
                    };
                    let seen = reached(n, free(start.clone()), |p| free(near(p)));
                    to.iter().any(|p| seen[*p])
                };
                let held = body.held(a);
                let retry = held.first().and_then(|p| open[*p]).filter(|line| {
                    held.iter().all(|p| open[*p] == Some(*line))
                        && !left(&retakes)
                        && !left(&|p| opens[p] && points[p].line == *line)
                });
                found.push(Window {
                    first: shown(a).into(),
                    then: shown(b).into(),
                    always,
                    after_exception,
                    next_turn,
                    transaction: opened,
                    retry,
                    fill: false,
                    stops,
                });
            }
        }
        found
    }

    /// Whether the second write never starts without the call of the first one being over and
    /// having written, whichever class answers it.
    fn always(&self, body: &Body<'a>, a: &'a str, b: &'a str) -> bool {
        let writes = |hop: &str| match body.flow.leads.get(hop) {
            Some(of) => self.always_writes(of, &mut HashSet::new()),
            None => self.call(body, hop).is_some_and(lasts),
        };
        body.order_of(a, true, b) == Some(Before::Always)
            && match body.choice(a) {
                Some(c) => c.hops.iter().all(|h| writes(h)),
                None => writes(a),
            }
    }

    /// The windows and the overlaps by letters: what the classes that answer one call have in
    /// common is said once. Those that do not stop in the same places stay apart.
    fn told(
        &self,
        body: &Body<'a>,
        letters: &BTreeMap<&'a str, String>,
        windows: &[Window],
        overlaps: &[Overlap],
    ) -> Told {
        let hop = |call: &str| {
            let is = |h: &&&str| shown(h) == call;
            letters.iter().find(|(h, _)| is(h)).expect("a write")
        };
        let mut told = Told::default();
        for w in windows {
            let ((a, first), (b, then)) = (hop(&w.first), hop(&w.then));
            let (after, mut others): (Vec<Stop>, Vec<Stop>) = w
                .stops
                .iter()
                .cloned()
                .partition(|s| s.kind == StopKind::AfterWrite);
            let mut same = told.windows.iter_mut().filter(|o| {
                let left = o.stops.iter().filter(|s| s.kind != StopKind::AfterWrite);
                (&o.first, &o.then, o.fill) == (first, then, w.fill)
                    && (o.after_exception, o.next_turn) == (w.after_exception, w.next_turn)
                    && (o.transaction, o.retry) == (w.transaction, w.retry)
                    && left.eq(&others)
            });
            if let Some(known) = same.next() {
                for s in after.into_iter().rev() {
                    if !known.stops.contains(&s) {
                        let last = known
                            .stops
                            .iter()
                            .rposition(|s| s.kind == StopKind::AfterWrite);
                        known.stops.insert(last.map_or(0, |i| i + 1), s);
                    }
                }
                continue;
            }
            let mut stops = after;
            stops.append(&mut others);
            told.windows.push(Window {
                first: first.clone(),
                then: then.clone(),
                always: w.always || self.always(body, a, b),
                stops,
                ..w.clone()
            });
        }
        for o in overlaps {
            let o = Overlap {
                first: hop(&o.first).1.clone(),
                then: hop(&o.then).1.clone(),
                why: o.why.clone(),
            };
            if !told.overlaps.contains(&o) {
                told.overlaps.push(o);
            }
        }
        told
    }

    /// Whether a method writes each time it ends normally.
    fn always_writes(&self, of: &'a str, seen: &mut HashSet<&'a str>) -> bool {
        let body = &self.bodies[of];
        seen.insert(of)
            && body.at.keys().any(|hop| {
                body.ended(hop) == Some(Before::Always)
                    && match body.flow.leads.get(*hop) {
                        Some(to) => self.always_writes(to, seen),
                        None => self.call(body, hop).is_some_and(lasts),
                    }
            })
    }

    /// The ways out of one point that no longer lead to the second write.
    fn stops(
        &self,
        body: &Body<'a>,
        p: &Point,
        still: &[bool],
        before: &[bool],
        next_turn: bool,
        stops: &mut Vec<Stop>,
    ) {
        let mut add = |what: &str, kind, cancel| {
            if !stops
                .iter()
                .any(|s: &Stop| s.what == what && s.kind == kind)
            {
                stops.push(Stop {
                    what: what.into(),
                    line: p.line,
                    kind,
                    cancel,
                });
            }
        };
        if let Some(test) = p.test.as_ref().filter(|_| !(p.turns && next_turn)) {
            for (is, to) in p.is.iter().zip(&p.next) {
                if !still[*to] {
                    add(&format!("{test} | {is}"), StopKind::Leaves, false);
                }
            }
        }
        if let Some(given) = &p.yields {
            add(given, StopKind::Yields, false);
        }
        // What this very call sets going has started when it throws.
        let started = p.forks.iter().any(|f| before[f.to]);
        if !started && p.throws.iter().any(|t| !still[*t]) {
            let mut names: Vec<&String> = p.hops().collect();
            if names.is_empty() {
                names.extend(&p.over);
            }
            if names.is_empty() && p.waits.is_none() {
                names.extend(p.reads.iter().filter(|h| self.fails_between_items(body, h)));
            }
            for hop in &names {
                add(shown(hop), StopKind::Throws, p.cancel);
            }
            if let Some(waits) = p.waits.as_ref().filter(|_| names.is_empty()) {
                add(waits, StopKind::Throws, p.cancel);
            }
        }
    }

    // ------------------------------------------------------------ the report

    /// The writes of a method, their windows and the orders not known.
    pub fn method(&self, of: &str) -> Option<Method> {
        let body = self.bodies.get(of)?;
        let mut writers: Vec<(usize, &'a str, Vec<&Call>)> = body
            .at
            .iter()
            .map(|(hop, at)| {
                (
                    at.first().copied().unwrap_or(usize::MAX),
                    *hop,
                    self.writes(body, hop),
                )
            })
            .filter(|w| !w.2.is_empty())
            .collect();
        writers.sort_by_key(|w| (body.points().get(w.0).map(|p| p.line), w.0));
        let hops: Vec<&str> = writers.iter().map(|w| w.1).collect();
        let known = body.flow.unknown.is_none();
        let mut overlaps = Vec::new();
        for a in &hops {
            for b in &hops {
                if let Some(Before::Unknown(why)) = body.order(a, b).filter(|_| known) {
                    overlaps.push(Overlap {
                        first: shown(a).into(),
                        then: shown(b).into(),
                        why,
                    });
                }
            }
        }
        let doubts = body.at.keys();
        let doubts = doubts.flat_map(|hop| self.under(body, hop, may_write));
        let mut letters: BTreeMap<&str, String> = BTreeMap::new();
        for hop in &hops {
            if !letters.contains_key(hop) {
                let next = letter(letters.values().collect::<BTreeSet<_>>().len());
                let one: Vec<&str> = match body.choice(hop) {
                    Some(c) => hops.iter().copied().filter(|h| c.holds(h)).collect(),
                    None => vec![hop],
                };
                letters.extend(one.into_iter().map(|h| (h, next.clone())));
            }
        }
        // One call fills a cache when each class that answers it does nothing else.
        let more: BTreeMap<&str, HashSet<&str>> = hops
            .iter()
            .map(|h| (*h, self.more_than_fills(body, h)))
            .collect();
        let is_fill = |hop: &str| {
            let same = letters.iter().filter(|(_, l)| **l == letters[hop]);
            same.into_iter().all(|(h, _)| more[h].is_empty())
        };
        let mut windows = Vec::new();
        if known {
            let (fills, others): (Vec<&str>, Vec<&str>) = hops.iter().partition(|h| is_fill(h));
            windows = self.windows(body, &others);
            if !fills.is_empty() {
                let is = |call: &str| fills.iter().any(|h| shown(h) == call);
                let all = self.windows(body, &hops).into_iter();
                let with = all.filter(|w| is(&w.first) || is(&w.then));
                windows.extend(with.map(|w| Window { fill: true, ..w }));
                let place = |call: &str| hops.iter().position(|h| shown(h) == call);
                windows.sort_by_key(|w| (place(&w.first), place(&w.then)));
            }
        }
        Some(Method {
            may_write: ranked(doubts),
            method: body.flow.of.clone(),
            source: body.flow.source.clone(),
            unknown: body.flow.unknown.clone(),
            told: self.told(body, &letters, &windows, &overlaps),
            windows,
            overlaps,
            writes: writers
                .into_iter()
                .map(|(at, hop, calls)| Write {
                    call: shown(hop).into(),
                    letter: letters[hop].clone(),
                    quote: body.choice(hop).and_then(|c| c.quote).map(Into::into),
                    one_of: body.choice(hop).map(|c| c.hops.len()),
                    fill: known && is_fill(hop),
                    line: body.points().get(at).map_or(0, |p| p.line),
                    effects: calls
                        .into_iter()
                        .map(|c| Effect {
                            callee: c.callee.clone(),
                            kind: kind_of(c).into(),
                            source: c.source.clone(),
                            line: c.line,
                            fill: !more[hop].contains(c.place.as_str()),
                        })
                        .collect(),
                    conditions: if known {
                        body.conditions(hop)
                    } else {
                        Vec::new()
                    },
                })
                .collect(),
        })
    }

    pub fn report(&self) -> Report {
        let (mut methods, mut quiet) = (Vec::new(), Vec::new());
        let mut seen = HashSet::new();
        let entries = self
            .inventory
            .calls
            .iter()
            .filter(|c| c.form == Form::Entry);
        // Callers before what they call, in the order of the code.
        let mut next: Vec<&str> = entries
            .filter_map(|c| self.entry(&c.place))
            .map(|b| b.flow.of.as_str())
            .collect();
        let mut entries: Vec<&str> = Vec::new();
        for of in &next {
            if !entries.contains(of) {
                entries.push(of);
            }
        }
        // Where the writes of the quiet methods lead.
        let mut passes: HashMap<&str, Vec<&str>> = HashMap::new();
        next.reverse();
        while let Some(of) = next.pop() {
            if !seen.insert(of) {
                continue;
            }
            let Some(m) = self.method(of).filter(|m| !m.writes.is_empty()) else {
                continue;
            };
            let leads = &self.bodies[of].flow.leads;
            next.extend(
                m.writes
                    .iter()
                    .rev()
                    .filter_map(|w| leads.get(&format!(" > {}", w.call)))
                    .map(String::as_str),
            );
            // One write whose order is not known may be run twice.
            if m.unknown.is_some() || !m.windows.is_empty() || !m.overlaps.is_empty() {
                methods.push(m);
            } else {
                let to = m.writes.iter();
                let to = to.filter_map(|w| leads.get(&format!(" > {}", w.call)));
                passes.insert(of, to.map(String::as_str).collect());
                quiet.push(m.method);
            }
        }
        let starts = entries
            .into_iter()
            .map(|entry| {
                let (mut next, mut seen) = (vec![entry], HashSet::new());
                let mut first = Vec::new();
                while let Some(at) = next.pop() {
                    if !seen.insert(at) {
                        continue;
                    }
                    match passes.get(at) {
                        Some(to) => next.extend(to.iter().rev()),
                        None if methods.iter().any(|m: &Method| m.method == at) => {
                            first.push(at.to_string());
                        }
                        None => {}
                    }
                }
                let below = self.below(entry);
                Start {
                    entry: entry.into(),
                    methods: first,
                    unknown: below.iter().map(|c| &c.place).collect::<HashSet<_>>().len(),
                    may_write: ranked(below),
                }
            })
            .collect();
        let names = |is: &dyn Fn(&Call) -> bool| -> Vec<String> {
            let all = self.inventory.calls.iter().filter(|c| is(c));
            let names: BTreeSet<String> = all.map(|c| c.callee.clone()).collect();
            names.into_iter().collect()
        };
        Report {
            program: self.inventory.program.clone(),
            commit: self.inventory.commit.clone(),
            sha256: self.inventory.sha256.clone(),
            entries: self.inventory.entries.clone(),
            starts,
            methods,
            quiet,
            may_write: names(&may_write),
            only_say: names(&|c| kind_of(c) == "unknown" && only_says(c)),
            told_elsewhere: names(&|c| c.read_elsewhere),
            scope: SCOPE,
        }
    }
}

/// What some calls call, each once, what matters most first.
fn ranked<'a>(calls: impl IntoIterator<Item = &'a Call>) -> Vec<String> {
    let all: BTreeSet<(usize, &str)> = calls
        .into_iter()
        .map(|c| (weight(c), c.callee.as_str()))
        .collect();
    all.into_iter().map(|(_, callee)| callee.into()).collect()
}

impl Orders<'_> {
    /// The unknown calls on the paths of an entry.
    fn below(&self, entry: &str) -> Vec<&Call> {
        let calls = &self.inventory.calls;
        let place = self.bodies[entry].flow.place();
        let ids: Vec<String> = calls
            .iter()
            .filter(|c| c.form == Form::Entry && c.place == place)
            .map(|c| format!("{} > ", c.id))
            .collect();
        calls
            .iter()
            .filter(|c| may_write(c) && ids.iter().any(|id| c.id.starts_with(id)))
            .collect()
    }

    /// The methods of the report that have this name, whole or its last parts: one per class it
    /// runs for.
    pub fn named(&self, r: &Report, name: &str) -> Vec<Method> {
        let is = |method: &str| {
            let place = place(method);
            [place, without_parameters(place)]
                .iter()
                .any(|p| *p == name || p.ends_with(&format!(".{name}")))
                || method == name
        };
        let told = r.methods.iter().filter(|m| is(&m.method)).cloned();
        let quiet = r.quiet.iter().filter(|m| is(m));
        told.chain(quiet.filter_map(|m| self.method(m))).collect()
    }
}

/// The name of a method, without the class it runs for.
fn place(method: &str) -> &str {
    let end = [" as ", " given ", " after "]
        .iter()
        .filter_map(|w| method.find(w));
    &method[..end.min().unwrap_or(method.len())]
}

fn without_parameters(place: &str) -> &str {
    &place[..place.find(['(', '<']).unwrap_or(place.len())]
}

/// Its class and its own name.
fn class_and_name(method: &str) -> &str {
    let place = place(method);
    let dots = without_parameters(place)
        .rmatch_indices('.')
        .map(|(i, _)| i + 1);
    &place[dots.take(2).last().unwrap_or(0)..]
}

/// Where the ways go on once the call is over.
fn over_exits(body: &Body, hop: &str) -> Vec<usize> {
    let points = body.points().iter();
    let ends =
        points.filter(|p| has(&p.over, hop) || (p.later.is_none() && p.hops().any(|h| h == hop)));
    ends.flat_map(|p| p.next.iter().copied()).collect()
}

/// The letter of a write: A to Z, then A2, B2...
fn letter(i: usize) -> String {
    let c = char::from(b'A' + (i % 26) as u8);
    if i < 26 {
        c.to_string()
    } else {
        format!("{c}{}", i / 26 + 1)
    }
}

/// The two ends of a long test; `--json` has it whole.
fn short(test: &str) -> String {
    let all: Vec<char> = test.chars().collect();
    if all.len() <= 100 {
        return test.to_string();
    }
    let part = |c: &[char]| c.iter().collect::<String>();
    format!(
        "{} ... {}",
        part(&all[..60]).trim_end(),
        part(&all[all.len() - 35..]).trim_start()
    )
}

fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// The writes of a method by letter: one call each, whatever the number of classes that answer it.
fn by_letter(m: &Method) -> Vec<Vec<&Write>> {
    let mut all: Vec<Vec<&Write>> = Vec::new();
    for w in &m.writes {
        match all.iter_mut().find(|c| c[0].letter == w.letter) {
            Some(one) => one.push(w),
            None => all.push(vec![w]),
        }
    }
    all
}

/// What a call depends on. Among several classes that write, which one answers is said by their
/// names; the rest is the same for all of them.
fn conditions_of<'m>(classes: &[&'m Write]) -> Vec<&'m Condition> {
    let w = classes[0];
    let chosen = |c: &Condition| {
        let it = (c.test.as_str(), &c.is, c.line);
        classes.len() > 1
            && it
                == (
                    w.quote.as_deref().unwrap_or_default(),
                    &bare(&w.call),
                    w.line,
                )
    };
    w.conditions.iter().filter(|c| !chosen(c)).collect()
}

/// `1 to 3, 7`, from numbers in order.
fn ranges(numbers: &[usize]) -> String {
    let runs = numbers.chunk_by(|a, b| a + 1 == *b);
    let runs = runs.map(|run| match (run[0], run[run.len() - 1]) {
        (from, to) if from == to => from.to_string(),
        (from, to) => format!("{from} to {to}"),
    });
    runs.collect::<Vec<_>>().join(", ")
}

/// The lines of the writes of one call: one for each method called, or for each place with `all`.
/// A write that the call itself is has none, when its name is already told.
fn effects(out: &mut String, classes: &[&Write], named: bool, all: bool) {
    let mut seen: Vec<&Effect> = Vec::new();
    for w in classes {
        for e in &w.effects {
            let told = !named || e.kind == "cache" || !e.callee.ends_with(&bare(&w.call));
            if told && !seen.contains(&e) {
                seen.push(e);
            }
        }
    }
    while let Some(e) = seen.first().copied() {
        let same =
            |o: &&Effect| !all && (&o.callee, &o.kind, o.fill) == (&e.callee, &e.kind, e.fill);
        let places = seen.iter().filter(|o| same(o)).count().max(1);
        let first = if places > 1 {
            format!(" in {places} places, first")
        } else {
            String::new()
        };
        let _ = writeln!(
            out,
            "       writes  {} [{}]{first} {}:{}{}",
            e.callee,
            e.kind,
            e.source,
            e.line,
            if e.fill { ", after a miss" } else { "" }
        );
        let mut at = 0;
        seen.retain(|o| {
            at += 1;
            at > 1 && !same(o)
        });
    }
}

/// One method in full. Without `all`, the windows that only a retry of the transaction gives
/// are counted, not told, and what a call writes in several places is one line.
fn block(out: &mut String, m: &Method, all: bool) {
    let _ = writeln!(out, "\n{}  ({})", m.method, m.source);
    let calls = by_letter(m);
    let conditions: Vec<Vec<&Condition>> = calls.iter().map(|c| conditions_of(c)).collect();
    let shared = |c: &Condition| calls.len() > 1 && conditions.iter().all(|all| all.contains(&c));
    let text = |c: &Condition| format!("{}: {} (line {})", short(&c.test), c.is, c.line);
    for c in conditions.iter().take(1).flatten().filter(|c| shared(c)) {
        let _ = writeln!(out, "  if      {}", text(c));
    }
    // Those that an earlier write has are told by their number when there are several.
    let mut told: Vec<&Condition> = Vec::new();
    let mut known: Vec<Vec<usize>> = Vec::new();
    for own in &conditions {
        let own = own.iter().filter(|c| !shared(c));
        let (old, new): (Vec<_>, Vec<_>) = own.partition(|c| told.contains(*c));
        let mut old: Vec<usize> = (0..told.len())
            .filter(|i| old.contains(&&told[*i]))
            .collect();
        if old.len() < 2 {
            old.clear();
        }
        known.push(old);
        told.extend(new);
    }
    let used: BTreeSet<usize> = known.iter().flatten().copied().collect();
    let mut numbered: HashSet<usize> = HashSet::new();
    let number = |i: &usize| used.range(..=i).count();
    for ((classes, own), known) in calls.iter().zip(&conditions).zip(&known) {
        let w = classes[0];
        let one = classes.len() > 1;
        let call = w.quote.as_deref().filter(|_| one);
        let call = call.map_or_else(|| w.call.clone(), short);
        let _ = writeln!(out, "  {}  line {:<4} {call}", w.letter, w.line);
        let left = w.one_of.map_or(0, |n| n - classes.len());
        let verb = if left == 1 { "has" } else { "have" };
        let silent = format!("{left} more {verb} no known write");
        if one && all {
            for class in classes {
                let _ = writeln!(out, "       one of  {}", class.call);
                effects(out, &[class], false, true);
            }
            if left > 0 {
                let _ = writeln!(out, "       {silent}");
            }
        } else {
            if one {
                let names: Vec<String> = classes.iter().map(|c| c.call.clone()).collect();
                let _ = write!(out, "       one of  {}", first_of(&names));
                if left > 0 {
                    let _ = write!(out, " ({silent})");
                }
                out.push('\n');
            }
            effects(out, classes, !one, all);
        }
        if !known.is_empty() {
            let numbers: Vec<usize> = known.iter().map(number).collect();
            let _ = writeln!(out, "       if      {} above", ranges(&numbers));
        }
        for c in own.iter().filter(|c| !shared(c)) {
            let place = told.iter().position(|o| o == c).expect("told");
            if known.contains(&place) {
                continue;
            }
            // The first time it is told, with the number that the next ones give.
            let first = used.contains(&place) && !numbered.contains(&place);
            let n = if first {
                number(&place).to_string()
            } else {
                String::new()
            };
            if first {
                numbered.insert(place);
            }
            let _ = writeln!(out, "       if {n:<5}{}", text(c));
        }
    }
    if let Some(why) = &m.unknown {
        let _ = writeln!(out, "  The order is not known here: {why}");
    }
    for w in m.told.windows.iter().filter(|w| all || w.apart().is_none()) {
        let mut marks = Vec::new();
        if w.after_exception {
            marks.push("after an exception");
        }
        if w.next_turn {
            marks.push("from one turn to the next");
        }
        let mut marks: String = marks.iter().map(|m| format!(", {m}")).collect();
        // The reserve comes first: nothing checks that they do.
        if let Some(line) = w.transaction {
            marks += &format!("; if both writes use it, in the transaction opened line {line}");
        }
        let when = if w.always { "always" } else { "maybe" };
        let _ = writeln!(out, "  {} then {}, {when}{marks}", w.first, w.then);
        let texts = |kind: StopKind| -> Vec<String> {
            let of_kind = w.stops.iter().filter(move |s| s.kind == kind);
            of_kind
                .map(|s| {
                    format!(
                        "{}{}",
                        s.what,
                        if s.cancel { " (or is cancelled)" } else { "" }
                    )
                })
                .collect()
        };
        for s in texts(StopKind::AfterWrite) {
            let _ = writeln!(out, "       stops if {s} fails after it has written");
        }
        for s in texts(StopKind::Leaves) {
            let (test, side) = s.rsplit_once(" | ").unwrap_or((&s, ""));
            let _ = writeln!(out, "       stops if {}: {side}", short(test));
        }
        for s in texts(StopKind::Yields) {
            let _ = writeln!(out, "       stops if no more is asked after {s}");
        }
        let throws = texts(StopKind::Throws);
        if !throws.is_empty() {
            let _ = writeln!(out, "       stops if one throws: {}", throws.join(", "));
        }
    }
    let mut retries: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    for w in m.told.windows.iter().filter(|_| !all) {
        if let Some(line) = w.retry {
            let both = format!("{} then {}", w.first, w.then);
            retries.entry(line).or_default().push(both);
        }
    }
    for (line, pairs) in &retries {
        let _ = writeln!(
            out,
            "  {} only when the transaction opened line {line} is run again: {}. What the first run committed is kept, and a write may commit on its own. --all tells them",
            count(pairs.len(), "more window"),
            pairs.join(", ")
        );
    }
    let fills: Vec<String> = m
        .told
        .windows
        .iter()
        .filter(|w| !all && w.apart() == Some(Apart::Fill))
        .map(|w| format!("{} then {}", w.first, w.then))
        .collect();
    if !fills.is_empty() {
        let _ = writeln!(
            out,
            "  {} with a cache filled after a miss: {}. It keeps what a query read, which may be out of date later. --all tells them",
            count(fills.len(), "more window"),
            fills.join(", ")
        );
    }
    if m.windows.is_empty() && m.overlaps.is_empty() && m.unknown.is_none() {
        let said = if m.may_write.is_empty() {
            "No write follows another here".into()
        } else {
            format!(
                "Cannot conclude here: no write is known to follow another, but these calls are unknown and may write: {}",
                first_of(&m.may_write)
            )
        };
        let _ = writeln!(out, "  {said}");
    }
    for o in &m.told.overlaps {
        let _ = writeln!(
            out,
            "  {} and {}, order unknown: {}",
            o.first, o.then, o.why
        );
    }
}

/// The first names of a list, and how many are left.
fn first_of(names: &[String]) -> String {
    let told = names[..names.len().min(5)].join(", ");
    match names.len() - names.len().min(5) {
        0 => told,
        left => format!("{told} and {left} more"),
    }
}

/// What can be said of an entry before any method is told. `short`: where its windows are, too.
fn opening(s: &Start, short: bool) -> Option<String> {
    let itself = matches!(&s.methods[..], [only] if *only == s.entry);
    let below = s.methods.join(", ");
    if s.unknown == 0 {
        return match &s.methods[..] {
            _ if itself || !short => None,
            [] => Some(format!(
                "No write follows another in {}, nor in what it calls.",
                s.entry
            )),
            _ => Some(format!(
                "No write follows another in {} itself. It leads to {below}.",
                s.entry
            )),
        };
    }
    let known = match &s.methods[..] {
        _ if itself => "windows may be missing, since",
        [] => "no write is known to follow another, but",
        _ => "no write is known to follow another in it, but",
    };
    let calls = if s.unknown == 1 {
        "1 call on its paths is".into()
    } else {
        format!("{} calls on its paths are", s.unknown)
    };
    let mut said = format!(
        "Cannot conclude for {}: {known} {calls} unknown and may write: {}.",
        s.entry,
        first_of(&s.may_write)
    );
    if short && !itself && !s.methods.is_empty() {
        let _ = write!(said, " It leads to {below}.");
    }
    Some(said)
}

/// What the text tells: the methods where the entries start in full and a line for each other
/// one, or the methods asked for. `all`: every method, and every window.
pub fn render(r: &Report, asked: Option<&[Method]>, all: bool) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Order of the lasting writes of {} at {}, from {}",
        r.program,
        r.commit,
        r.entries.join(", ")
    );
    let total: usize = r.methods.iter().map(|m| m.told.windows.len()).sum();
    let overlaps: usize = r.methods.iter().map(|m| m.told.overlaps.len()).sum();
    let _ = writeln!(
        out,
        "{} methods with several writes, {total} windows between two of them, {overlaps} orders unknown. {} other methods write, with no known write after another.",
        r.methods.len(),
        r.quiet.len()
    );
    let first = |m: &Method| r.starts.iter().any(|s| s.methods.contains(&m.method));
    let (full, counted): (Vec<&Method>, Vec<&Method>) = match asked {
        Some(asked) => (asked.iter().collect(), Vec::new()),
        None => r.methods.iter().partition(|m| all || first(m)),
    };
    if asked.is_none() && !all {
        let of_full = full.iter().flat_map(|m| &m.told.windows);
        let told = of_full.filter(|w| w.apart().is_none()).count();
        if told < total {
            let _ = writeln!(
                out,
                "Told here: {}. Only counted: {}. --all tells everything.",
                count(told, "window"),
                total - told
            );
        }
    }
    if asked.is_none() {
        for said in r.starts.iter().filter_map(|s| opening(s, !all)) {
            let _ = writeln!(out, "{said}");
        }
    }
    for m in full {
        block(&mut out, m, all);
    }
    if !counted.is_empty() {
        let _ = writeln!(
            out,
            "\nBelow them, at the line of the first write (--method <name> tells one):"
        );
    }
    for m in &counted {
        let short = class_and_name(&m.method);
        let alone = r
            .methods
            .iter()
            .filter(|o| class_and_name(&o.method) == short);
        let name = if alone.count() == 1 { short } else { &m.method };
        let _ = write!(out, "  {name}  {}", m.source);
        if let Some(line) = m.writes.first().map(|w| w.line).filter(|l| *l > 0) {
            let _ = write!(out, ":{line}");
        }
        let _ = write!(
            out,
            "  {}, {}",
            count(by_letter(m).len(), "write"),
            count(m.told.windows.len(), "window")
        );
        let apart = |why: Apart| {
            let all = m.told.windows.iter();
            all.filter(|w| w.apart() == Some(why)).count()
        };
        let why = [
            (Apart::Retry, "when a transaction is run again"),
            (Apart::Fill, "with a cache filled after a miss"),
        ];
        let why: Vec<String> = why
            .into_iter()
            .filter(|(k, _)| apart(*k) > 0)
            .map(|(k, said)| format!("{} only {said}", apart(k)))
            .collect();
        if !why.is_empty() {
            let _ = write!(out, " ({})", why.join(", "));
        }
        if !m.told.overlaps.is_empty() {
            let _ = write!(out, ", {} unknown", count(m.told.overlaps.len(), "order"));
        }
        if let Some(why) = &m.unknown {
            let _ = write!(out, ", order not known: {why}");
        }
        out.push('\n');
    }
    if !r.may_write.is_empty() {
        let _ = writeln!(
            out,
            "\n{} methods called are not in the catalogue, and may write too: {}",
            r.may_write.len(),
            r.may_write.join(", ")
        );
    }
    for (names, one, several, said) in [
        (
            &r.only_say,
            "only logs or prints, and is",
            "only log or print, and are",
            "not counted as unknown",
        ),
        (
            &r.told_elsewhere,
            "runs a function that is",
            "run a function that is",
            "told where it is written, on some paths",
        ),
    ] {
        if !names.is_empty() {
            let _ = writeln!(
                out,
                "{} called {} {said}: {}",
                count(names.len(), "method"),
                if names.len() == 1 { one } else { several },
                names.join(", ")
            );
        }
    }
    let _ = writeln!(out, "\n{}", r.scope);
    out
}
