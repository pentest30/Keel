//! The primitives of `library/keel.json` against `src/model.rs`: the same steps out of
//! every state, in the same order, with the same texts, the same fairness and the same next
//! states (slice 1 of docs/superpowers/specs/2026-12-23-declarative-primitives-design.md).

use keel::catalog;
use keel::exceptions::Behavior;
use keel::explore::System;
use keel::hypotheses::Hypothesis;
use keel::library::{self, Design, Element, Library, Linked, Setup};
use keel::model::{self, HandlerStatus, Row, State, Transition};
use keel::protocol::{Dedup, Protocol, Step, Worker};
use keel::spec::{Authority, Problem};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::OnceLock;

fn text() -> &'static str {
    include_str!("../library/keel.json")
}

fn keel() -> &'static Library {
    static LIB: OnceLock<Library> = OnceLock::new();
    LIB.get_or_init(|| library::read(text()).unwrap_or_else(|e| panic!("{e:#?}")))
}

// ---------------------------------------------------------------- the translation

/// A step or a worker as the library names it: the name of its JSON, and its fields. `guard`,
/// a word of the format, is `expected_version` in the library.
fn element(v: Value, tag: &str) -> Element {
    let o = v.as_object().unwrap();
    let name = |k: &str| if k == "guard" { "expected_version" } else { k }.to_string();
    Element {
        name: o[tag].as_str().unwrap().to_string(),
        params: o
            .iter()
            .filter(|(k, _)| *k != tag)
            .map(|(k, v)| (name(k), v.as_bool().unwrap()))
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
            params: BTreeMap::from([("acks_failures".into(), d.acks_failures)]),
        },
    }
}

fn setup(p: &Problem, d: &Protocol) -> Setup {
    let q = &p.domain.quantities;
    let f = &p.failures;
    let r = &p.requirements;
    let settings = [
        ("decides_in_database", d.authority == Authority::Database),
        ("decides_in_broker", d.authority == Authority::Broker),
        ("decides_in_journal", d.authority == Authority::Journal),
        ("dedup", d.dedup == Dedup::Atomic),
        ("tracks_order", r.tracks_order()),
        ("per_key_order", r.per_key_order),
        ("per_key_convergence", r.per_key_convergence),
        ("client_retries", f.client_retries),
        ("db_rollback", f.db_rollback),
        ("broker_unavailable", f.broker_unavailable),
        ("dedup_expiry", f.dedup_expiry),
        ("journal_unavailable", f.journal_unavailable),
        ("append_dedup_window", f.append_dedup_window),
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
        authority: Some(
            match d.authority {
                Authority::Database => "database",
                Authority::Broker => "broker",
                Authority::Journal => "journal",
            }
            .into(),
        ),
    }
}

fn state(p: &Problem, d: &Protocol, l: &Linked, s: &[u8]) -> State {
    let mut out = State::initial(p);
    out.crashes = s[s.len() - 1];
    for e in 0..out.durable.len() {
        let get = |name: &str| l.value(s, name, e);
        let is = |name: &str| get(name) != 0;
        let steps = &d.steps;
        let d = &mut out.durable[e];
        d.authorized = is("authorized");
        d.seq = get("rank");
        d.db_txn = is("id_done");
        d.db_effect = is("effect_in_db");
        d.outbox = [Row::Absent, Row::Pending, Row::Sent, Row::Failed][usize::from(get("row"))];
        d.history = is("change");
        d.history_ckpt = is("history_ckpt");
        d.log = is("log");
        d.journal = is("journal_entry");
        d.journal_ckpt = is("journal_ckpt");
        d.window_lapsed = is("window_lapsed");
        d.dup_entry = is("duplicate_record");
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
        // Written by AUTHORIZE and read nowhere: it holds while the request runs past it.
        v.read_ok = v.status == HandlerStatus::Running
            && steps[..usize::from(v.pc)].contains(&Step::ReadCheck);
    }
    out
}

// ---------------------------------------------------------------- the comparison

/// Which steps are compared, and followed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    /// Those of the request: its program, its client, and the crash.
    Request,
    /// All of them.
    Whole,
}

impl Part {
    fn has(self, label: &str) -> bool {
        let text = label.split_once(": ").map_or(label, |(_, t)| t);
        let others = [
            "RELAY",
            "EXPIRE",
            "CONSUME",
            "consumer dedup",
            "PROJECT",
            "RECONSTRUCT",
            "append dedup window",
        ];
        match self {
            Part::Request => !others.iter().any(|o| text.starts_with(o)),
            Part::Whole => true,
        }
    }
}

fn same_graph(p: &Problem, d: &Protocol, part: Part, limit: usize) -> Result<usize, String> {
    same_graph_of(keel(), p, d, part, None, limit)
}

fn same_graph_of(
    lib: &Library,
    p: &Problem,
    d: &Protocol,
    part: Part,
    active: Option<&[bool]>,
    limit: usize,
) -> Result<usize, String> {
    same_graph_towards(lib, p, d, part, active, limit, &|_| 0).map(|w| w.read[0])
}

/// What a walk read: the states per score, and the labels it compared, without the name of
/// their operation.
struct Walk {
    read: Vec<usize>,
    labels: BTreeSet<String>,
}

/// A label without the name of its operation (`op1: `).
fn bare(label: &str) -> String {
    match label.split_once(": ") {
        Some((op, rest)) if op.starts_with("op") && op[2..].chars().all(|c| c.is_ascii_digit()) => {
            rest.to_string()
        }
        _ => label.to_string(),
    }
}

/// Fails, naming them, when the walk compared none of these labels.
fn saw(w: &Walk, what: &str, labels: &[&str]) {
    let missing: Vec<&&str> = labels.iter().filter(|l| !w.labels.contains(**l)).collect();
    assert!(missing.is_empty(), "{what}: never compared {missing:?}");
}

