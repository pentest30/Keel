//! A library (`format: 2`) and the engine that deduces its failures
//! (docs/superpowers/specs/2026-12-23-declarative-primitives-design.md, sections 1 to 5).
//! The library of these tests is made up: none of its names is one of Keel's.

use keel::explore::{Step, System};
use keel::library::{Design, Element, Library, Linked, Setup, read};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// A shelf (a store that may refuse, and whose answer may be lost) and a line that takes
/// what is told to it.
fn made_up() -> Value {
    json!({
        "format": 2,
        "library": "made-up",
        "index": [{ "name": "item", "show": "item{n}" }],
        "enums": [{ "name": "slip", "values": ["blank", "waiting", "gone", "torn"] }],
        "constants": [
            { "name": "room", "type": "number" },
            { "name": "size", "type": "item -> number" },
            { "name": "family", "type": "item -> key" }
        ],
        "settings": ["shelf_refuses", "line_refuses", "retries"],
        "hypotheses": ["shelf_answers", "line_answers", "careful"],
        "stores": [
            { "name": "shelf", "refuses": "shelf_refuses", "outcome_known": "shelf_answers" },
            { "name": "line", "refuses": "line_refuses", "outcome_known": "line_answers" }
        ],
        "state": [
            { "name": "on_shelf", "type": "item -> bool", "in": "shelf" },
            { "name": "times", "type": "item -> count", "in": "shelf" },
            { "name": "label_on", "type": "item -> bool", "in": "shelf" },
            { "name": "slip", "type": "item -> slip", "in": "shelf" },
            { "name": "rank", "type": "item -> ordinal?", "in": "shelf", "per": "family" },
            { "name": "told", "type": "item -> count", "in": "line" },
            { "name": "late", "type": "item -> bool", "in": "facts" }
        ],
        "derived": [
            { "name": "left", "value": "room - sum f in item if on_shelf[f]: size[f]" },
            { "name": "earlier", "for": "e in item",
              "value": "exists f in item: f != e && family[f] == family[e] && rank[f] != none && (rank[e] == none || rank[f] < rank[e])" }
        ],
        "defs": [
            { "def": "tell(e in item)", "do": [
                "if earlier[e]: late[e] = true",
                "told[e] = more(told[e])"
            ] }
        ],
        "primitives": [
            { "name": "put", "params": ["check", "labelled", "slipped", "careless"], "cases": [
                { "when": "check && left < size[self]", "asks": "shelf",
                  "do": ["request[self] = rejected"],
                  "label": "PUT refused (left={left} < {size[self]})" },
                { "operations": [{
                    "in": "shelf",
                    "do": ["on_shelf[self] = true", "times[self] = more(times[self])",
                           "if rank[self] == none: rank[self] = new"],
                    "writes": [
                        { "name": "item", "always": true },
                        { "if": "labelled", "name": "label", "do": ["label_on[self] = true"] },
                        { "if": "slipped", "name": "slip", "do": ["slip[self] = waiting"] }
                    ],
                    "on_write_error": [{
                        "when": "careless || !careful", "then": "ignore",
                        "text": "PUT keeps [{done}], loses [{lost}]"
                    }] }],
                  "label": "PUT [{done}]",
                  "text": { "refused": "PUT fails", "unknown": "{label}, no answer" } }
            ] },
            { "name": "tell",
              "operations": [{ "in": "line", "do": ["tell(self)"] }],
              "label": "TELL" },
            { "name": "hand", "params": ["goes_on", "blind"],
              "operations": [
                  { "in": "line", "do": ["tell(self)"], "on_error": [
                      { "when": "goes_on", "then": "leave", "text": "HAND fails, goes on" },
                      { "when": "blind", "then": "ignore", "text": "HAND looks away", "unknown": "{label}, no answer" }] },
                  { "in": "shelf", "do": ["slip[self] = gone"] }],
              "label": "HAND",
              "text": { "cut": { "lost_ack": "HAND, answer lost", "crash": "CRASH in {self}'s HAND" } } },
            { "name": "look", "asks": "shelf", "label": "LOOK {on_shelf[self] ? 'there' : 'not there'}" }
        ],
        "workers": [
            { "name": "mover", "guard": "slip[self] == waiting",
              "operations": [
                  { "in": "line", "do": ["tell(self)"] },
                  { "in": "shelf", "do": ["slip[self] = gone"] }],
              "label": "MOVE" },
            { "name": "porter", "params": ["blind", "tears", "wide"], "guard": "slip[self] == waiting",
              "outcomes": [
                  { "operations": [
                      { "in": "line", "do": ["tell(self)"], "on_error": [
                          { "when": "blind", "then": "ignore", "loses": "porter_blind", "text": "CARRY into the dark" },
                          { "when": "tears", "do": ["slip[self] = torn"], "text": "CARRY fails, slip torn" }] },
                      { "in": "shelf", "do": ["slip[self] = gone"] }],
                    "label": "CARRY" },
                  { "for": "f in item", "when": "wide && f != self && slip[f] == waiting", "fair": false,
                    "operations": [
                      { "in": "line", "do": ["tell(self)"] },
                      { "in": "shelf", "do": ["slip[self] = gone", "slip[f] = gone"] }],
                    "label": "CARRY, {f} marked too" }] }
        ],
        "consumer": { "name": "nobody", "guard": "false", "label": "NOTHING" },
        "client": { "name": "again", "guard": "retries && (request[self] == failed || request[self] == crashed)",
                    "do": ["request[self] = running"], "fair": false, "label": "asks again" }
    })
}

fn library(v: &Value) -> Library {
    read(&v.to_string()).unwrap_or_else(|e| panic!("{e:?}"))
}

/// What the library `v` is refused for.
fn refused(v: &Value) -> Vec<String> {
    match read(&v.to_string()) {
        Ok(_) => panic!("read"),
        Err(e) => e
            .iter()
            .map(|e| format!("{}: {}", e.path, e.reason))
            .collect(),
    }
}

