//! The primitives of `library/keel.json` against `src/model.rs`: the same steps out of
//! every state, in the same order, with the same texts, the same fairness and the same next
//! states (slice 1 of docs/superpowers/specs/2026-12-23-declarative-primitives-design.md).

use keel::catalog;
use keel::explore::System;
use keel::hypotheses::Hypothesis;
use keel::library::{self, Design, Element, Library, Linked, Setup};
use keel::model::{self, HandlerStatus, Row, State, Transition};
use keel::protocol::{Dedup, Protocol, Step};
use keel::spec::{Authority, Problem};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::OnceLock;

fn text() -> &'static str {
    include_str!("../library/keel.json")
}

fn keel() -> &'static Library {
    static LIB: OnceLock<Library> = OnceLock::new();
    LIB.get_or_init(|| library::read(text()).unwrap_or_else(|e| panic!("{e:#?}")))
}

// ---------------------------------------------------------------- the translation

/// A step or a worker as the library names it: the name of its JSON, and its fields.
fn element(v: Value, tag: &str) -> Element {
    let o = v.as_object().unwrap();
    Element {
        name: o[tag].as_str().unwrap().to_string(),
        params: o
            .iter()
            .filter(|(k, _)| *k != tag)
            .map(|(k, v)| (k.clone(), v.as_bool().unwrap()))
            .collect(),
    }
}

fn design(d: &Protocol) -> Design {
    let json = |x: serde_json::Result<Value>| x.unwrap();
    Design {
        steps: d
            .steps
            .iter()
            .map(|s| element(json(serde_json::to_value(s)), "primitive"))
            .collect(),
        workers: d
            .workers
            .iter()
            .map(|w| element(json(serde_json::to_value(w)), "worker"))
            .collect(),
        consumer: Element {
            name: "consumer".into(),
            params: BTreeMap::new(),
        },
    }
}

fn setup(p: &Problem, d: &Protocol) -> Setup {
    let q = &p.domain.quantities;
    let f = &p.failures;
    let r = &p.requirements;
    let settings = [
        ("decides_in_database", d.authority == Authority::Database),
        ("dedup", d.dedup == Dedup::Atomic),
        ("tracks_order", r.tracks_order()),
        ("per_key_order", r.per_key_order),
        ("per_key_convergence", r.per_key_convergence),
        ("client_retries", f.client_retries),
        ("db_rollback", f.db_rollback),
        ("broker_unavailable", f.broker_unavailable),
        ("dedup_expiry", f.dedup_expiry),
    ];
    let lib: Value = serde_json::from_str(text()).unwrap();
    let hypotheses = lib["hypotheses"].as_array().unwrap().iter().map(|h| {
        let h = h.as_str().unwrap();
        let known = Hypothesis::parse(h).unwrap_or_else(|| panic!("no hypothesis '{h}'"));
        (h.to_string(), p.assumes(known))
    });
    Setup {
        ops: q.len(),
        constants: BTreeMap::from([
            ("stock".into(), vec![i32::from(p.domain.stock)]),
            ("quantity".into(), q.iter().map(|&x| i32::from(x)).collect()),
            (
                "key".into(),
                (0..q.len()).map(|e| i32::from(p.domain.key(e))).collect(),
            ),
        ]),
        settings: settings.map(|(k, v)| (k.to_string(), v)).into(),
        hypotheses: hypotheses.collect(),
        left_out: p.excepted.iter().map(|b| b.key().to_string()).collect(),
        lost_acks: f.lost_acks,
        max_crashes: f.max_crashes,
        active: None,
    }
}

fn state(p: &Problem, l: &Linked, s: &[u8]) -> State {
    let mut out = State::initial(p);
    out.crashes = s[s.len() - 1];
    for e in 0..out.durable.len() {
        let get = |name: &str| l.value(s, name, e);
        let is = |name: &str| get(name) != 0;
        let d = &mut out.durable[e];
        d.authorized = is("authorized");
        d.seq = get("rank");
        d.db_txn = is("id_done");
        d.db_effect = is("effect_in_db");
        d.outbox = [Row::Absent, Row::Pending, Row::Sent, Row::Failed][usize::from(get("row"))];
        d.history = is("change");
        d.published = get("published");
        d.consumed = get("consumed");
        d.effects = get("effects");
        d.dedup = is("seen");
        d.db_applied = get("applied");
        d.stale_delivery = is("stale_delivery");
        d.last_applied = is("last_applied");
        let v = &mut out.volatile[e];
        v.pc = get("(position)");
        v.status = [
            HandlerStatus::Running,
            HandlerStatus::Completed,
            HandlerStatus::Rejected,
            HandlerStatus::Failed,
            HandlerStatus::Crashed,
        ][usize::from(get("request"))];
    }
    out
}