/// Walks both graphs together, at most `limit` states, and says where they differ first.
/// Two states of the library must not be one state of the model. Only the operations in
/// `active` act (all when `None`). The states of the highest `score` are read first; returns
/// how many were read, per score.
fn same_graph_towards(
    lib: &Library,
    p: &Problem,
    d: &Protocol,
    part: Part,
    active: Option<&[bool]>,
    limit: usize,
    score: &dyn Fn(&State) -> usize,
) -> Result<Walk, String> {
    let mut setup = setup(p, d);
    setup.active = active.map(<[bool]>::to_vec);
    let l = lib
        .link(&design(d), &setup)
        .map_err(|e| format!("{}: {e}", d.id))?;
    let init = l.initial();
    if state(p, d, &l, &init) != State::initial(p) {
        return Err(format!("{}: another initial state", d.id));
    }
    let mut of: HashMap<State, Box<[u8]>> = HashMap::from([(State::initial(p), init.clone())]);
    // Per score, in the order found.
    let mut queue = vec![VecDeque::from([init])];
    let mut read = vec![0];
    let mut labels = BTreeSet::new();
    while let Some(s) = queue.iter_mut().rev().find_map(VecDeque::pop_front) {
        if read.iter().sum::<usize>() == limit {
            break;
        }
        let from = state(p, d, &l, &s);
        let k = score(&from);
        if read.len() <= k {
            read.resize(k + 1, 0);
        }
        read[k] += 1;
        let mut mine = Vec::new();
        l.successors(&s, &mut mine);
        if let Some(e) = l.error() {
            return Err(format!("{}: {e}", d.id));
        }
        mine.retain(|x| part.has(&x.label));
        let mut theirs = model::successors_of(p, d, &from, active);
        theirs.retain(|x| part.has(&x.label));
        let show = |fair: bool, label: &str| format!("{}{label}", if fair { "  " } else { "~ " });
        for k in 0..mine.len().max(theirs.len()) {
            let (a, b) = (mine.get(k), theirs.get(k));
            let same = match (a, b) {
                (Some(a), Some(b)) => {
                    a.label == b.label && a.fair == b.fair && state(p, d, &l, &a.next) == b.next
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
                    a.map(|a| state(p, d, &l, &a.next)),
                    b.map(|b| &b.next),
                ));
            }
        }
        labels.extend(theirs.iter().map(|x| bare(&x.label)));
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
                    let k = score(&b.next);
                    if queue.len() <= k {
                        queue.resize_with(k + 1, VecDeque::new);
                    }
                    of.insert(b.next, a.next.clone());
                    queue[k].push_back(a.next);
                }
            }
        }
    }
    Ok(Walk { read, labels })
}

// ---------------------------------------------------------------- the problems

/// The reference designs of the outbox and of the dual writes, then the same with every
/// weaker form: an error swallowed, a send not confirmed, a relay that gives up, a consumer
/// that acknowledges its failures.
fn designs() -> Vec<Protocol> {
    let mut base = bases(&[
        "dual-write-db-first",
        "dual-write-publish-first",
        "outbox",
        "outbox-no-dedup",
        "outbox-unsafe-cleanup",
        "outbox-ordered",
        "outbox-ordered-no-dedup",
        "outbox-positional-no-dedup",
        // Slice 2.
        "outbox-unchecked",
        "listen-to-yourself",
        "listen-to-yourself-unchecked",
        "cdc-reconstruction",
        "cdc-unsafe-retention",
        "cdc-ordered",
        "event-sourcing-journal",
        "event-sourcing-journal-db-first",
        "event-sourcing-journal-unguarded",
        "journal-unsafe-retention",
    ]);
    base.push(positional_history());
    base.push(ordered_journal());
    base.push(unsafe_log_expiry());
    weaker(base)
}

/// A log that expires entries not yet projected: no reference design has one.
fn unsafe_log_expiry() -> Protocol {
    let mut d = catalog::get("listen-to-yourself").unwrap();
    d.id = "listen-to-yourself-unsafe-retention".into();
    d.workers[1] = Worker::LogExpiry {
        require_projected: false,
    };
    d
}

/// A journal relay that sends one aggregate's entries in order: no reference design has one.
fn ordered_journal() -> Protocol {
    let mut d = catalog::get("event-sourcing-journal").unwrap();
    d.id = "event-sourcing-journal-ordered".into();
    d.workers[1] = Worker::JournalRelay {
        ordered: true,
        after_projection: false,
    };
    d
}

/// A history relay that keeps one position per aggregate: no reference design has one.
fn positional_history() -> Protocol {
    let mut d = catalog::get("cdc-ordered").unwrap();
    d.id = "cdc-positional".into();
    d.workers[0] = Worker::HistoryRelay {
        ordered: true,
        positional: true,
    };
    d
}

fn bases(ids: &[&str]) -> Vec<Protocol> {
    ids.iter().map(|id| catalog::get(id).unwrap()).collect()
}

/// These reference designs, then the same with every weaker form.
fn designs_of(ids: &[&str]) -> Vec<Protocol> {
    weaker(bases(ids))
}

/// The designs, then the same with every weaker form.
fn weaker(mut out: Vec<Protocol>) -> Vec<Protocol> {
    for mut d in out.clone() {
        d.id += " (weaker)";
        d.acks_failures = true;
        for s in &mut d.steps {
            if let Step::DbCommit {
                swallows_errors, ..
            } = s
            {
                *swallows_errors = true;
            }
        }
        for w in &mut d.workers {
            if let Worker::OutboxRelay {
                unconfirmed,
                gives_up,
                ..
            } = w
            {
                *unconfirmed = true;
                *gives_up = true;
            }
        }
        out.push(d);
    }
    out
}

const SCENARIOS: [&str; 9] = [
    "db-first",
    "event-first",
    "broker-only-db-first",
    "ordered-db-first",
    "journal",
    "journal-db-first",
    "two-aggregates",
    "ordered-idempotent",
    "converging-idempotent",
];

/// The hypotheses the library declares.
fn declared() -> Vec<Hypothesis> {
    let lib: Value = serde_json::from_str(text()).unwrap();
    let names = lib["hypotheses"].as_array().unwrap().iter();
    names
        .map(|h| Hypothesis::parse(h.as_str().unwrap()).unwrap())
        .collect()
}

/// Every hypothesis assumed.
fn assumed(p: &mut Problem) {
    p.assumes = Hypothesis::ALL.into();
}

/// Whether a design is made of the primitives of slice 1 only.
fn of_slice_one(d: &Protocol) -> bool {
    d.steps
        .iter()
        .all(|s| matches!(s, Step::DbCommit { .. } | Step::Publish))
        && d.workers.iter().all(|w| {
            matches!(
                w,
                Worker::OutboxRelay {
                    skips_aged: false,
                    ..
                } | Worker::OutboxCleanup { .. }
            )
        })
}

/// The candidates of a synthesis made of the primitives of slice 1 only.
fn candidates(scenario: &str) -> (Problem, Vec<Protocol>) {
    let p = catalog::scenario(scenario).unwrap();
    let all = keel::synthesis::enumerate(&p, &p.allowed_authorities, true);
    let ours = all.candidates.into_iter().filter(of_slice_one).collect();
    (p, ours)
}

/// Whether a design is made of the library's elements only (slices 1 and 2).
fn in_library(d: &Protocol) -> bool {
    d.steps.iter().all(|s| {
        matches!(
            s,
            Step::DbCommit { .. }
                | Step::Publish
                | Step::ReadCheck
                | Step::Append { .. }
                | Step::Journal { .. }
        )
    }) && d.workers.iter().all(|w| {
        !matches!(
            w,
            Worker::OutboxRelay {
                skips_aged: true,
                ..
            } | Worker::Resolver { .. }
        )
    })
}

/// The candidates of a synthesis made of the library's elements, with one of slice 2 at
/// least.
fn candidates_of_slice_two(scenario: &str) -> (Problem, Vec<Protocol>) {
    let p = catalog::scenario(scenario).unwrap();
    let all = keel::synthesis::enumerate(&p, &p.allowed_authorities, true);
    let ours = all
        .candidates
        .into_iter()
        .filter(|d| in_library(d) && !of_slice_one(d))
        .collect();
    (p, ours)
}