fn element(name: &str, params: &[&str]) -> Element {
    Element {
        name: name.into(),
        params: params.iter().map(|p| (p.to_string(), true)).collect(),
    }
}

fn design(steps: Vec<Element>) -> Design {
    Design {
        steps,
        workers: Vec::new(),
        consumer: element("nobody", &[]),
    }
}

/// `n` items of size 1 in a room for 10, no failure, every hypothesis assumed.
fn setup(n: usize) -> Setup {
    let all = |names: &[&str], v: bool| names.iter().map(|k| (k.to_string(), v)).collect();
    Setup {
        ops: n,
        constants: BTreeMap::from([
            ("room".to_string(), vec![10]),
            ("size".to_string(), vec![1; n]),
            ("family".to_string(), vec![7; n]),
        ]),
        settings: all(&["shelf_refuses", "line_refuses", "retries"], false),
        hypotheses: all(&["shelf_answers", "line_answers", "careful"], true),
        left_out: BTreeSet::new(),
        lost_acks: false,
        max_crashes: 0,
        active: None,
        authority: None,
    }
}

fn on(s: &mut Setup, names: &[&str]) {
    for n in names {
        s.settings.insert(n.to_string(), true);
    }
}

fn withdraw(s: &mut Setup, names: &[&str]) {
    for n in names {
        s.hypotheses.insert(n.to_string(), false);
    }
}

fn steps(l: &Linked, s: &[u8]) -> Vec<Step<Box<[u8]>, String>> {
    let mut out = Vec::new();
    l.successors(&s.into(), &mut out);
    out
}

/// The steps out of `s`, as "label", with "~" before one that is not fair.
fn labels(l: &Linked, s: &[u8]) -> Vec<String> {
    steps(l, s)
        .iter()
        .map(|x| format!("{}{}", if x.fair { "" } else { "~" }, x.label))
        .collect()
}

/// The state after the step of that label.
fn after(l: &Linked, s: &[u8], label: &str) -> Box<[u8]> {
    let all = steps(l, s);
    let found = all.iter().find(|x| x.label == label);
    match found {
        Some(x) => x.next.clone(),
        None => panic!("no '{label}' in {:?}", labels(l, s)),
    }
}

const RUNNING: u8 = 0;
const COMPLETED: u8 = 1;
const REJECTED: u8 = 2;
const FAILED: u8 = 3;
const CRASHED: u8 = 4;

// ---------------------------------------------------------------- the language

#[test]
fn a_counter_stops_at_many() {
    let lib = library(&made_up());
    let d = design(vec![element("tell", &[]); 4]);
    let l = lib.link(&d, &setup(1)).unwrap();
    let mut s = l.initial();
    let mut seen = vec![l.value(&s, "told", 0)];
    for _ in 0..4 {
        s = after(&l, &s, "item1: TELL");
        seen.push(l.value(&s, "told", 0));
    }
    assert_eq!(seen, [0, 1, 2, 2, 2]);
    assert_eq!(l.value(&s, "request", 0), COMPLETED);
    assert_eq!(l.error(), None);
}

/// A sum under a condition reads the state, and may go below zero.
#[test]
fn numbers_are_sums_of_constants() {
    let lib = library(&made_up());
    let mut st = setup(2);
    st.constants.insert("room".into(), vec![20]);
    st.constants.insert("size".into(), vec![60, 5]);
    let unchecked = lib.link(&design(vec![element("put", &[])]), &st).unwrap();
    let s = after(&unchecked, &unchecked.initial(), "item1: PUT [item]");
    let l = lib
        .link(&design(vec![element("put", &["check"])]), &st)
        .unwrap();
    assert_eq!(
        labels(&l, &l.initial()),
        ["item1: PUT refused (left=20 < 60)", "item2: PUT [item]"]
    );
    assert_eq!(labels(&l, &s), ["item2: PUT refused (left=-40 < 5)"]);
}

/// Ranks are numbered within one family, and a fact can compare them.
#[test]
fn a_rank_is_numbered_within_its_key() {
    let lib = library(&made_up());
    let mut st = setup(3);
    st.constants.insert("family".into(), vec![4, 9, 4]);
    let d = design(vec![element("put", &[]), element("tell", &[])]);
    let l = lib.link(&d, &st).unwrap();
    let mut s = l.initial();
    for k in [2, 1, 3] {
        s = after(&l, &s, &format!("item{k}: PUT [item]"));
    }
    let ranks: Vec<u8> = (0..3).map(|e| l.value(&s, "rank", e)).collect();
    assert_eq!(ranks, [1, 1, 2]);
    for k in 1..=3 {
        s = after(&l, &s, &format!("item{k}: TELL"));
    }
    let late: Vec<u8> = (0..3).map(|e| l.value(&s, "late", e)).collect();
    assert_eq!(late, [0, 0, 1]);
}

/// The made-up library, with `v` at a JSON pointer.
fn with(path: &str, v: Value) -> Value {
    let mut lib = made_up();
    let (parent, last) = path.rsplit_once('/').unwrap();
    let parent = lib
        .pointer_mut(parent)
        .unwrap_or_else(|| panic!("no {path}"));
    match parent {
        Value::Array(a) => a[last.parse::<usize>().unwrap()] = v,
        parent => parent[last] = v,
    }
    lib
}