// ---------------------------------------------------------------- the comparison

/// Which steps are compared, and followed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    /// Those of the request: its program, its client, and the crash.
    Request,
}

impl Part {
    fn has(self, label: &str) -> bool {
        let text = label.split_once(": ").map_or(label, |(_, t)| t);
        let others = ["RELAY", "EXPIRE", "CONSUME", "consumer dedup"];
        match self {
            Part::Request => !others.iter().any(|o| text.starts_with(o)),
        }
    }
}

/// Walks both graphs together, at most `limit` states, and says where they differ first.
/// Two states of the library must not be one state of the model.
fn same_graph(p: &Problem, d: &Protocol, part: Part, limit: usize) -> Result<usize, String> {
    let l = keel()
        .link(&design(d), &setup(p, d))
        .map_err(|e| format!("{}: {e}", d.id))?;
    let init = l.initial();
    if state(p, &l, &init) != State::initial(p) {
        return Err(format!("{}: another initial state", d.id));
    }
    let mut of: HashMap<State, Box<[u8]>> = HashMap::from([(State::initial(p), init.clone())]);
    let mut queue = VecDeque::from([init]);
    let mut read = 0;
    while let Some(s) = queue.pop_front() {
        if read == limit {
            break;
        }
        read += 1;
        let from = state(p, &l, &s);
        let mut mine = Vec::new();
        l.successors(&s, &mut mine);
        if let Some(e) = l.error() {
            return Err(format!("{}: {e}", d.id));
        }
        mine.retain(|x| part.has(&x.label));
        let mut theirs = model::successors(p, d, &from);
        theirs.retain(|x| part.has(&x.label));
        let show = |fair: bool, label: &str| format!("{}{label}", if fair { "  " } else { "~ " });
        for k in 0..mine.len().max(theirs.len()) {
            let (a, b) = (mine.get(k), theirs.get(k));
            let same = match (a, b) {
                (Some(a), Some(b)) => {
                    a.label == b.label && a.fair == b.fair && state(p, &l, &a.next) == b.next
                }
                _ => false,
            };
            if !same {
                return Err(format!(
                    "{}: step {k} out of {from:?}\n library: {}\n model:   {}\n all library: {:#?}\n all model: {:#?}\n next library: {:?}\n next model: {:?}",
                    d.id,
                    a.map_or("nothing".into(), |a| show(a.fair, &a.label)),
                    b.map_or("nothing".into(), |b| show(b.fair, &b.label)),
                    mine.iter()
                        .map(|x| show(x.fair, &x.label))
                        .collect::<Vec<_>>(),
                    theirs
                        .iter()
                        .map(|x: &Transition| show(x.fair, &x.label))
                        .collect::<Vec<_>>(),
                    a.map(|a| state(p, &l, &a.next)),
                    b.map(|b| &b.next),
                ));
            }
        }
        for (a, b) in mine.into_iter().zip(theirs) {
            match of.get(&b.next) {
                Some(x) if *x == a.next => {}
                Some(x) => {
                    return Err(format!(
                        "{}: two states of the library are {:?}\n {x:?}\n {:?}",
                        d.id, b.next, a.next
                    ));
                }
                None => {
                    of.insert(b.next, a.next.clone());
                    queue.push_back(a.next);
                }
            }
        }
    }
    Ok(read)
}

// ---------------------------------------------------------------- the problems

/// Every failure on. Without the hypotheses, but `message_ids_unique` (slice 4).
fn worst(scenario: &str, assumed: bool) -> Problem {
    let mut p = catalog::scenario(scenario).unwrap();
    p.failures.max_crashes = 1;
    p.failures.client_retries = true;
    p.failures.lost_acks = true;
    p.failures.db_rollback = true;
    p.failures.broker_unavailable = true;
    if !assumed {
        p.assumes.retain(|h| *h == Hypothesis::MessageIdsUnique);
    }
    p.assumes.insert(Hypothesis::MessageIdsUnique);
    p
}