/// The syntheses with candidates of slice 2, and how many.
const SLICE_TWO: [(&str, usize); 6] = [
    ("db-first", 576),
    ("ordered-db-first", 1_692),
    ("journal", 13_644),
    ("journal-db-first", 13_644),
    ("event-first", 576),
    ("broker-only-db-first", 102),
];

/// The hypotheses that apply, on every candidate of slice 2: the suite reads a sample.
#[test]
#[ignore = "about a minute: cargo test --release --test primitives every_candidate -- --ignored"]
fn every_candidate_of_slice_two_has_the_same_hypotheses() {
    for (scenario, n) in SLICE_TWO {
        let (p, all) = candidates_of_slice_two(scenario);
        assert_eq!(all.len(), n, "{scenario}");
        for d in &all {
            let mine = keel()
                .link(&design(d), &setup(&p, d))
                .unwrap()
                .applies()
                .clone();
            let theirs: BTreeSet<String> = Hypothesis::ALL
                .into_iter()
                .filter(|h| h.modeled() && *h != Hypothesis::MessageIdsUnique && h.applies(&p, d))
                .map(|h| h.key())
                .collect();
            assert_eq!(mine, theirs, "{scenario}: {}", d.id);
        }
    }
}

/// The candidates of slice 2 of one synthesis that are compared to the end and measured: at most
/// 40, evenly spaced. Every candidate, to the end, would take hours and more memory than a desktop
/// has; the hypotheses of every candidate are compared by their own test.
fn sample_of_slice_two(scenario: &str) -> (Problem, Vec<Protocol>) {
    let (p, all) = candidates_of_slice_two(scenario);
    let step = all.len().div_ceil(40).max(1);
    (p, all.into_iter().step_by(step).collect())
}

/// The syntheses the suite reads: enumerating the journal's takes long.
const QUICK: [&str; 4] = [
    "db-first",
    "ordered-db-first",
    "event-first",
    "broker-only-db-first",
];

/// Compares every problem with every design, on several threads, and counts the states.
fn all_compared(problems: &[(String, Problem)], designs: &[Protocol], limit: usize) -> usize {
    let runs: Vec<_> = problems
        .iter()
        .flat_map(|p| designs.iter().map(move |d| (p, d)))
        .collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let work = || {
        let mut states = 0;
        while let Some(((what, p), d)) =
            runs.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
        {
            states +=
                same_graph(p, d, Part::Whole, limit).unwrap_or_else(|e| panic!("{what}: {e}"));
        }
        states
    };
    std::thread::scope(|s| {
        let all: Vec<_> = (0..4).map(|_| s.spawn(work)).collect();
        all.into_iter().map(|t| t.join().unwrap()).sum()
    })
}