#[test]
fn what_a_library_is_refused_for() {
    let fact = "is a fact, kept for the properties: no program can read it";
    let asks =
        "a case reads a store, and has neither an operation nor asks: say which store it asks";
    for (path, v, want) in [
        (
            "/workers/0/guard",
            json!("late[self]"),
            format!("workers[0]: 'late' {fact}"),
        ),
        (
            "/primitives/0/cases/0/when",
            json!("late[self]"),
            format!("primitives[0]: 'late' {fact}"),
        ),
        (
            "/workers/0/operations/1/do/0",
            json!("told[self] = one"),
            "workers[0]: an operation in 'shelf' writes 'told', which is in 'line'".into(),
        ),
        (
            "/workers/0/guard",
            json!("slip[self] == lost"),
            "workers[0].guard: column 15: unknown name 'lost'".into(),
        ),
        (
            "/state/1/name",
            json!("on_shelf"),
            "state: 'on_shelf' declared twice".into(),
        ),
        (
            "/state/1/name",
            json!("request"),
            "state: 'request' has a meaning of its own".into(),
        ),
        (
            "/settings/2",
            json!("failed"),
            "settings: 'failed' has a meaning of its own".into(),
        ),
        (
            "/workers/0/operations/1/do",
            json!(["let x = late[self]", "if x: slip[self] = gone"]),
            "workers[0]: 'slip' is written from a fact, which no program can read".into(),
        ),
        (
            "/workers/0/operations/1/do",
            json!(["slip[{f in item | late[f]}] = gone"]),
            "workers[0]: 'slip' is written from a fact, which no program can read".into(),
        ),
        (
            "/primitives/0/cases/0/do",
            json!(["request[self] = late[self] ? rejected : completed"]),
            "primitives[0]: 'request' is written from a fact, which no program can read".into(),
        ),
        (
            "/primitives/3",
            json!({ "name": "look", "guard": "on_shelf[self]", "label": "LOOK" }),
            format!("primitives[3]: {asks}"),
        ),
        (
            "/primitives/3",
            json!({ "name": "look", "let": ["let there = on_shelf[self]"], "label": "LOOK" }),
            format!("primitives[3]: {asks}"),
        ),
        (
            "/primitives/3",
            json!({ "name": "look", "cases": [
                { "when": "on_shelf[self]", "asks": "shelf", "label": "LOOK there" },
                { "label": "LOOK" }] }),
            format!("primitives[3]: {asks}"),
        ),
        (
            "/primitives/2/operations/0/outcome_known",
            json!("careful"),
            "primitives[2]: outcome_known: only a program reads it, on its last operation".into(),
        ),
        (
            "/workers/0/operations/1/outcome_known",
            json!("careful"),
            "workers[0]: outcome_known: only a program reads it, on its last operation".into(),
        ),
        (
            "/primitives/1/name",
            json!("put"),
            "primitives[1].name: 'put' declared twice".into(),
        ),
        (
            "/primitives/0/cases/1/operations/0/writes/1/if",
            json!("on_shelf[self]"),
            "primitives[0]: whether a write is made depends on parameters and constants only"
                .into(),
        ),
        (
            "/primitives/0/cases/1/label",
            json!("PUT {for f in item if on_shelf[f]: '{f}' sep ', '}"),
            "primitives[0].cases[1].label: a list is not displayed in the label of a library"
                .into(),
        ),
    ] {
        let got = refused(&with(path, v));
        assert!(got.contains(&want), "{path}\n wanted {want}\n got {got:#?}");
    }
    let mut lib = made_up();
    lib.pointer_mut("/primitives/0/cases/0")
        .unwrap()
        .as_object_mut()
        .unwrap()
        .remove("asks");
    let want = "primitives[0]: a case reads a store, and has neither an operation nor asks: say which store it asks";
    assert_eq!(refused(&lib), [want]);
}

/// A sketch file does not read what a library adds.
#[test]
fn a_sketch_file_is_not_a_library() {
    let text = std::fs::read_to_string("docs/sketches/cache-aside.sketch.json").unwrap();
    let errs = refused(&serde_json::from_str(&text).unwrap());
    assert!(
        errs.contains(&"format: expected 2: the format of a library".to_string()),
        "{errs:?}"
    );
    let errs = keel::sketch_file::compile(&made_up().to_string()).unwrap_err();
    assert!(errs.iter().any(|e| e.path == "format"), "{errs:?}");
}

// ---------------------------------------------------------------- the failures

/// F1: a refusal ends the request, and is not offered when the store cannot refuse.
#[test]
fn a_store_that_refuses() {
    let lib = library(&made_up());
    let d = design(vec![element("put", &[]), element("tell", &[])]);
    let l = lib.link(&d, &setup(1)).unwrap();
    assert_eq!(labels(&l, &l.initial()), ["item1: PUT [item]"]);
    let mut st = setup(1);
    on(&mut st, &["shelf_refuses", "line_refuses"]);
    let l = lib.link(&d, &st).unwrap();
    assert_eq!(
        labels(&l, &l.initial()),
        ["item1: PUT [item]", "~item1: PUT fails"]
    );
    let s = after(&l, &l.initial(), "item1: PUT fails");
    assert_eq!(l.value(&s, "request", 0), FAILED);
    assert_eq!(l.value(&s, "on_shelf", 0), 0);
    assert_eq!(labels(&l, &s), Vec::<String>::new());
    // Without a text, the engine writes a plain sentence.
    let s = after(&l, &l.initial(), "item1: PUT [item]");
    assert_eq!(
        labels(&l, &s),
        ["item1: TELL", "~item1: TELL: refused, nothing done"]
    );
}

/// F3: done, and the program sees an error, unless the store's hypothesis excludes it.
#[test]
fn an_unknown_outcome() {
    let lib = library(&made_up());
    let d = design(vec![element("put", &[])]);
    let mut st = setup(1);
    withdraw(&mut st, &["shelf_answers"]);
    let l = lib.link(&d, &st).unwrap();
    assert_eq!(
        labels(&l, &l.initial()),
        ["item1: PUT [item]", "~item1: PUT [item], no answer"]
    );
    let s = after(&l, &l.initial(), "item1: PUT [item], no answer");
    assert_eq!(l.value(&s, "request", 0), FAILED);
    assert_eq!(l.value(&s, "on_shelf", 0), 1);
}