/// `publish`, and the 32 commits.
fn request_steps() -> Vec<Step> {
    let bit = |k: u32, b: u32| k >> b & 1 == 1;
    let commits = (0..32).map(|k| Step::DbCommit {
        check: bit(k, 0),
        effect: bit(k, 1),
        outbox: bit(k, 2),
        history: bit(k, 3),
        swallows_errors: bit(k, 4),
    });
    std::iter::once(Step::Publish).chain(commits).collect()
}

/// A design of these steps, and nothing else.
fn of_steps(steps: Vec<Step>) -> Protocol {
    let mut d = catalog::get("dual-write-db-first").unwrap();
    d.id = format!("{steps:?}");
    d.steps = steps;
    d
}

/// Every list of one or two steps among `steps`.
fn lists(steps: &[Step]) -> Vec<Protocol> {
    let one = steps.iter().map(|&a| vec![a]);
    let two = steps
        .iter()
        .flat_map(|&a| steps.iter().map(move |&b| vec![a, b]));
    one.chain(two).map(of_steps).collect()
}

fn compared(p: &Problem, designs: &[Protocol], part: Part, limit: usize) -> usize {
    let one = |d| same_graph(p, d, part, limit).unwrap_or_else(|e| panic!("{e}"));
    designs.iter().map(one).sum()
}

/// The time to explore each design once, with the Rust model and with the library, by
/// turns. Prints the best of `rounds` and their ratio.
fn measure(what: &str, runs: &[(Problem, Protocol)], rounds: usize) -> f64 {
    let limit = 1_200_000;
    let mut best = [f64::MAX; 2];
    let mut sizes = [(0, 0); 2];
    for _ in 0..rounds {
        for (k, total) in best.iter_mut().enumerate() {
            let start = std::time::Instant::now();
            let mut size = (0, 0);
            for (p, d) in runs {
                let (states, steps) = if k == 0 {
                    let g = keel::explore::explore(p, d, limit);
                    (g.states.len(), g.transitions)
                } else {
                    let l = keel().link(&design(d), &setup(p, d)).unwrap();
                    let g = keel::explore::explore_system(&l, limit, &|_| false);
                    assert_eq!(l.error(), None);
                    (g.states.len(), g.transitions)
                };
                size = (size.0 + states, size.1 + steps);
            }
            sizes[k] = size;
            *total = total.min(start.elapsed().as_secs_f64());
        }
    }
    assert_eq!(sizes[0], sizes[1], "{what}: not the same graphs");
    let ratio = best[1] / best[0];
    println!(
        "{what}: {} designs, {} states, {} steps: Rust {:.3} s, library {:.3} s, ratio {ratio:.2}",
        runs.len(),
        sizes[0].0,
        sizes[0].1,
        best[0],
        best[1]
    );
    ratio
}

// ---------------------------------------------------------------- the tests

/// The two dual writes, and every list of one or two steps among a send and the 32 commits.
#[test]
fn commits_and_sends_give_the_same_steps() {
    let steps = request_steps();
    let mut all: Vec<Protocol> = ["dual-write-db-first", "dual-write-publish-first"]
        .map(|id| catalog::get(id).unwrap())
        .into();
    all.extend(lists(&steps));
    assert_eq!(all.len(), 2 + 33 + 33 * 33);
    let states = compared(&worst("ordered-db-first", false), &all, Part::Request, 400);
    assert!(states > 100_000, "{states} states only");
}

/// The same steps with the hypotheses, and on another problem.
#[test]
fn one_commit_or_send_on_other_problems() {
    let mut one: Vec<Protocol> = request_steps().iter().map(|&s| of_steps(vec![s])).collect();
    one.extend(
        ["dual-write-db-first", "dual-write-publish-first"].map(|id| catalog::get(id).unwrap()),
    );
    for (scenario, assumed) in [
        ("ordered-db-first", true),
        ("db-first", false),
        ("db-first", true),
    ] {
        let p = worst(scenario, assumed);
        let states = compared(&p, &one, Part::Request, 400);
        assert!(
            states > 1_000,
            "{scenario}, {assumed}: {states} states only"
        );
    }
}

/// The commits alone: no send, so no consumer step in either graph.
#[test]
#[ignore = "a measure: cargo test --release --test primitives measure_commits -- --ignored --nocapture"]
fn measure_commits() {
    let p = worst("ordered-db-first", false);
    let runs: Vec<_> = lists(&request_steps()[1..])
        .into_iter()
        .map(|d| (p.clone(), d))
        .collect();
    measure("commits", &runs, 3);
}
