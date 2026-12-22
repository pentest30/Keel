//! Trace replay. First the known-answer test: two small teaching programs, one in C# and one
//! in Java, that follow one table of 9 states and 14 transitions. Its answers were known,
//! and frozen with their SHA-256, before the replay existed: it is not a prediction. The 28
//! recorded traces come from runs of the programs. The six traces of mutated programs do
//! not: the source has no recording of them, so they are written by hand from its table of
//! mutations, up to the first difference.
//!
//! The account sketch is deterministic and every step of it is observed, so those answers
//! do not exercise the sets of states. The tests on the tiny and presence sketches do.

use keel::predictions::{freeze_path, hex, sha256};
use keel::sketch_interp::{check, config};
use keel::sketch_replay::{
    Event, Model, Outcome, Replay, Trace, TraceFile, model, render_replay, replay, report,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::process::{Command, Output};

const DIR: &str = "tests/fixtures/replay";
const SKETCH: &str = "docs/sketches/account.sketch.json";
const MAP: &str = "docs/sketches/account.map.json";
const TINY: &str = "tests/sketch-files/tiny.sketch.json";
const PRESENCE: &str = "docs/sketches/presence.sketch.json";

fn read(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn model_of(sketch: &str, map: &str) -> Model {
    model(sketch, map).unwrap_or_else(|e| panic!("{e:?}"))
}

fn account() -> Model {
    model_of(&read(SKETCH), &read(MAP))
}

fn traces(file: &str) -> TraceFile {
    TraceFile::parse(&read(&format!("{DIR}/{file}"))).unwrap()
}

/// Replays on the design as built, with the default sizes.
fn run(m: &Model, t: &Trace, max_states: Option<usize>) -> Replay {
    let cfg = config(&m.sketch, &[], &[], &[], &[], &[], max_states).unwrap();
    replay(m, &m.sketch.designs()[0], &cfg, t).unwrap()
}

// ---------------------------------------------------------------- the known answers

/// The expected results, after checking that neither they nor the traces changed.
fn expected() -> Value {
    let path = format!("{DIR}/expected.json");
    let text = read(&path);
    let record = read(&freeze_path(&path));
    assert!(
        record.starts_with(&hex(&sha256(text.as_bytes()))),
        "{path} changed after it was frozen"
    );
    let v: Value = serde_json::from_str(&text).unwrap();
    for (file, hash) in v["sha256"].as_object().unwrap() {
        assert_eq!(traces(file).sha256, hash.as_str().unwrap(), "{file}");
    }
    v
}

fn trace_of(row: &Value) -> Trace {
    let f = traces(row["file"].as_str().unwrap());
    let name = row["trace"].as_str().unwrap();
    f.traces.into_iter().find(|t| t.name == name).unwrap()
}

fn assert_result(r: &Replay, want: &Value) {
    assert_eq!(json!(r.result), want["result"], "{}", r.trace);
}

#[test]
fn the_28_recorded_traces_are_compatible_and_complete() {
    let (m, want) = (account(), expected());
    let rows = want["recorded"].as_array().unwrap();
    assert_eq!(rows.len(), 28);
    for row in rows {
        let r = run(&m, &trace_of(row), None);
        assert_result(&r, row);
        assert_eq!(json!(r.complete), row["complete"], "{}", r.trace);
        assert_eq!(json!(r.explained), row["events"], "{}", r.trace);
        // Every step of this sketch is observed: the path has one step per event.
        assert_eq!(r.witness.len(), r.explained);
    }
}

#[test]
fn the_6_mutations_are_rejected_at_their_known_first_difference() {
    let (m, want) = (account(), expected());
    let rows = want["mutations"].as_array().unwrap();
    assert_eq!(rows.len(), 6);
    for row in rows {
        let r = run(&m, &trace_of(row), None);
        assert_result(&r, row);
        assert_eq!(json!(r.explained), row["explained"], "{}", r.trace);
        assert_eq!(json!(r.observed), row["observed"], "{}", r.trace);
        let events: Vec<&Event> = r.expected.iter().map(|a| &a.event).collect();
        assert_eq!(json!(events), row["expected"], "{}", r.trace);
        assert_eq!(r.compatible_states, 1);
        assert!(!r.complete && !r.unknown_event);
    }
}

#[test]
fn a_trace_cut_short_is_a_prefix_not_a_complete_trace() {
    let (m, want) = (account(), expected());
    let mut count = 0;
    for file in ["cs.trace.json", "java.trace.json"] {
        for t in traces(file).traces {
            for cut in 0..t.events.len() {
                let r = run(&m, &Trace::new(&t.name, t.events[..cut].to_vec()), None);
                assert_result(&r, &want["prefixes"]);
                assert_eq!(json!(r.complete), want["prefixes"]["complete"]);
                // What came next in the recording is among what the model allows.
                assert!(r.expected.iter().any(|a| a.event == t.events[cut]));
                count += 1;
            }
        }
    }
    assert_eq!(json!(count), want["prefixes"]["count"]);
}

#[test]
fn a_budget_too_small_is_inconclusive() {
    let (m, want) = (account(), expected());
    let row = &want["budget"];
    let max = row["max_states"].as_u64().unwrap() as usize;
    let r = run(&m, &trace_of(row), Some(max));
    assert_result(&r, row);
    assert_eq!(json!(r.explained), row["explained"]);
    assert!(r.budget_reached && !r.complete);
    assert_eq!(r.states, max);
}

/// The sketch allows no more than the table: walking what the model allows after each
/// prefix gives the 14 recorded traces of each program, and nothing else.
#[test]
fn the_account_sketch_has_exactly_the_recorded_traces() {
    let m = account();
    let mut all = BTreeSet::new();
    let mut open = vec![Vec::new()];
    while let Some(events) = open.pop() {
        let next = run(&m, &Trace::new("walk", events.clone()), None).expected;
        if next.is_empty() {
            all.insert(events);
            continue;
        }
        for a in next {
            open.push([&events[..], &[a.event]].concat());
        }
    }
    assert_eq!(all.len(), 14);
    for file in ["cs.trace.json", "java.trace.json"] {
        let recorded: BTreeSet<Vec<Event>> =
            traces(file).traces.into_iter().map(|t| t.events).collect();
        assert_eq!(recorded, all, "{file}");
    }
}

// ---------------------------------------------------------------- sets of states

fn ev(event: &str, values: &[(&str, &str)]) -> Event {
    Event {
        event: event.into(),
        values: values
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
    }
}

/// The tiny sketch with a map: an index goes (`env.go`), then its run sets `s` (`r.set`).
fn tiny(steps: Value, invisible: Value) -> Model {
    let map = json!({ "format": 1, "sketch": "tiny", "steps": steps, "invisible": invisible });
    model_of(&read(TINY), &map.to_string())
}

fn tiny_named() -> Model {
    tiny(
        json!([
            { "step": "env.go", "event": "GO", "values": { "who": "{x}" } },
            { "step": "r.set", "event": "SET", "values": { "who": "{self}" } }
        ]),
        json!(["r.unset", "fault.stop"]),
    )
}

/// Replays on the tiny sketch at two indices.
fn at_two(m: &Model, t: &Trace, faults: &[String], max_states: Option<usize>) -> Replay {
    let two = [("n".to_string(), 2)];
    let cfg = config(&m.sketch, &two, faults, &[], &[], &[], max_states).unwrap();
    replay(m, &m.sketch.designs()[0], &cfg, t).unwrap()
}

#[test]
fn invisible_steps_fill_what_nobody_observed() {
    let set = json!([{ "step": "r.set", "event": "SET", "values": { "who": "{self}" } }]);
    let m = tiny(set, json!(["env.go", "r.unset", "fault.stop"]));
    let events = vec![ev("SET", &[("who", "x2")]), ev("SET", &[("who", "x1")])];
    let r = at_two(&m, &Trace::new("t", events), &[], None);
    assert_eq!(r.result, Outcome::Compatible);
    // Each index went first, unseen: either before both events, or just before its own.
    let of = |event| r.witness.iter().filter(move |w| w.event == event);
    assert_eq!(r.witness.len(), 4);
    assert!(of(None).count() == 2 && of(None).all(|w| w.step == "env.go"));
    let sets: Vec<&str> = [1, 2]
        .map(|k| of(Some(k)).next().unwrap().action.as_str())
        .to_vec();
    assert_eq!(sets, ["x2 run sets s", "x1 run sets s"]);
}

#[test]
fn every_compatible_state_is_kept_until_an_event_separates_them() {
    // GO does not say who goes: both indices stay possible.
    let steps = json!([
        { "step": "env.go", "event": "GO" },
        { "step": "r.set", "event": "SET", "values": { "who": "{self}" } }
    ]);
    let m = tiny(steps, json!(["r.unset", "fault.stop"]));
    let go = at_two(&m, &Trace::new("t", vec![ev("GO", &[])]), &[], None);
    assert_eq!((go.result, go.compatible_states), (Outcome::Compatible, 2));
    for who in ["x1", "x2"] {
        let events = vec![ev("GO", &[]), ev("SET", &[("who", who)])];
        let r = at_two(&m, &Trace::new("t", events), &[], None);
        assert_eq!((r.result, r.compatible_states), (Outcome::Compatible, 1));
    }
}

#[test]
fn symmetric_indices_keep_their_identity() {
    let m = tiny_named();
    let events = vec![ev("GO", &[("who", "x2")]), ev("SET", &[("who", "x1")])];
    let r = at_two(&m, &Trace::new("t", events), &[], None);
    assert_eq!((r.result, r.explained), (Outcome::Incompatible, 1));
    let events: Vec<String> = r.expected.iter().map(|a| a.event.to_string()).collect();
    assert_eq!(events, ["GO who=x1", "SET who=x2"]);
}

#[test]
fn a_fault_explains_an_event_only_when_it_is_allowed() {
    let steps = json!([
        { "step": "env.go", "event": "GO", "values": { "who": "{x}" } },
        { "step": "r.set", "event": "SET", "values": { "who": "{self}" } },
        { "step": "fault.stop", "event": "STOP", "values": { "who": "{x}" } }
    ]);
    let m = tiny(steps, json!(["r.unset"]));
    let t = Trace::new(
        "t",
        vec![ev("GO", &[("who", "x1")]), ev("STOP", &[("who", "x1")])],
    );
    assert_eq!(at_two(&m, &t, &[], None).result, Outcome::Incompatible);
    let r = at_two(&m, &t, &["stop".into()], None);
    assert_eq!(r.result, Outcome::Compatible);
}

/// A counterexample of the presence sketch is a path of the model: seen through a map that
/// hides most steps, over a graph with invisible cycles, it stays explained.
#[test]
fn a_path_of_the_model_is_explained_through_a_partial_map() {
    let text = read(PRESENCE);
    let sketch = keel::sketch_file::compile(&text).unwrap();
    let kinds = sketch.kinds();
    let (seen, hidden): (Vec<&str>, Vec<&str>) = kinds
        .iter()
        .map(|(k, _)| k.as_str())
        .partition(|k| k.starts_with("client.") || k.ends_with(".save"));
    let steps: Vec<Value> = seen
        .iter()
        .map(|k| json!({ "step": k, "event": k }))
        .collect();
    let map = json!({ "format": 1, "sketch": "presence", "steps": steps, "invisible": hidden });
    let m = model_of(&text, &map.to_string());
    let d = m.sketch.designs().remove(0);
    let one = [("connections".to_string(), 1)];
    let cfg = config(&m.sketch, &one, &[], &[], &[], &[], None).unwrap();
    let path = check(&m.sketch, &d, &cfg, "converge")
        .unwrap()
        .counterexample
        .expect("the design as built does not converge");
    let events: Vec<Event> = path
        .prefix
        .iter()
        .filter(|s| seen.contains(&s.kind.as_str()))
        .map(|s| ev(&s.kind, &[]))
        .collect();
    assert!(!events.is_empty() && events.len() < path.prefix.len());
    let r = replay(&m, &d, &cfg, &Trace::new("t", events)).unwrap();
    assert_eq!(r.result, Outcome::Compatible);
    assert!(r.witness.iter().any(|w| w.event.is_none()));
}

// ---------------------------------------------------------------- what is missing

fn with_gap(mut t: Trace, before: usize) -> Trace {
    t.gaps[before] = Some("the log was rotated".into());
    t
}

#[test]
fn a_gap_makes_a_compatible_trace_inconclusive_and_an_impossible_one_stays_incompatible() {
    let m = tiny_named();
    let events = vec![ev("GO", &[("who", "x1")]), ev("SET", &[("who", "x2")])];
    let t = Trace::new("t", events);
    assert_eq!(at_two(&m, &t, &[], None).result, Outcome::Incompatible);
    let r = at_two(&m, &with_gap(t, 1), &[], None);
    assert_eq!(r.result, Outcome::Inconclusive);
    assert_eq!(
        r.missing,
        ["events may be missing before event 2: the log was rotated"]
    );
    // x1 sets s once: no lost event explains a second time.
    let set = ev("SET", &[("who", "x1")]);
    let events = vec![ev("GO", &[("who", "x1")]), set.clone(), set];
    let r = at_two(&m, &with_gap(Trace::new("t", events), 2), &[], None);
    assert_eq!((r.result, r.explained), (Outcome::Incompatible, 2));
}

#[test]
fn a_value_the_map_needs_and_the_event_lacks_is_inconclusive() {
    let m = tiny_named();
    let mut events = vec![ev("GO", &[]), ev("SET", &[("who", "x2")])];
    let r = at_two(&m, &Trace::new("t", events.clone()), &[], None);
    assert_eq!(r.result, Outcome::Inconclusive);
    assert_eq!(r.missing, ["event 1 (GO) has no value 'who'"]);
    // Whoever went, a second index cannot set s.
    events.push(ev("SET", &[("who", "x1")]));
    let r = at_two(&m, &Trace::new("t", events), &[], None);
    assert_eq!((r.result, r.explained), (Outcome::Incompatible, 2));
}

#[test]
fn the_budget_gives_an_answer_only_with_a_path() {
    let m = tiny_named();
    let events = vec![ev("GO", &[("who", "x1")]), ev("SET", &[("who", "x1")])];
    let t = Trace::new("t", events);
    // Three states make the whole path.
    let r = at_two(&m, &t, &[], Some(3));
    assert_eq!(r.result, Outcome::Compatible);
    let r = at_two(&m, &t, &[], Some(2));
    assert_eq!((r.result, r.explained), (Outcome::Inconclusive, 1));
    assert!(r.budget_reached);
    // Out of budget on the last event, with a path for it: compatible. What comes next was
    // not searched, and the text does not say that nothing does.
    let steps = json!([{ "step": "env.go", "event": "GO" }]);
    let m = tiny(steps, json!(["r.set", "r.unset", "fault.stop"]));
    let r = at_two(&m, &Trace::new("t", vec![ev("GO", &[])]), &[], Some(2));
    assert_eq!(r.result, Outcome::Compatible);
    assert!(r.budget_reached && r.expected.is_empty());
    assert!(render_replay(&r).contains("next: not computed, the budget ran out"));
}

#[test]
fn an_event_the_map_does_not_know_and_a_value_it_does_not_compare_are_said() {
    let m = tiny_named();
    let go = ev("GO", &[("who", "x1"), ("at", "10:02")]);
    let events = vec![go, ev("LOG", &[("text", "hello")])];
    let r = at_two(&m, &Trace::new("t", events), &[], None);
    assert_eq!((r.result, r.explained), (Outcome::Incompatible, 1));
    assert!(r.unknown_event);
    assert_eq!(r.not_compared, ["GO.at"]);
}

// ---------------------------------------------------------------- files

#[test]
fn the_errors_of_a_map_name_their_field() {
    let errors = |change: &dyn Fn(&mut Value)| -> Vec<String> {
        let mut map: Value = serde_json::from_str(&read(MAP)).unwrap();
        change(&mut map);
        let r = model(&read(SKETCH), &map.to_string());
        r.expect_err("a wrong map")
            .iter()
            .map(|e| e.to_string())
            .collect()
    };
    assert_eq!(
        errors(&|m| m["steps"][0]["step"] = json!("handler.look")),
        [
            "map.steps[0].step: the sketch has no step 'handler.look'",
            "map: step 'handler.find' is neither in steps nor in invisible"
        ]
    );
    assert_eq!(
        errors(&|m| m["invisible"] = json!(["store.saved"])),
        ["map.invisible[0]: step 'store.saved' given twice"]
    );
    assert_eq!(
        errors(&|m| m["ends"] = json!(["STOP"])),
        ["map.ends[0]: no step gives the event 'STOP'"]
    );
    assert_eq!(
        errors(&|m| m["sketch"] = json!("presence")),
        ["map.sketch: a map for 'presence', not for 'account'"]
    );
    let e = errors(&|m| m["steps"][0]["values"] = json!({ "id": "{i}" }));
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(
        e[0].starts_with("map.steps[0].values.id: column 2: "),
        "{e:?}"
    );
}

#[test]
fn a_trace_file_takes_events_and_gaps_only() {
    let parse = |events: Value| {
        let traces = json!([{ "name": "a", "events": events }]);
        let file = json!({ "format": 1, "program": "p", "traces": traces });
        TraceFile::parse(&file.to_string())
    };
    let t = parse(json!([{ "event": "A" }, { "gap": "why" }, { "event": "B" }])).unwrap();
    assert_eq!(t.traces[0].events.len(), 2);
    assert_eq!(t.traces[0].gaps, [None, Some("why".to_string()), None]);
    for bad in [
        json!([{ "event": "A", "gap": "why" }]),
        json!([{ "gap": "why", "values": {} }]),
        json!([{}]),
        json!([{ "event": "A", "value": {} }]),
        json!([{ "event": "A", "values": { "n": 1 } }]),
    ] {
        assert!(parse(bad.clone()).is_err(), "{bad}");
    }
}

// ---------------------------------------------------------------- the command

fn keel(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_keel"))
        .args(["sketch", "replay"])
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn the_command_shows_the_first_difference() {
    let file = format!("{DIR}/mutations.trace.json");
    let out = keel(&[SKETCH, MAP, &file]);
    assert_eq!(out.status.code(), Some(2));
    let text = String::from_utf8(out.stdout).unwrap();
    let block = "\
java-create-twice: INCOMPATIBLE at event 5 of 5
  explained:
     1 FIND
     2 FIND.reply result=NONE
     3 CREATE
     4 CREATE.reply result=TIMEOUT
  just before (1 compatible state):
       the handler must read again after the timeout
  expected:
       FIND  (handler.find_again)
  observed:
     5 CREATE
";
    assert!(text.contains(block), "{text}");
    assert!(text.contains(
        "6 traces: 0 compatible (0 complete, 0 prefix only), 6 incompatible, 0 inconclusive."
    ));
    assert!(text.contains("Scope: A finite set of accepted traces does not prove"));
    assert!(!text.contains("VERIFIED"));
}

#[test]
fn the_command_gives_json_and_exit_codes() {
    let file = format!("{DIR}/cs.trace.json");
    let out = keel(&[SKETCH, MAP, &file, "--json"]);
    assert_eq!(out.status.code(), Some(0));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!((&v["complete"], &v["prefix"]), (&json!(14), &json!(0)));
    assert_eq!(v["params"], json!({ "ids": 2 }));
    assert_eq!(v["traces"][0]["witness"][3]["step"], "remote.created");
    assert_eq!(v["traces"][0]["witness"][3]["event"], 4);
    assert!(v["scope"].as_str().unwrap().contains("does not prove"));
    // The library gives the same report.
    let m = account();
    let cfg = config(&m.sketch, &[], &[], &[], &[], &[], None).unwrap();
    let r = report(&m, &m.sketch.designs()[0], &cfg, &traces("cs.trace.json")).unwrap();
    assert_eq!(serde_json::to_value(&r).unwrap(), v);

    let out = keel(&[SKETCH, MAP, &file, "--max-states", "3"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stdout).contains("0 incompatible, 14 inconclusive"));
    // One identifier in the model: id-2 cannot be explained.
    let out = keel(&[SKETCH, MAP, &file, "--ids", "1"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stdout).contains("6 incompatible"));
    for args in [&[SKETCH, MAP][..], &[SKETCH, MAP, &file, "--what"]] {
        assert_eq!(keel(args).status.code(), Some(1));
    }
}

/// The values of an event read the same whatever their order in the file.
#[test]
fn an_event_reads_as_its_name_then_its_values() {
    let e = ev("SAVE", &[("to", "db"), ("id", "id-1")]);
    assert_eq!(e.to_string(), "SAVE id=id-1 to=db");
    assert_eq!(
        e.values,
        BTreeMap::from([("id".into(), "id-1".into()), ("to".into(), "db".into())])
    );
}