/// The writes that can fail one by one: each proper subset, in order, with its own
/// unknown outcome.
#[test]
fn writes_that_fail_alone() {
    let lib = library(&made_up());
    let mut st = setup(1);
    on(&mut st, &["shelf_refuses"]);
    let careful = design(vec![element("put", &["labelled", "slipped"])]);
    let careless = design(vec![element("put", &["labelled", "slipped", "careless"])]);
    let l = lib.link(&careful, &st).unwrap();
    assert_eq!(
        labels(&l, &l.initial()),
        ["item1: PUT [item, label, slip]", "~item1: PUT fails"]
    );
    let subsets = [
        "item1: PUT [item, label, slip]",
        "~item1: PUT keeps [item], loses [label, slip]",
        "~item1: PUT keeps [item, label], loses [slip]",
        "~item1: PUT keeps [item, slip], loses [label]",
        "~item1: PUT fails",
    ];
    let l = lib.link(&careless, &st).unwrap();
    assert_eq!(labels(&l, &l.initial()), subsets);
    let s = after(
        &l,
        &l.initial(),
        "item1: PUT keeps [item, label], loses [slip]",
    );
    assert_eq!(l.value(&s, "label_on", 0), 1);
    assert_eq!(l.value(&s, "slip", 0), 0);
    assert_eq!(l.value(&s, "request", 0), COMPLETED);
    withdraw(&mut st, &["careful", "shelf_answers"]);
    let l = lib.link(&careful, &st).unwrap();
    assert_eq!(
        labels(&l, &l.initial()),
        [
            "item1: PUT [item, label, slip]",
            "~item1: PUT [item, label, slip], no answer",
            "~item1: PUT keeps [item], loses [label, slip]",
            "~item1: PUT keeps [item], loses [label, slip], no answer",
            "~item1: PUT keeps [item, label], loses [slip]",
            "~item1: PUT keeps [item, label], loses [slip], no answer",
            "~item1: PUT keeps [item, slip], loses [label]",
            "~item1: PUT keeps [item, slip], loses [label], no answer",
            "~item1: PUT fails",
        ]
    );
}

/// F4, then the client's retry.
#[test]
fn a_crash_and_a_retry() {
    let lib = library(&made_up());
    let d = design(vec![element("put", &[])]);
    let mut st = setup(1);
    st.max_crashes = 1;
    on(&mut st, &["retries"]);
    let l = lib.link(&d, &st).unwrap();
    let crash = "CRASH: application process (volatile state lost)";
    assert_eq!(
        labels(&l, &l.initial()),
        ["item1: PUT [item]".to_string(), format!("~{crash}")]
    );
    let s = after(&l, &l.initial(), crash);
    assert_eq!(l.value(&s, "request", 0), CRASHED);
    assert_eq!(labels(&l, &s), ["~item1: asks again"]);
    let s = after(&l, &s, "item1: asks again");
    assert_eq!(l.value(&s, "request", 0), RUNNING);
    // The only crash allowed is spent.
    assert_eq!(labels(&l, &s), ["item1: PUT [item]"]);
}

/// A step that writes nothing still asks a store, which can refuse.
#[test]
fn a_step_that_only_asks() {
    let lib = library(&made_up());
    let mut st = setup(1);
    st.constants.insert("room".into(), vec![0]);
    on(&mut st, &["shelf_refuses"]);
    withdraw(&mut st, &["shelf_answers"]);
    let d = design(vec![element("look", &[]), element("put", &["check"])]);
    let l = lib.link(&d, &st).unwrap();
    assert_eq!(
        labels(&l, &l.initial()),
        [
            "item1: LOOK not there",
            "~item1: LOOK not there: refused, nothing done"
        ]
    );
    let s = after(&l, &l.initial(), "item1: LOOK not there");
    let no = "item1: PUT refused (left=0 < 1)";
    assert_eq!(
        labels(&l, &s),
        [no.to_string(), format!("~{no}: refused, nothing done")]
    );
    assert_eq!(l.value(&after(&l, &s, no), "request", 0), REJECTED);
}

/// F2: a step of two operations stops between them. Free with lost acknowledgements, else
/// it costs a crash.
#[test]
fn a_step_cut_between_two_operations() {
    let lib = library(&made_up());
    let mut d = design(vec![element("put", &["slipped"])]);
    d.workers.push(element("mover", &[]));
    let mut st = setup(1);
    let from = |l: &Linked| after(l, &l.initial(), "item1: PUT [item, slip]");
    let l = lib.link(&d, &st).unwrap();
    assert_eq!(labels(&l, &from(&l)), ["item1: MOVE"]);
    st.max_crashes = 1;
    let l = lib.link(&d, &st).unwrap();
    let cut = "item1: MOVE: stops after its first operation";
    assert_eq!(
        labels(&l, &from(&l)),
        ["item1: MOVE".to_string(), format!("~{cut}")]
    );
    let s = after(&l, &from(&l), cut);
    assert_eq!((l.value(&s, "told", 0), l.value(&s, "slip", 0)), (1, 1));
    assert_eq!(labels(&l, &s), ["item1: MOVE"]);
    st.lost_acks = true;
    st.max_crashes = 0;
    let l = lib.link(&d, &st).unwrap();
    let s = after(&l, &from(&l), cut);
    assert_eq!(
        labels(&l, &s),
        ["item1: MOVE".to_string(), format!("~{cut}")]
    );
}

/// A crash allowed once is not offered twice.
#[test]
fn a_cut_costs_one_of_the_crashes() {
    let lib = library(&made_up());
    let mut d = design(vec![element("put", &["slipped"])]);
    d.workers.push(element("mover", &[]));
    let mut st = setup(1);
    st.max_crashes = 1;
    let l = lib.link(&d, &st).unwrap();
    let s = after(&l, &l.initial(), "item1: PUT [item, slip]");
    let s = after(&l, &s, "item1: MOVE: stops after its first operation");
    assert_eq!(labels(&l, &s), ["item1: MOVE"]);
}