/// Every failure on. Without the hypotheses, but `message_ids_unique` (slice 4).
fn worst(scenario: &str, assumed: bool) -> Problem {
    let mut p = catalog::scenario(scenario).unwrap();
    p.failures.max_crashes = 1;
    p.failures.client_retries = true;
    p.failures.lost_acks = true;
    p.failures.db_rollback = true;
    p.failures.broker_unavailable = true;
    p.failures.journal_unavailable = true;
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

/// Explores each design once, with the Rust model or with the library: the states and the
/// steps.
fn explore_all(runs: &[(Problem, Protocol)], library: bool) -> (usize, usize) {
    let limit = 1_200_000;
    let mut size = (0, 0);
    for (p, d) in runs {
        let (states, steps) = if library {
            let l = keel().link(&design(d), &setup(p, d)).unwrap();
            let g = keel::explore::explore_system(&l, limit, &|_| false);
            assert_eq!(l.error(), None);
            (g.states.len(), g.transitions)
        } else {
            let g = keel::explore::explore(p, d, limit);
            (g.states.len(), g.transitions)
        };
        size = (size.0 + states, size.1 + steps);
    }
    size
}

/// The time to explore each design once with each version, by turns: the medians of
/// `rounds`, and their ratio.
fn measure(what: &str, runs: &[(Problem, Protocol)], rounds: usize) {
    let mut times = [Vec::new(), Vec::new()];
    let mut sizes = [(0, 0); 2];
    for _ in 0..rounds {
        for (k, times) in times.iter_mut().enumerate() {
            let start = std::time::Instant::now();
            sizes[k] = explore_all(runs, k == 1);
            times.push(start.elapsed().as_secs_f64());
        }
    }
    assert_eq!(sizes[0], sizes[1], "{what}: not the same graphs");
    let [rust, library] = times.map(|mut t| {
        t.sort_by(f64::total_cmp);
        t[t.len() / 2]
    });
    let (states, steps) = sizes[0];
    println!(
        "{what}: {} designs, {states} states, {steps} steps: Rust {rust:.2} s, library {library:.2} s, ratio {:.2}",
        runs.len(),
        library / rust
    );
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

/// `read_check` before each of the 32 commits; alone, under each authority; and the design
/// that reads before it commits, on every scenario.
#[test]
fn reads_give_the_same_steps() {
    let mut all: Vec<Protocol> = request_steps()[1..]
        .iter()
        .map(|&c| of_steps(vec![Step::ReadCheck, c]))
        .collect();
    for a in [Authority::Database, Authority::Broker, Authority::Journal] {
        let mut d = of_steps(vec![Step::ReadCheck]);
        d.authority = a;
        d.id += &format!(" ({a:?})");
        all.push(d);
    }
    let states = compared(&worst("ordered-db-first", false), &all, Part::Request, 400);
    assert!(states > 5_000, "{states} states only");
    let unchecked = designs_of(&["outbox-unchecked"]);
    for scenario in SCENARIOS {
        for assumed in [true, false] {
            let p = worst(scenario, assumed);
            let states = compared(&p, &unchecked, Part::Request, 400);
            assert!(states > 50, "{scenario}: {states} states only");
        }
    }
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

fn of(scenario: &str) -> Vec<(Problem, Protocol)> {
    let (p, all) = candidates(scenario);
    all.into_iter().map(|d| (p.clone(), d)).collect()
}

/// The commits alone: no send, so no consumer step in either graph.
#[test]
#[ignore = "a measure: cargo test --release --test primitives measure_commits -- --ignored --nocapture"]
fn measure_commits() {
    let p = worst("ordered-db-first", false);
    let all = lists(&request_steps()[1..]).into_iter().step_by(20);
    let runs: Vec<_> = all.map(|d| (p.clone(), d)).collect();
    measure("commits", &runs, 5);
}

#[test]
#[ignore = "a measure: cargo test --release --test primitives measure_db_first -- --ignored --nocapture"]
fn measure_db_first() {
    measure("db-first", &of("db-first"), 5);
}

#[test]
#[ignore = "a measure: cargo test --release --test primitives measure_ordered -- --ignored --nocapture"]
fn measure_ordered() {
    let all: Vec<_> = of("ordered-db-first").into_iter().step_by(4).collect();
    measure("ordered-db-first, one in four", &all, 5);
}

/// The sample of slice 2's candidates, to the end of their graphs.
#[test]
#[ignore = "long: cargo test --release --test primitives the_candidates_of_slice_two -- --ignored --nocapture"]
fn the_candidates_of_slice_two() {
    let mut runs = Vec::new();
    for (scenario, _) in SLICE_TWO {
        let (p, all) = sample_of_slice_two(scenario);
        runs.extend(all.into_iter().map(|d| (p.clone(), d)));
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let work = || {
        let mut states = 0;
        while let Some((p, d)) = runs.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            states += same_graph(p, d, Part::Whole, 1_200_000)
                .unwrap_or_else(|e| panic!("{}: {e}", p.name));
        }
        states
    };
    let states: usize = std::thread::scope(|s| {
        // `KEEL_THREADS`: fewer threads hold fewer graphs at once.
        let threads = std::env::var("KEEL_THREADS")
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(4);
        let all: Vec<_> = (0..threads).map(|_| s.spawn(work)).collect();
        all.into_iter().map(|t| t.join().unwrap()).sum()
    });
    println!("{} candidates, {states} states", runs.len());
}

#[test]
#[ignore = "a measure: cargo test --release --test primitives measure_slice_two -- --ignored --nocapture"]
fn measure_slice_two() {
    for (scenario, _) in SLICE_TWO {
        let (p, all) = sample_of_slice_two(scenario);
        let runs: Vec<_> = all.into_iter().map(|d| (p.clone(), d)).collect();
        measure(scenario, &runs, 5);
    }
}

/// One version alone, for the memory of its process: `KEEL_LIBRARY=1` for the library.
#[test]
#[ignore = "for the memory of a process: see the design document"]
fn measure_memory() {
    let library = std::env::var("KEEL_LIBRARY").is_ok();
    // `KEEL_SLICE_TWO=<synthesis>`: the sample of slice 2's candidates of that synthesis.
    let (p, all) = match std::env::var("KEEL_SLICE_TWO") {
        Ok(scenario) => sample_of_slice_two(&scenario),
        Err(_) => candidates("ordered-db-first"),
    };
    let size = |d: &Protocol| keel::explore::explore(&p, d, 1_200_000).states.len();
    let largest = std::env::var("KEEL_DESIGN")
        .unwrap_or_else(|_| all.iter().max_by_key(|d| size(d)).unwrap().id.clone());
    let d = all.into_iter().find(|d| d.id == largest).unwrap();
    println!("{largest}: {:?}", explore_all(&[(p, d)], library));
}

/// The candidates of two syntheses, to the end of their graphs.
#[test]
#[ignore = "long: cargo test --release --test primitives the_candidates -- --ignored --nocapture"]
fn the_candidates_of_the_syntheses() {
    for (scenario, count) in [("db-first", 84), ("ordered-db-first", 156)] {
        let (p, all) = candidates(scenario);
        assert_eq!(all.len(), count);
        let states = all_compared(&[(scenario.to_string(), p)], &all, 1_200_000);
        println!("{scenario}: {states} states");
    }
}

/// Each hypothesis set of `the_same_graph_as_the_rust_model`: all, all but one, none.
fn hypothesis_sets() -> Vec<(String, Problem)> {
    let mut out = Vec::new();
    for scenario in SCENARIOS {
        let mut all = worst(scenario, true);
        assumed(&mut all);
        for h in declared() {
            let mut p = all.clone();
            p.assumes.remove(&h);
            out.push((format!("{scenario} without {}", h.key()), p));
        }
        out.push((format!("{scenario}, all assumed"), all));
        out.push((format!("{scenario}, none assumed"), worst(scenario, false)));
    }
    out
}

/// The hypothesis sets with one withdrawn, then the two ends.
fn split_sets() -> [Vec<(String, Problem)>; 2] {
    let (ends, one) = hypothesis_sets()
        .into_iter()
        .partition(|(what, _)| what.contains(','));
    [one, ends]
}

/// The primitives of slices 1 and 2, with every failure on: under all
/// the hypotheses, without each one, and without any.
#[test]
fn the_same_graph_as_the_rust_model() {
    assert_eq!(designs().len(), 42);
    let [one, ends] = split_sets();
    assert_eq!((one.len(), ends.len()), (9 * declared().len(), 18));
    let states = all_compared(&one, &designs(), 60);
    let deep = all_compared(&ends, &designs(), 400);
    assert!(states > 50_000 && deep > 50_000, "{states}, {deep}");
}

#[test]
#[ignore = "about 10 minutes: cargo test --release --test primitives deep -- --ignored --nocapture"]
fn the_same_graph_as_the_rust_model_deep() {
    let [one, ends] = split_sets();
    println!(
        "one withdrawn: {} states",
        all_compared(&one, &designs(), 60_000)
    );
    println!(
        "all and none: {} states",
        all_compared(&ends, &designs(), 60_000)
    );
}

/// Each failure off, then no crash and three.
#[test]
fn the_same_graph_without_each_failure() {
    let mut all = Vec::new();
    for scenario in ["db-first", "ordered-db-first"] {
        let p = worst(scenario, false);
        let mut with = |what: &str, change: &dyn Fn(&mut Problem)| {
            let mut p = p.clone();
            change(&mut p);
            all.push((format!("{scenario}, {what}"), p));
        };
        with("no lost ACK", &|p| p.failures.lost_acks = false);
        with("no retry", &|p| p.failures.client_retries = false);
        with("no rollback", &|p| p.failures.db_rollback = false);
        with("no outage", &|p| p.failures.broker_unavailable = false);
        with("dedup expiry", &|p| p.failures.dedup_expiry = true);
        with("no journal outage", &|p| {
            p.failures.journal_unavailable = false
        });
        with("an append window", &|p| {
            p.failures.append_dedup_window = true
        });
        with("no crash", &|p| p.failures.max_crashes = 0);
        with("no crash, no lost ACK", &|p| {
            p.failures.max_crashes = 0;
            p.failures.lost_acks = false;
        });
        with("three crashes", &|p| {
            p.failures.max_crashes = 3;
            p.failures.lost_acks = false;
        });
    }
    all_compared(&all, &designs(), 300);
}

/// The documented losses, one by one, then all of them.
#[test]
fn the_same_graph_with_each_documented_loss_left_out() {
    let losses = [
        Behavior::RelayGivesUp,
        Behavior::RelayUnconfirmed,
        Behavior::ExpiryBeforeDone,
        Behavior::ConsumerAcksFailures,
    ];
    let mut all = Vec::new();
    for assumes in [true, false] {
        let p = worst("ordered-db-first", assumes);
        for b in losses {
            let mut p = p.clone();
            p.excepted.insert(b);
            all.push((format!("{} left out", b.key()), p));
        }
        let mut p = p.clone();
        p.excepted = losses.into();
        all.push(("all left out".into(), p));
    }
    all_compared(&all, &designs(), 400);
}

/// Three operations: the order of the steps over the operations shows.
#[test]
fn the_same_graph_with_three_operations() {
    let mut all = Vec::new();
    for (what, keys) in [("one aggregate", vec![]), ("two aggregates", vec![0, 1, 0])] {
        let mut p = worst("ordered-db-first", false);
        p.domain.quantities = vec![1, 2, 1];
        p.domain.keys = keys;
        all.push((what.to_string(), p));
    }
    all_compared(&all, &designs(), 400);
}

// ---------------------------------------------------------------- slice 2

/// Towards a retry after the append window lapsed: a lapsed window counts, and more when the
/// request runs again. A window lapses only once the entry is written, so a request running
/// then is a retry.
fn lapsed(s: &State) -> usize {
    let n = s.durable.iter().zip(&s.volatile);
    n.map(|(d, v)| match (d.window_lapsed, v.status) {
        (false, _) | (true, HandlerStatus::Completed) => 0,
        (true, HandlerStatus::Running) => 2,
        (true, _) => 1,
    })
    .max()
    .unwrap_or(0)
}

/// A client retry after the append window lapsed, with each guard, and its lost answer.
#[test]
fn a_late_retry_gives_the_same_steps() {
    let mut p = worst("event-first", false);
    // A retry reads its own decision: the stock must hold both.
    p.domain.stock = 250;
    p.failures.append_dedup_window = true;
    let mut seen = BTreeSet::new();
    for id in ["listen-to-yourself", "listen-to-yourself-unchecked"] {
        let d = catalog::get(id).unwrap();
        let w = same_graph_towards(keel(), &p, &d, Part::Whole, None, 2_000, &lapsed)
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(w.read.get(2).is_some_and(|&n| n > 20), "{id}: {:?}", w.read);
        seen.extend(w.labels);
    }
    let w = Walk {
        read: Vec::new(),
        labels: seen,
    };
    saw(
        &w,
        "late retries",
        &[
            "append dedup window lapses",
            "APPEND retry after the dedup window: same event id at the expected position -> idempotent",
            "APPEND retry after the dedup window: appended again [second record]",
            "APPEND retry after the dedup window: appended again [second record], response to client lost",
            "APPEND deduplicated by operation id",
            "APPEND fails: broker unavailable",
            "APPEND accepted [A, P, log entry], response to client lost",
        ],
    );
}

/// The broker decides, and orders the decisions of one aggregate: a copy published after a
/// later decision reaches the consumer after it. Without dedup, it is applied out of order.
#[test]
fn the_broker_orders_its_decisions() {
    let mut p = worst("ordered-db-first", false);
    p.domain.stock = 100;
    assert!(p.requirements.per_key_order);
    let mut d = catalog::get("listen-to-yourself-unchecked").unwrap();
    d.dedup = keel::protocol::Dedup::None;
    let stale = |s: &State| s.durable.iter().filter(|d| d.stale_delivery).count();
    let w = same_graph_towards(keel(), &p, &d, Part::Whole, None, 3_000, &stale)
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(w.read.get(1).is_some_and(|&n| n > 50), "{:?}", w.read);
}

/// Changes published and not checkpointed: held behind an earlier change, or whose ACK was
/// lost.
fn unrecorded_changes(s: &State) -> usize {
    let n = s.durable.iter();
    n.filter(|d| d.history && !d.history_ckpt && d.p()).count()
}

/// Three changes of one aggregate, by a relay that keeps one position: a change held behind
/// an earlier one, and its cut.
#[test]
fn a_held_change_gives_the_same_steps() {
    let mut seen = BTreeSet::new();
    for keys in [vec![], vec![0, 1, 0]] {
        let mut p = worst("ordered-db-first", false);
        p.domain.stock = 10;
        p.domain.quantities = vec![1, 2, 1];
        p.domain.keys = keys;
        let d = positional_history();
        let w = same_graph_towards(
            keel(),
            &p,
            &d,
            Part::Whole,
            None,
            2_000,
            &unrecorded_changes,
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let two = w.read.iter().skip(2).sum::<usize>();
        assert!(two > 50, "{:?}", w.read);
        seen.extend(w.labels);
    }
    let w = Walk {
        read: Vec::new(),
        labels: seen,
    };
    saw(
        &w,
        "held changes",
        &[
            "RECONSTRUCT + RELAY, ACK received; position held at an earlier change [P]",
            "RECONSTRUCT from history + RELAY, ACK received [P]",
            "RECONSTRUCT from history + RELAY, ACK lost",
        ],
    );
}

/// A client retry after the journal's window lapsed, with each guard, and its lost answer.
#[test]
fn a_late_journal_retry_gives_the_same_steps() {
    let mut p = worst("journal", false);
    p.domain.stock = 250;
    p.failures.append_dedup_window = true;
    let mut seen = BTreeSet::new();
    for id in ["event-sourcing-journal", "event-sourcing-journal-unguarded"] {
        let d = catalog::get(id).unwrap();
        let w = same_graph_towards(keel(), &p, &d, Part::Whole, None, 2_000, &lapsed)
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(w.read.get(2).is_some_and(|&n| n > 20), "{id}: {:?}", w.read);
        seen.extend(w.labels);
    }
    let w = Walk {
        read: Vec::new(),
        labels: seen,
    };
    saw(
        &w,
        "late journal retries",
        &[
            "append dedup window lapses",
            "JOURNAL retry after the dedup window: same event id at the expected position -> idempotent",
            "JOURNAL retry after the dedup window: appended again [second record]",
            "JOURNAL retry after the dedup window: appended again [second record], response to client lost",
            "JOURNAL append deduplicated by operation id",
            "JOURNAL append fails: journal unavailable",
            "JOURNAL append accepted [A, journal entry], response to client lost",
        ],
    );
}

/// Whether `label` fits `pattern`, where `*` stands for any text.
fn fits(pattern: &str, label: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or("");
    let Some(mut rest) = label.strip_prefix(first) else {
        return false;
    };
    let parts: Vec<&str> = parts.collect();
    for (k, part) in parts.iter().enumerate() {
        if k == parts.len() - 1 {
            return rest.ends_with(part);
        }
        match rest.find(part) {
            Some(i) => rest = &rest[i + part.len()..],
            None => return false,
        }
    }
    rest.is_empty()
}

/// Every label `model.rs` writes for the elements of slices 1 and 2, but those of an
/// `aborted` operation (slice 3) and of an id collision (slice 4).
const LABELS: &[&str] = &[
    "client retries with the same operation id",
    "CRASH: application process (volatile state lost)",
    "DB_COMMIT commits [*]",
    "DB_COMMIT commits [*], but the handler sees a failure (response lost)",
    "DB_COMMIT replayed: DB_COMMIT commits [*]",
    "DB_COMMIT rejected by in-transaction check (available=* < *)",
    "DB_COMMIT: a write fails, the error is swallowed and the transaction commits * without [*]",
    "DB_COMMIT rolls back (nothing persisted)",
    "DB_COMMIT skipped: operation id already committed",
    "PUBLISH accepted [P]",
    "PUBLISH accepted [P], but the handler sees a failure (response lost)",
    "PUBLISH fails: broker unavailable (no recovery record)",
    "AUTHORIZE reads available=* \u{2265} *: ok (no lock held)",
    "AUTHORIZE reads available=* < *: rejected",
    "AUTHORIZE fails: the database does not answer",
    "AUTHORIZE fails: the broker does not answer",
    "AUTHORIZE fails: the journal does not answer",
    "APPEND accepted [A, P, log entry]",
    "APPEND accepted [A, P, log entry], response to client lost",
    "APPEND accepted [P, log entry]",
    "APPEND accepted [P, log entry], response to client lost",
    "APPEND deduplicated by operation id",
    "APPEND fails: broker unavailable",
    "APPEND rejected: expected-version guard failed (available=* < *)",
    "APPEND retry after the dedup window: same event id at the expected position -> idempotent",
    "APPEND retry after the dedup window: appended again [second record]",
    "APPEND retry after the dedup window: appended again [second record], response to client lost",
    "JOURNAL append accepted [A, journal entry]",
    "JOURNAL append accepted [A, journal entry], response to client lost",
    "JOURNAL append accepted [journal entry]",
    "JOURNAL append accepted [journal entry], response to client lost",
    "JOURNAL append deduplicated by operation id",
    "JOURNAL append fails: journal unavailable",
    "JOURNAL append rejected: expected-version guard failed (available=* < *)",
    "JOURNAL retry after the dedup window: same event id at the expected position -> idempotent",
    "JOURNAL retry after the dedup window: appended again [second record]",
    "JOURNAL retry after the dedup window: appended again [second record], response to client lost",
    "RELAY outbox row -> broker, ACK received [P]",
    "RELAY outbox row -> broker, ACK lost (row stays pending)",
    "RELAY outbox row -> broker, relay crashes before marking it (row stays pending)",
    "RELAY outbox row -> broker, ACK received; position held at an earlier row [P]",
    "RELAY outbox row -> broker, no confirmation awaited: the broker drops it, row marked sent",
    "RELAY outbox row: every retry fails (broker unavailable), row marked failed and never sent again",
    "RELAY outbox row -> broker, ACK received [P]; the range it marks sent also covers *'s row, never sent",
    "RELAY outbox row -> broker, no confirmation awaited: the broker drops it, row marked sent; the range it marks sent also covers *'s row, never sent",
    "EXPIRE sent outbox row",
    "EXPIRE UNSENT outbox row",
    "PROJECT log entry -> database [D] + checkpoint",
    "EXPIRE projected log entry",
    "EXPIRE UNPROJECTED log entry",
    "RECONSTRUCT from history + RELAY, ACK received [P]",
    "RECONSTRUCT + RELAY, ACK received; position held at an earlier change [P]",
    "RECONSTRUCT from history + RELAY, ACK lost",
    "RECONSTRUCT from history + RELAY, relay crashes before its checkpoint",
    "EXPIRE published change history",
    "EXPIRE UNPUBLISHED change history",
    "PROJECT journal entry -> database [D] + checkpoint",
    "RELAY journal entry -> broker, ACK received [P]",
    "RELAY journal entry -> broker, ACK lost (no checkpoint)",
    "RELAY journal entry -> broker, relay crashes before its checkpoint",
    "EXPIRE projected and published journal entry",
    "EXPIRE UNFINISHED journal entry",
    "CONSUME: atomic {record id + business effect} + ACK [N+1]",
    "CONSUME: atomic {record id + effect}, ACK lost -> redelivery",
    "CONSUME: atomic {record id + effect}, consumer crashes before its ACK -> redelivery",
    "CONSUME: business effect + ACK [N+1]",
    "CONSUME: business effect, ACK lost -> redelivery [N+1]",
    "CONSUME: business effect, consumer crashes before its ACK -> redelivery [N+1]",
    "CONSUME: duplicate id detected, ACK (no effect)",
    "CONSUME: handler fails, {record id + effect} rolled back, ACK sent anyway (copy dropped)",
    "CONSUME: handler fails, ACK sent anyway (copy dropped, no effect)",
    "append dedup window lapses",
    "consumer dedup record expires (retention lapsed)",
];

/// The comparisons reach every label the model writes for these elements: a short walk of
/// each design, with lost ACKs and without, then the walks that go far on purpose.
#[test]
fn every_label_of_the_model_is_compared() {
    let mut seen = BTreeSet::new();
    let mut walk = |p: &Problem, d: &Protocol, limit: usize, score: &dyn Fn(&State) -> usize| {
        let w = same_graph_towards(keel(), p, d, Part::Whole, None, limit, score)
            .unwrap_or_else(|e| panic!("{e}"));
        seen.extend(w.labels);
    };
    // Enough stock for both decisions, with lost ACKs and without; then enough for one only,
    // under every hypothesis.
    let mut problems = Vec::new();
    for lost_acks in [true, false] {
        let mut p = worst("ordered-db-first", false);
        p.domain.stock = 250;
        p.failures.lost_acks = lost_acks;
        problems.push(p);
    }
    let mut all = worst("ordered-db-first", true);
    assumed(&mut all);
    assert_eq!(all.domain.quantities, [30, 30]);
    all.domain.stock = 40;
    problems.push(all);
    for p in &problems {
        for d in designs() {
            walk(p, &d, 400, &|_| 0);
        }
    }
    // An append and a journal under an authority that does not decide there: no reference
    // design has one, the syntheses have some.
    for id in ["listen-to-yourself", "event-sourcing-journal"] {
        let mut d = catalog::get(id).unwrap();
        d.authority = Authority::Database;
        walk(&problems[0], &d, 400, &|_| 0);
    }
    // A retry after the append window, an entry held, three rows waiting.
    let mut p = worst("event-first", false);
    p.domain.stock = 250;
    p.failures.append_dedup_window = true;
    for id in [
        "listen-to-yourself",
        "listen-to-yourself-unchecked",
        "event-sourcing-journal",
        "event-sourcing-journal-unguarded",
    ] {
        walk(&p, &catalog::get(id).unwrap(), 2_000, &lapsed);
    }
    let mut p = worst("ordered-db-first", false);
    p.domain.stock = 10;
    p.domain.quantities = vec![1, 2, 1];
    for d in [
        positional_history(),
        catalog::get("outbox-positional-no-dedup").unwrap(),
    ] {
        walk(&p, &d, 2_000, &unrecorded_changes);
        walk(&p, &d, 2_000, &pending);
    }
    let missing: Vec<&&str> = LABELS
        .iter()
        .filter(|l| !seen.iter().any(|x| fits(l, x)))
        .collect();
    assert!(missing.is_empty(), "never compared: {missing:#?}");
}

/// A change of one declaration of slice 2, and where the comparison must see it.
struct Change {
    what: &'static str,
    from: &'static str,
    to: &'static str,
    design: fn() -> Protocol,
    problem: fn() -> Problem,
    score: fn(&State) -> usize,
}

fn none(_: &State) -> usize {
    0
}

fn db_first() -> Problem {
    worst("db-first", false)
}

/// A late retry: the window is declared, and the stock holds a second decision.
fn late() -> Problem {
    let mut p = worst("event-first", false);
    p.domain.stock = 250;
    p.failures.append_dedup_window = true;
    p
}

fn three_ops() -> Problem {
    let mut p = worst("ordered-db-first", false);
    p.domain.stock = 10;
    p.domain.quantities = vec![1, 2, 1];
    p
}

/// One changed word per declaration of slice 2: the comparison sees each.
#[test]
fn a_changed_declaration_of_slice_two_is_seen() {
    let changes = [
        Change {
            what: "the check reads the wrong side",
            from: "\"when\": \"available[self] >= quantity[self]\"",
            to: "\"when\": \"available[self] < quantity[self]\"",
            design: || catalog::get("outbox-unchecked").unwrap(),
            problem: db_first,
            score: none,
        },
        Change {
            what: "the append writes no log entry",
            from: "\"if decides_in_broker: authorize(self)\", \"log[self] = true\", \"publish(self)\"",
            to: "\"if decides_in_broker: authorize(self)\", \"publish(self)\"",
            design: || catalog::get("listen-to-yourself").unwrap(),
            problem: db_first,
            score: none,
        },
        Change {
            what: "a late retry writes no second record",
            from: "\"do\": [\"duplicate_record[self] = true\", \"publish(self)\"]",
            to: "\"do\": [\"publish(self)\"]",
            design: || catalog::get("listen-to-yourself-unchecked").unwrap(),
            problem: late,
            score: lapsed,
        },
        Change {
            what: "the journal never authorizes",
            from: "\"journal_entry[self] = true\", \"if decides_in_journal: authorize(self)\"",
            to: "\"journal_entry[self] = true\"",
            design: || catalog::get("event-sourcing-journal").unwrap(),
            problem: db_first,
            score: none,
        },
        Change {
            what: "the projector projects twice",
            from: "\"guard\": \"log[self] && !effect_in_db[self]\"",
            to: "\"guard\": \"log[self]\"",
            design: || catalog::get("listen-to-yourself").unwrap(),
            problem: db_first,
            score: none,
        },
        Change {
            what: "the log expires unprojected entries",
            from: "\"when\": \"!require_projected && log[self]",
            to: "\"when\": \"log[self]",
            design: || catalog::get("listen-to-yourself").unwrap(),
            problem: db_first,
            score: none,
        },
        Change {
            what: "the history relay never checkpoints",
            from: "\"if !held: history_ckpt[self] = true\"",
            to: "\"if held: history_ckpt[self] = true\"",
            design: || catalog::get("cdc-reconstruction").unwrap(),
            problem: db_first,
            score: none,
        },
        Change {
            what: "the positional relay never holds",
            from: "\"let held = positional && earlier_unrelayed_change[self]\"",
            to: "\"let held = false && earlier_unrelayed_change[self]\"",
            design: positional_history,
            problem: three_ops,
            score: unrecorded_changes,
        },
        Change {
            what: "the history expires unpublished changes",
            from: "\"when\": \"!require_published && change[self]",
            to: "\"when\": \"change[self]",
            design: || catalog::get("cdc-reconstruction").unwrap(),
            problem: db_first,
            score: none,
        },
        Change {
            what: "the journal relay ignores after_projection",
            from: "(effect_in_db[self] || !after_projection)",
            to: "(effect_in_db[self] || true)",
            design: || catalog::get("event-sourcing-journal-db-first").unwrap(),
            problem: db_first,
            score: none,
        },
        Change {
            what: "the journal expires unfinished entries",
            from: "\"when\": \"!require_done && journal_entry[self]",
            to: "\"when\": \"journal_entry[self]",
            design: || catalog::get("event-sourcing-journal").unwrap(),
            problem: db_first,
            score: none,
        },
        Change {
            what: "the journal's projector projects twice",
            from: "\"guard\": \"journal_entry[self] && !effect_in_db[self]\"",
            to: "\"guard\": \"journal_entry[self]\"",
            design: || catalog::get("event-sourcing-journal").unwrap(),
            problem: db_first,
            score: none,
        },
        Change {
            what: "the journal relay never checkpoints",
            from: "{ \"in\": \"journal\", \"do\": [\"journal_ckpt[self] = true\"] }",
            to: "{ \"in\": \"journal\", \"do\": [] }",
            design: || catalog::get("event-sourcing-journal").unwrap(),
            problem: db_first,
            score: none,
        },
        Change {
            what: "the window never lapses",
            from: "\"guard\": \"append_window && (log[self]",
            to: "\"guard\": \"false && (log[self]",
            design: || catalog::get("listen-to-yourself").unwrap(),
            problem: db_first,
            score: none,
        },
    ];
    for c in changes {
        let what = c.what;
        assert_eq!(text().matches(c.from).count(), 1, "{what}");
        let lib = library::read(&text().replace(c.from, c.to))
            .unwrap_or_else(|e| panic!("{what}: {e:?}"));
        let (p, d) = ((c.problem)(), (c.design)());
        same_graph_towards(keel(), &p, &d, Part::Whole, None, 2_000, &c.score)
            .unwrap_or_else(|e| panic!("{what}: {e}"));
        let e = same_graph_towards(&lib, &p, &d, Part::Whole, None, 2_000, &c.score)
            .err()
            .unwrap_or_else(|| panic!("{what}: not seen"));
        assert!(
            e.contains(": step ") && e.contains("next model"),
            "{what}: {e}"
        );
    }
}

/// With the append window declared, the answer of an append or a journal entry is always lost:
/// no step reads `send_outcome_known`, and the library does not list it. `Hypothesis::applies`
/// lists it for every design that sends (decision 4 of the plan of slice 2).
#[test]
fn with_an_append_window_send_outcome_known_is_not_listed() {
    let mut p = worst("event-first", false);
    p.failures.append_dedup_window = true;
    for id in [
        "listen-to-yourself",
        "listen-to-yourself-unchecked",
        "event-sourcing-journal",
        "event-sourcing-journal-unguarded",
    ] {
        let d = catalog::get(id).unwrap();
        let mine = keel()
            .link(&design(&d), &setup(&p, &d))
            .unwrap()
            .applies()
            .clone();
        let mut theirs: BTreeSet<String> = Hypothesis::ALL
            .into_iter()
            .filter(|h| h.modeled() && *h != Hypothesis::MessageIdsUnique && h.applies(&p, &d))
            .map(|h| h.key())
            .collect();
        assert!(theirs.remove("send_outcome_known"), "{id}: {theirs:?}");
        assert_eq!(mine, theirs, "{id}");
    }
}

/// The rows waiting to be sent.
fn pending(s: &State) -> usize {
    s.durable
        .iter()
        .filter(|d| d.outbox == Row::Pending)
        .count()
}

/// Three rows waiting: there the relay marks a range that skips a row, and the order in
/// which it lists its failures shows. A walk from the start does not go that far.
#[test]
fn three_rows_waiting() {
    for keys in [vec![], vec![0, 1, 0]] {
        let mut p = worst("ordered-db-first", false);
        p.domain.stock = 10;
        p.domain.quantities = vec![1, 2, 1];
        p.domain.keys = keys;
        for d in designs() {
            let read = same_graph_towards(keel(), &p, &d, Part::Whole, None, 400, &pending)
                .unwrap_or_else(|e| panic!("{e}"))
                .read;
            let relay = |w: &Worker| matches!(w, Worker::OutboxRelay { .. });
            assert!(
                !d.workers.iter().any(relay) || read.get(3).is_some_and(|&n| n > 50),
                "{}: {read:?}",
                d.id
            );
        }
    }
}

/// The last crash allowed, whatever the limit: after it no step is a crash.
#[test]
fn as_many_crashes_as_allowed() {
    for max in [1, 3] {
        let mut p = worst("db-first", false);
        p.failures.max_crashes = max;
        let crashes = |s: &State| usize::from(s.crashes);
        for d in designs() {
            let read = same_graph_towards(keel(), &p, &d, Part::Whole, None, 400, &crashes)
                .unwrap_or_else(|e| panic!("{e}"))
                .read;
            let last = read.get(usize::from(max)).copied();
            assert!(last.is_some_and(|n| n > 50), "{}: {read:?}", d.id);
        }
    }
}

/// The operations of one aggregate only.
#[test]
fn the_same_graph_for_one_aggregate_group() {
    let p = worst("two-aggregates", false);
    let groups = keel::verify::aggregate_groups(&p).unwrap();
    assert!(groups.len() > 1);
    for g in &groups {
        let active: Vec<bool> = (0..p.domain.quantities.len())
            .map(|e| g.contains(&e))
            .collect();
        for d in designs() {
            same_graph_of(keel(), &p, &d, Part::Whole, Some(&active), 400)
                .unwrap_or_else(|e| panic!("{e}"));
        }
    }
}

/// One changed word per primitive: the comparison sees each.
#[test]
fn a_changed_declaration_is_seen() {
    let changes = [
        (
            "the commit forgets the row",
            "\"do\": [\"row[self] = pending\"]",
            "\"do\": []",
            "outbox",
        ),
        (
            "the send adds no copy",
            "\"published[e] = more(published[e])\"",
            "\"published[e] = published[e]\"",
            "dual-write-db-first",
        ),
        (
            "the relay marks nothing",
            "\"if !held: row[self] = sent\"",
            "\"if held: row[self] = sent\"",
            "outbox",
        ),
        (
            "the cleanup takes pending rows",
            "\"when\": \"!require_sent && (row",
            "\"when\": \"(row",
            "outbox",
        ),
        (
            "the consumer records no id",
            "\"if dedup: seen[self] = true\"",
            "\"if !dedup: seen[self] = true\"",
            "outbox",
        ),
    ];
    let p = worst("db-first", false);
    for (what, from, to, id) in changes {
        assert_eq!(text().matches(from).count(), 1, "{what}");
        let lib =
            library::read(&text().replace(from, to)).unwrap_or_else(|e| panic!("{what}: {e:?}"));
        let d = catalog::get(id).unwrap();
        same_graph(&p, &d, Part::Whole, 400).unwrap();
        let e = same_graph_of(&lib, &p, &d, Part::Whole, None, 400).expect_err(what);
        assert!(
            e.contains(": step ") && e.contains("next model"),
            "{what}: {e}"
        );
    }
}

/// The hypotheses that apply to a design are deduced from the declarations: the same as the
/// ones `Hypothesis::applies` lists by hand.
#[test]
fn the_same_hypotheses_apply() {
    let mut runs: Vec<(Problem, Vec<Protocol>)> = Vec::new();
    for scenario in SCENARIOS {
        let mut all = worst(scenario, true);
        assumed(&mut all);
        runs.push((all, designs()));
        runs.push((worst(scenario, false), designs()));
        runs.push((catalog::scenario(scenario).unwrap(), designs()));
    }
    let (p, db_first) = candidates("db-first");
    let (q, ordered) = candidates("ordered-db-first");
    assert_eq!((db_first.len(), ordered.len()), (84, 156));
    runs.extend([(p, db_first), (q, ordered)]);
    for scenario in QUICK {
        runs.push(sample_of_slice_two(scenario));
    }
    let mut seen = BTreeSet::new();
    for (p, designs) in &runs {
        for d in designs {
            let mine = keel()
                .link(&design(d), &setup(p, d))
                .unwrap()
                .applies()
                .clone();
            let theirs: BTreeSet<String> = Hypothesis::ALL
                .into_iter()
                .filter(|h| h.modeled() && *h != Hypothesis::MessageIdsUnique && h.applies(p, d))
                .map(|h| h.key())
                .collect();
            assert_eq!(mine, theirs, "{}: {}", p.name, d.id);
            seen.extend(mine);
        }
    }
    let all: BTreeSet<String> = declared().iter().map(|h| h.key()).collect();
    assert_eq!(seen, all);
}

/// The engine reads the declarations, it knows none of them.
#[test]
fn the_engine_names_no_primitive() {
    let lib: Value = serde_json::from_str(text()).unwrap();
    let mut names = Vec::new();
    for list in ["primitives", "workers", "environment"] {
        names.extend(lib[list].as_array().unwrap());
    }
    names.extend([&lib["consumer"], &lib["client"]]);
    let mut words = BTreeSet::new();
    for e in names {
        words.insert(e["name"].as_str().unwrap());
        words.extend(
            e["params"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str),
        );
    }
    for list in ["hypotheses", "settings"] {
        words.extend(
            lib[list]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str),
        );
    }
    // The format's own keys, and two words of any Rust code.
    for w in ["consumer", "client", "check", "dedup"] {
        words.remove(w);
    }
    assert!(words.contains("outbox_relay") && words.contains("gives_up"));
    let files = [
        ("src/library.rs", include_str!("../src/library.rs")),
        (
            "src/library/applies.rs",
            include_str!("../src/library/applies.rs"),
        ),
        (
            "src/sketch_file/library.rs",
            include_str!("../src/sketch_file/library.rs"),
        ),
        (
            "src/sketch_interp.rs",
            include_str!("../src/sketch_interp.rs"),
        ),
    ];
    for (file, code) in files {
        let used: BTreeSet<&str> = code
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .collect();
        let both: Vec<_> = words.intersection(&used).collect();
        assert!(
            !code.contains("\"check\"") && !code.contains("\"dedup\""),
            "{file}"
        );
        assert!(both.is_empty(), "{file} names {both:?}");
    }
}

/// A design that names no authority links when nothing of its own that can act reads it,
/// whatever the hypotheses: the append window waits for an entry no step of the outbox
/// writes. A step that asks the authority still needs one.
#[test]
fn a_design_without_an_authority_links_when_nothing_that_acts_reads_it() {
    let p = worst("db-first", false);
    assert!(!p.assumes(Hypothesis::AppendDedupUnbounded));
    for id in ["outbox", "dual-write-db-first"] {
        let d = catalog::get(id).unwrap();
        let mut s = setup(&p, &d);
        s.authority = None;
        if let Err(e) = keel().link(&design(&d), &s) {
            panic!("{id}: {e}");
        }
    }
    let d = catalog::get("listen-to-yourself").unwrap();
    let mut s = setup(&p, &d);
    s.authority = None;
    let e = keel()
        .link(&design(&d), &s)
        .err()
        .expect("an append asks the authority");
    assert!(e.contains("authority"), "{e}");
}