/// A program of two operations: what it does with an error decides where it is after a
/// refusal and after a cut. A crash inside the step comes before the crash.
#[test]
fn a_program_that_goes_on_after_an_error() {
    let lib = library(&made_up());
    let mut st = setup(2);
    st.lost_acks = true;
    st.max_crashes = 1;
    on(&mut st, &["line_refuses", "shelf_refuses"]);
    withdraw(&mut st, &["shelf_answers", "line_answers"]);
    st.active = Some(vec![true, false]);
    let crash = "~CRASH: application process (volatile state lost)";
    let run = |params: &[&str]| {
        let d = design(vec![element("hand", params), element("look", &[])]);
        let l = lib.link(&d, &st).unwrap();
        let all = labels(&l, &l.initial());
        let position = |label: &str| {
            let s = after(&l, &l.initial(), label);
            let get = |n: &str| l.value(&s, n, 0);
            (get("request"), get("(position)"), get("told"), get("slip"))
        };
        let mut out = Vec::new();
        for x in &all {
            out.push((x.clone(), position(x.trim_start_matches('~'))));
        }
        out
    };
    let done = ("item1: HAND".to_string(), (RUNNING, 1, 1, 2));
    let inside = ("~CRASH in item1's HAND".to_string(), (CRASHED, 0, 1, 0));
    let outside = (crash.to_string(), (CRASHED, 0, 0, 0));
    let row = |l: &str, v| (l.to_string(), v);
    assert_eq!(
        run(&[]),
        [
            done.clone(),
            row(
                "~item1: HAND: done, but the program sees an error",
                (FAILED, 0, 1, 2)
            ),
            row("~item1: HAND: refused, nothing done", (FAILED, 0, 0, 0)),
            row("~item1: HAND, answer lost", (FAILED, 0, 1, 0)),
            inside.clone(),
            outside.clone(),
        ]
    );
    // The program that goes on: an unknown outcome is the outcome.
    assert_eq!(
        run(&["goes_on"]),
        [
            done.clone(),
            row("~item1: HAND fails, goes on", (RUNNING, 1, 0, 0)),
            row("~item1: HAND, answer lost", (RUNNING, 1, 1, 0)),
            inside.clone(),
            outside.clone(),
        ]
    );
    // The program that does not look: only its first operation is missing, and a lost
    // answer changes nothing.
    assert_eq!(
        run(&["blind"]),
        [
            done,
            row("~item1: HAND looks away", (RUNNING, 1, 0, 2)),
            inside,
            outside,
        ]
    );
}

/// The crash inside a step takes every request with it.
#[test]
fn a_crash_inside_a_step_is_the_crash_of_the_process() {
    let lib = library(&made_up());
    let d = design(vec![element("hand", &[])]);
    let mut st = setup(2);
    st.max_crashes = 1;
    let l = lib.link(&d, &st).unwrap();
    assert_eq!(
        labels(&l, &l.initial()),
        [
            "item1: HAND",
            "item2: HAND",
            "~CRASH in item1's HAND",
            "~CRASH in item2's HAND",
            "~CRASH: application process (volatile state lost)",
        ]
    );
    let s = after(&l, &l.initial(), "CRASH in item2's HAND");
    let both = |n: &str| (l.value(&s, n, 0), l.value(&s, n, 1));
    assert_eq!(both("request"), (CRASHED, CRASHED));
    assert_eq!(both("told"), (0, 1));
    assert_eq!(labels(&l, &s), Vec::<String>::new());
}

/// A worker's reactions, a documented loss left out, and an outcome per other item.
#[test]
fn what_a_worker_does_with_an_error() {
    let lib = library(&made_up());
    let mut st = setup(2);
    st.max_crashes = 1;
    on(&mut st, &["line_refuses"]);
    let run = |params: &[&str], st: &Setup| {
        let mut d = design(vec![element("put", &["slipped"])]);
        d.workers.push(element("porter", params));
        let l = lib.link(&d, st).unwrap();
        let s = after(&l, &l.initial(), "item1: PUT [item, slip]");
        let s = after(&l, &s, "item2: PUT [item, slip]");
        let mine = |x: &String| x.starts_with("item1") || x.starts_with("~item1");
        let all: Vec<String> = labels(&l, &s).into_iter().filter(mine).collect();
        let slips = all.iter().map(|x| {
            let t = after(&l, &s, x.trim_start_matches('~'));
            let get = |n: &str, e| l.value(&t, n, e);
            (get("told", 0), get("slip", 0), get("slip", 1))
        });
        let slips: Vec<(u8, u8, u8)> = slips.collect();
        all.into_iter().zip(slips).collect::<Vec<_>>()
    };
    let row = |l: &str, v| (l.to_string(), v);
    let carry = row("item1: CARRY", (1, 2, 1));
    let cut = row("~item1: CARRY: stops after its first operation", (1, 1, 1));
    let dark = row("~item1: CARRY into the dark", (0, 2, 1));
    // A worker that stops has done nothing and keeps nothing: no step.
    assert_eq!(run(&[], &st), [carry.clone(), cut.clone()]);
    assert_eq!(
        run(&["blind", "tears"], &st),
        [
            carry.clone(),
            dark,
            row("~item1: CARRY fails, slip torn", (0, 3, 1)),
            cut.clone()
        ]
    );
    let wide = row("~item1: CARRY, item2 marked too", (1, 2, 2));
    let wide_cut = "~item1: CARRY, item2 marked too: stops after its first operation";
    assert_eq!(
        run(&["wide"], &st),
        [carry.clone(), cut.clone(), wide, row(wide_cut, (1, 1, 1))]
    );
    st.left_out.insert("porter_blind".into());
    assert_eq!(run(&["blind"], &st), [carry, cut]);
    st.left_out.insert("porter_deaf".into());
    let d = design(vec![element("put", &[])]);
    assert_eq!(
        link_error(&d, &st),
        "no step of the library loses 'porter_deaf'"
    );
}

/// Two failures with one text and one next state are one step.
#[test]
fn one_step_for_one_text_and_one_state() {
    let lib = library(&with(
        "/workers/1/outcomes/1/text",
        json!({ "cut": { "crash": "CARRY stops" } }),
    ));
    let mut d = design(vec![element("put", &["slipped"])]);
    d.workers.push(element("porter", &["wide"]));
    let mut st = setup(3);
    st.max_crashes = 1;
    let l = lib.link(&d, &st).unwrap();
    let mut s = l.initial();
    for k in 1..=3 {
        s = after(&l, &s, &format!("item{k}: PUT [item, slip]"));
    }
    let mine: Vec<String> = labels(&l, &s)
        .into_iter()
        .filter(|x| x.contains("item1: "))
        .collect();
    assert_eq!(
        mine,
        [
            "item1: CARRY",
            "~item1: CARRY: stops after its first operation",
            "~item1: CARRY, item2 marked too",
            "~item1: CARRY stops",
            "~item1: CARRY, item3 marked too",
        ]
    );
}

/// A guard may use the element's names: they are computed first.
#[test]
fn a_guard_reads_the_names_of_its_element() {
    let mut lib = made_up();
    lib["workers"][0]["let"] = json!(["let mine = slip[self] == waiting"]);
    lib["workers"][0]["guard"] = json!("mine");
    let lib = library(&lib);
    let mut d = design(vec![element("put", &["slipped"])]);
    d.workers.push(element("mover", &[]));
    let l = lib.link(&d, &setup(1)).unwrap();
    assert_eq!(labels(&l, &l.initial()), ["item1: PUT [item, slip]"]);
    let s = after(&l, &l.initial(), "item1: PUT [item, slip]");
    assert_eq!(labels(&l, &s), ["item1: MOVE"]);
}

/// Only what can act counts, whatever the problem assumes or leaves out.
#[test]
fn the_hypotheses_that_apply() {
    let lib = library(&made_up());
    let of = |steps: Vec<Element>, workers: Vec<Element>| -> Vec<String> {
        let mut d = design(steps);
        d.workers = workers;
        let mut st = setup(2);
        let all = lib.link(&d, &st).unwrap().applies().clone();
        withdraw(&mut st, &["shelf_answers", "line_answers"]);
        st.left_out.insert("porter_blind".into());
        assert_eq!(*lib.link(&d, &st).unwrap().applies(), all);
        all.into_iter().collect()
    };
    let put = |p: &[&str]| element("put", p);
    // A program sees an error of the last store it writes. No write of this one can fail
    // alone: `careful` is about nothing.
    assert_eq!(of(vec![put(&[])], vec![]), ["shelf_answers"]);
    assert_eq!(of(vec![element("hand", &[])], vec![]), ["shelf_answers"]);
    // One that goes on after any error does not.
    assert_eq!(of(vec![element("hand", &["goes_on"])], vec![]), [""; 0]);
    // A worker sees none.
    assert_eq!(
        of(vec![put(&["slipped"])], vec![element("mover", &[])]),
        ["careful", "shelf_answers"]
    );
}

/// The whole graph, as far as `limit` states: every step out of every state.
fn graph(l: &Linked, limit: usize) -> Vec<(String, Box<[u8]>)> {
    let mut seen = BTreeSet::from([l.initial()]);
    let mut queue = std::collections::VecDeque::from([l.initial()]);
    let mut out = Vec::new();
    for _ in 0..limit {
        let Some(s) = queue.pop_front() else { break };
        for x in steps(l, &s) {
            if seen.insert(x.next.clone()) {
                queue.push_back(x.next.clone());
            }
            out.push((format!("{}{}", x.fair, x.label), x.next));
        }
    }
    assert_eq!(l.error(), None);
    out
}

/// A hypothesis that is not listed changes nothing. Returns the ones listed.
fn applying(lib: &Library, d: &Design, st: &Setup) -> Vec<String> {
    let of = |st: &Setup| {
        let l = lib.link(d, st).unwrap();
        (l.applies().clone(), graph(&l, 1_500))
    };
    let (listed, all) = of(st);
    let mut other = st.clone();
    for v in other.hypotheses.values_mut() {
        *v = !*v;
    }
    for base in [st, &other] {
        let (again, all) = if base.hypotheses == st.hypotheses {
            (listed.clone(), all.clone())
        } else {
            of(base)
        };
        assert_eq!(again, listed);
        for h in base.hypotheses.keys().filter(|h| !listed.contains(*h)) {
            let mut st = base.clone();
            *st.hypotheses.get_mut(h).unwrap() ^= true;
            assert!(
                of(&st).1 == all,
                "'{h}' changes the graph, and is not listed"
            );
        }
    }
    listed.into_iter().collect()
}

/// Every place where a step can read a hypothesis is looked at.
#[test]
fn no_hypothesis_is_missed() {
    let mut st = setup(2);
    st.lost_acks = true;
    st.max_crashes = 1;
    on(&mut st, &["shelf_refuses", "line_refuses", "retries"]);
    let hand = |lib: &Value, params: &[&str], left_out: &[&str]| {
        let mut st = st.clone();
        st.left_out = left_out.iter().map(|x| x.to_string()).collect();
        let d = design(vec![element("hand", params)]);
        applying(&library(lib), &d, &st)
    };
    let moved = |lib: &Value| {
        let mut d = design(vec![element("put", &["slipped"])]);
        d.workers.push(element("mover", &[]));
        applying(&library(lib), &d, &st)
    };
    let has = |all: Vec<String>, h: &str| assert!(all.iter().any(|x| x == h), "{h}: {all:?}");

    assert_eq!(hand(&made_up(), &[], &[]), ["shelf_answers"]);
    assert_eq!(hand(&made_up(), &["blind"], &[]), [""; 0]);
    // It can stop, though a later reaction always holds.
    let on_error = "/primitives/2/operations/0/on_error";
    let lib = with(
        on_error,
        json!([{ "when": "told[self] == zero", "then": "stop" }, { "when": "blind", "then": "ignore" }]),
    );
    has(hand(&lib, &["blind"], &[]), "shelf_answers");
    // It stops when the loss is left out.
    let lib = with(
        on_error,
        json!([{ "then": "ignore", "loses": "hand_blind" }]),
    );
    has(hand(&lib, &[], &["hand_blind"]), "shelf_answers");

    let clean = |mut lib: Value| {
        // `careful` only where the case puts it.
        lib["primitives"][0]["cases"][1]["operations"][0]["on_write_error"][0]["when"] =
            json!("careless");
        lib
    };
    assert_eq!(moved(&clean(made_up())), ["shelf_answers"]);
    // A name given inside an operation.
    let first = "/workers/0/operations/0/do";
    let lib = with(first, json!(["let c = careful", "if c: told[self] = one"]));
    has(moved(&clean(lib)), "careful");
    // Which operations a statement writes.
    let lib = with(first, json!(["told[{f in item | careful}] = one"]));
    has(moved(&clean(lib)), "careful");
    // An index, wherever one is read.
    let at = "careful ? self : self";
    for (k, text) in [
        (0, format!("tell({at})")),
        (0, format!("if earlier[{at}]: told[self] = one")),
        (
            0,
            format!("if family[{at}] == family[self]: told[self] = one"),
        ),
        (0, format!("if left < size[{at}]: told[self] = one")),
        (1, format!("rank[{at}] = new")),
    ] {
        let lib = with(&format!("/workers/0/operations/{k}/do"), json!([text]));
        has(moved(&clean(lib)), "careful");
    }
    // A fact, which the properties read.
    let lib = with("/defs/0/do/0", json!("if !careful: late[e] = true"));
    has(moved(&clean(lib)), "careful");
    // When a store refuses one write of a later operation.
    let mut lib = with("/stores/0/refuses", json!("!careful"));
    lib["workers"][0]["operations"][1]["writes"] =
        json!([{ "name": "times", "do": ["times[self] = many"] }]);
    lib["workers"][0]["operations"][1]["on_write_error"] =
        json!([{ "then": "ignore", "text": "MOVE loses [{lost}]" }]);
    lib["primitives"][0]["cases"][1]["operations"][0]["refuses"] = json!("shelf_refuses");
    has(moved(&clean(lib)), "careful");
}

/// A name given in one write is not read by the next, which may be made without it.
#[test]
fn a_name_ends_with_its_write() {
    let writes = "/primitives/0/cases/1/operations/0/writes";
    let mut lib = with(
        &format!("{writes}/1/do"),
        json!(["let v = true", "label_on[self] = v"]),
    );
    *lib.pointer_mut(&format!("{writes}/2/do")).unwrap() = json!(["if v: slip[self] = waiting"]);
    let got = refused(&lib);
    assert!(
        got.iter().any(|e| e.contains("unknown name 'v'")),
        "{got:?}"
    );
}

// ---------------------------------------------------------------- linking

fn link_error(d: &Design, st: &Setup) -> String {
    match library(&made_up()).link(d, st) {
        Ok(_) => panic!("linked"),
        Err(e) => e,
    }
}

#[test]
fn an_unknown_element_is_refused() {
    let mut d = design(vec![element("throw", &[])]);
    assert_eq!(
        link_error(&d, &setup(1)),
        "unknown primitive 'throw': the library has put, tell, hand, look"
    );
    d.steps = vec![element("tell", &[])];
    d.workers = vec![element("put", &[])];
    assert_eq!(
        link_error(&d, &setup(1)),
        "unknown worker 'put': the library has mover, porter"
    );
}

#[test]
fn an_unknown_parameter_is_refused() {
    let d = design(vec![element("put", &["quick"])]);
    assert_eq!(
        link_error(&d, &setup(1)),
        "put has no parameter 'quick': it has check, labelled, slipped, careless"
    );
    let d = design(vec![element("put", &[])]);
    let mut st = setup(1);
    st.settings.remove("retries");
    assert_eq!(link_error(&d, &st), "the setting 'retries' has no value");
    let mut st = setup(1);
    st.hypotheses.insert("sober".into(), true);
    assert_eq!(link_error(&d, &st), "unknown hypothesis 'sober'");
    let mut st = setup(2);
    st.constants.insert("size".into(), vec![1]);
    assert_eq!(
        link_error(&d, &st),
        "the constant 'size' needs 2 values, 1 given"
    );
}

/// `none` read as a value: the run stops, and says where.
#[test]
fn a_run_time_error_stops_the_run() {
    let lib = library(&with(
        "/primitives/3/label",
        json!("LOOK {(exists f in item: rank[f] < rank[self]) ? 'after' : 'first'}"),
    ));
    let l = lib
        .link(&design(vec![element("look", &[])]), &setup(1))
        .unwrap();
    assert_eq!(labels(&l, &l.initial()), Vec::<String>::new());
    let e = l.error().unwrap();
    assert!(
        e.starts_with("look, item1: primitives[3].label: column ")
            && e.ends_with("a value that is none is read where a value is needed"),
        "{e}"
    );
    // And it stays stopped.
    let mut out = Vec::new();
    l.successors(&l.initial(), &mut out);
    assert!(out.is_empty());
}

// ---------------------------------------------------------------- the store of the authority

/// The test's library, with a step that asks the store of the authority, a step that writes
/// there, and a variable of the authority's.
fn with_authority() -> Value {
    let mut lib = made_up();
    lib["primitives"][3]["asks"] = json!("authority");
    lib["state"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "name": "stamp", "type": "item -> bool", "in": "authority" }));
    lib["primitives"].as_array_mut().unwrap().push(json!({
        "name": "stamp",
        "operations": [{ "in": "authority", "do": ["stamp[self] = true"] }],
        "label": "STAMP",
        "text": { "unknown": "{label}, no answer" }
    }));
    lib
}

fn authority(n: usize, store: &str) -> Setup {
    let mut st = setup(n);
    st.authority = Some(store.into());
    st
}

/// A step that asks `authority` is refused by the store the design's authority names, and only
/// by it.
#[test]
fn a_step_asks_the_store_of_the_authority() {
    let lib = library(&with_authority());
    let d = design(vec![element("look", &[])]);
    let refusal = "~item1: LOOK not there: refused, nothing done";
    for (store, on_, refused) in [
        ("line", "line_refuses", true),
        ("line", "shelf_refuses", false),
        ("shelf", "shelf_refuses", true),
        ("shelf", "line_refuses", false),
    ] {
        let mut st = authority(1, store);
        on(&mut st, &[on_]);
        let l = lib.link(&d, &st).unwrap();
        let all = labels(&l, &l.initial());
        assert_eq!(
            all.iter().any(|x| x == refusal),
            refused,
            "{store}, {on_}: {all:?}"
        );
        assert_eq!(all[0], "item1: LOOK not there");
    }
}

/// An operation in `authority` loses its answer by the hypothesis of the store the authority
/// names.
#[test]
fn an_operation_in_the_authority_follows_its_store() {
    let lib = library(&with_authority());
    let d = design(vec![element("stamp", &[])]);
    let lost = "~item1: STAMP, no answer";
    for (store, withdrawn, unknown) in [
        ("line", "line_answers", true),
        ("line", "shelf_answers", false),
        ("shelf", "shelf_answers", true),
    ] {
        let mut st = authority(1, store);
        withdraw(&mut st, &[withdrawn]);
        let l = lib.link(&d, &st).unwrap();
        let all = labels(&l, &l.initial());
        assert_eq!(
            all.iter().any(|x| x == lost),
            unknown,
            "{store}, {withdrawn}: {all:?}"
        );
        let s = after(&l, &l.initial(), "item1: STAMP");
        assert_eq!(l.value(&s, "stamp", 0), 1);
    }
}

/// The authority is a store of the library, given when a design that asks it is linked.
#[test]
fn the_authority_is_a_store_of_the_library() {
    let lib = library(&with_authority());
    let d = design(vec![element("look", &[])]);
    let err = |st: &Setup| match lib.link(&d, st) {
        Ok(_) => panic!("linked"),
        Err(e) => e,
    };
    assert_eq!(
        err(&authority(1, "attic")),
        "the authority 'attic' is not a store of the library: it has shelf, line"
    );
    assert_eq!(
        err(&setup(1)),
        "look uses the store of the authority, and the design gives no authority"
    );
    // A design that does not ask it needs none.
    assert!(
        lib.link(&design(vec![element("tell", &[])]), &setup(1))
            .is_ok()
    );
}

#[test]
fn authority_is_not_a_name_for_a_store() {
    let mut lib = made_up();
    lib["stores"][1]["name"] = json!("authority");
    assert!(
        refused(&lib)
            .iter()
            .any(|e| e == "stores[1].name: 'authority' has a meaning of its own"),
        "{:?}",
        refused(&lib)
    );
    let mut lib = with_authority();
    lib["primitives"][4]["operations"][0]["do"] = json!(["told[self] = one"]);
    assert!(
        refused(&lib)
            .iter()
            .any(|e| e
                == "primitives[4]: an operation in 'authority' writes 'told', which is in 'line'"),
        "{:?}",
        refused(&lib)
    );
}

/// The hypotheses of the authority's store (its answer and its refusal), of an operation's own
/// answer, and of an environment's guard through a derived value, are all listed.
#[test]
fn no_hypothesis_of_the_new_places_is_missed() {
    let mut st = authority(2, "line");
    st.max_crashes = 1;
    on(&mut st, &["shelf_refuses", "line_refuses", "retries"]);
    let has = |all: Vec<String>, h: &str| assert!(all.iter().any(|x| x == h), "{h}: {all:?}");
    let not = |all: Vec<String>, h: &str| assert!(!all.iter().any(|x| x == h), "{h}: {all:?}");

    // The authority's store answers by `line_answers`, not by `shelf_answers`.
    let lib = library(&with_authority());
    let stamp = design(vec![element("stamp", &[])]);
    has(applying(&lib, &stamp, &st), "line_answers");
    not(applying(&lib, &stamp, &st), "shelf_answers");
    let mut shelf = st.clone();
    shelf.authority = Some("shelf".into());
    has(applying(&lib, &stamp, &shelf), "shelf_answers");

    // The authority's store refuses by a hypothesis: through an operation in it, and through
    // a step that asks it.
    let mut v = with_authority();
    v["stores"][1]["refuses"] = json!("line_refuses && !careful");
    let lib = library(&v);
    has(applying(&lib, &stamp, &st), "careful");
    has(
        applying(&lib, &design(vec![element("look", &[])]), &st),
        "careful",
    );
    not(applying(&lib, &stamp, &shelf), "careful");

    // An operation's own answer.
    let mut v = with_authority();
    v["primitives"][4]["operations"][0]["outcome_known"] = json!("careful");
    let lib = library(&v);
    has(applying(&lib, &stamp, &st), "careful");
    not(applying(&lib, &stamp, &st), "line_answers");

    // An environment's guard, through a derived value.
    let mut v = made_up();
    v["derived"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "name": "fading", "value": "line_refuses || !careful" }));
    v["environment"] = json!([{ "name": "fade", "guard": "fading && on_shelf[self]", "fair": false,
        "operations": [{ "in": "shelf", "do": ["on_shelf[self] = false"] }], "label": "FADE" }]);
    let lib = library(&v);
    let put = design(vec![element("put", &[])]);
    let mut quiet = setup(2);
    quiet.max_crashes = 1;
    has(applying(&lib, &put, &quiet), "careful");
    // Nothing writes what the guard reads: the environment never acts.
    not(
        applying(&lib, &design(vec![element("tell", &[])]), &quiet),
        "careful",
    );
}
