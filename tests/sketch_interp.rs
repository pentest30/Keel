//! The interpreter of sketch files: the presence file, run step by step, gives the native
//! sketch's states, labels, actors and kinds.

use keel::explore::{System, explore_system};
use keel::sketch_file::{Design, Sketch, compile, load};
use keel::sketch_interp::{
    FileMatrix, Instance, RunConfig, Succ, check, config, describe, instance, matrix, render_check,
    render_matrix,
};
use keel::sketch_presence as native;
use serde_json::{Value, json};
use std::collections::HashSet;

const PRESENCE: &str = "docs/sketches/presence.sketch.json";
const TINY: &str = "tests/sketch-files/tiny.sketch.json";

fn presence() -> Sketch {
    load(PRESENCE).unwrap_or_else(|e| panic!("{PRESENCE}: {e:?}"))
}

fn design(sk: &Sketch, code: &str) -> Design {
    sk.parse_code(code)
        .unwrap_or_else(|| panic!("no design {code}"))
}

/// The three effective values of the two hypotheses: neither, the write only, both.
const HYPS: [(&str, bool, bool); 3] = [
    ("neither", false, false),
    ("write", false, true),
    ("both", true, true),
];

fn presence_cfg(sk: &Sketch, faults: &[&str], hyp: (bool, bool)) -> RunConfig {
    let (before, write) = hyp;
    let (assume, withdraw): (Vec<String>, Vec<String>) = match (before, write) {
        (true, _) => (vec!["heartbeat_before_close".into()], vec![]),
        (false, true) => (
            vec!["heartbeat_write_before_close".into()],
            vec!["heartbeat_before_close".into()],
        ),
        (false, false) => (
            vec![],
            vec![
                "heartbeat_before_close".into(),
                "heartbeat_write_before_close".into(),
            ],
        ),
    };
    let faults: Vec<String> = faults.iter().map(|s| s.to_string()).collect();
    config(
        sk,
        &[("connections".into(), 1)],
        &faults,
        &[],
        &assume,
        &withdraw,
        None,
    )
    .unwrap()
}

/// The successor whose label starts with `prefix`; there must be exactly one.
fn take(succs: &[Succ], prefix: &str) -> Succ {
    let found: Vec<&Succ> = succs
        .iter()
        .filter(|s| s.label.starts_with(prefix))
        .collect();
    assert_eq!(
        found.len(),
        1,
        "'{prefix}' among {:?}",
        succs.iter().map(|s| &s.label).collect::<Vec<_>>()
    );
    found[0].clone()
}

#[test]
fn initial_state_describes_as_native() {
    let sk = presence();
    let d = design(&sk, "separate+loaded");
    let cfg = presence_cfg(&sk, &[], (false, false));
    let inst = instance(&sk, &d, &cfg);
    assert_eq!(
        describe(&sk, &d, &cfg, &inst.initial()).unwrap(),
        "row offline | registry: c1 - | connected: none"
    );
}

#[test]
fn native_counterexamples_replay_step_by_step() {
    let sk = presence();
    let mut replayed = 0;
    for code in [
        "separate+loaded",
        "atomic+versioned",
        "separate+guarded+rec",
        "separate+loaded+excl",
        "atomic+loaded+hb+tomb",
    ] {
        let nd = native::Design::parse(code).unwrap();
        let d = design(&sk, code);
        for faults in native::fault_sets() {
            let names: Vec<&str> = faults.iter().map(|f| f.name()).collect();
            for (hname, before, write) in HYPS {
                let ncfg = native::Config {
                    connections: 1,
                    faults: faults.clone(),
                    heartbeat_before_close: before,
                    heartbeat_write_before_close: write,
                    ..native::Config::default()
                };
                let c = native::check(&nd, &ncfg, native::Prop::Converge);
                let cfg = presence_cfg(&sk, &names, (before, write));
                let inst = instance(&sk, &d, &cfg);
                // The same state space: no extra successor, no local left behind, no
                // ordinal rank that differs between equivalent states.
                let g = explore_system(&inst, 1_000_000, &|_| false);
                assert_eq!(g.states.len(), c.states, "{code} {names:?} {hname}: states");
                let Some(cx) = c.counterexample else { continue };
                let mut state = inst.initial();
                for (n, step) in cx.prefix.iter().chain(cx.cycle.iter()).enumerate() {
                    let at = format!("{code} {names:?} {hname}, step {n}");
                    let succs = inst
                        .successors(&state)
                        .unwrap_or_else(|e| panic!("{at}: {e}"));
                    let found: Vec<&Succ> =
                        succs.iter().filter(|s| s.label == step.action).collect();
                    assert_eq!(
                        found.len(),
                        1,
                        "{at}: '{}' among {:?}",
                        step.action,
                        succs.iter().map(|s| &s.label).collect::<Vec<_>>()
                    );
                    let s = found[0];
                    assert_eq!(
                        describe(&sk, &d, &cfg, &s.next).unwrap(),
                        step.state,
                        "{at}"
                    );
                    assert_eq!(s.actor, step.actor, "{at}");
                    assert_eq!(s.key, step.kind, "{at}");
                    state = s.next.clone();
                }
                replayed += 1;
            }
        }
    }
    assert!(replayed >= 10, "only {replayed} counterexamples replayed");
}

#[test]
fn ordinals_are_renumbered() {
    let sk = presence();
    let d = design(&sk, "atomic+versioned");
    let cfg = presence_cfg(&sk, &[], (false, false));
    let inst = instance(&sk, &d, &cfg);
    let row = |s: &[u8]| {
        let text = describe(&sk, &d, &cfg, s).unwrap();
        text.split(" | ").next().unwrap().to_string()
    };
    let s = inst.initial();
    let s = take(&inst.successors(&s).unwrap(), "c1 opens").next;
    let s = take(
        &inst.successors(&s).unwrap(),
        "c1 open handler runs the script",
    )
    .next;
    assert!(row(&s).ends_with("(older version)"), "{}", row(&s));
    let s = take(
        &inst.successors(&s).unwrap(),
        "c1 open handler: update to online applied",
    )
    .next;
    assert!(row(&s).ends_with("(latest version)"), "{}", row(&s));

    // With a heartbeat that takes a new version and writes it, the ordinals come back to
    // the same ranks: the state is the same, byte for byte.
    let d = design(&sk, "atomic+versioned+hb");
    let inst = instance(&sk, &d, &cfg);
    let mut s = inst.initial();
    for step in [
        "c1 opens",
        "c1 open handler runs the script",
        "c1 open handler: update to online applied",
    ] {
        s = take(&inst.successors(&s).unwrap(), step).next;
    }
    let first = s.clone();
    for step in [
        "c1 client sends a heartbeat",
        "c1 heartbeat runs the script",
        "c1 heartbeat: update to online applied",
    ] {
        s = take(&inst.successors(&s).unwrap(), step).next;
    }
    assert_eq!(s, first);
}

/// The tiny sketch, changed by `f`.
fn tiny(f: impl FnOnce(&mut Value)) -> Sketch {
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(TINY).unwrap()).unwrap();
    f(&mut v);
    compile(&v.to_string()).unwrap_or_else(|e| panic!("{e:?}"))
}

fn tiny_cfg(sk: &Sketch, n: usize) -> RunConfig {
    config(sk, &[("n".into(), n)], &[], &[], &[], &[], None).unwrap()
}

#[test]
fn a_none_comparison_is_an_error_not_a_panic() {
    let sk = tiny(|v| {
        v["state"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name": "o", "type": "ordinal?"}));
        v["runs"][0]["locals"] = json!([{"name": "w", "type": "ordinal"}]);
        v["runs"][0]["steps"][0]["do"] = json!(["if o >= w: s = on"]);
    });
    let d = sk.designs()[0].clone();
    let cfg = tiny_cfg(&sk, 1);
    let inst = instance(&sk, &d, &cfg);
    let s = take(&inst.successors(&inst.initial()).unwrap(), "x1 goes").next;
    let err = inst.successors(&s).unwrap_err();
    assert!(err.contains("r.set") && err.contains("none"), "{err}");
    assert!(err.contains("runs[0].steps[0].do[0]"), "{err}");
}

#[test]
fn a_none_in_a_guard_names_the_action_and_the_field() {
    let sk = tiny(|v| {
        let state = v["state"].as_array_mut().unwrap();
        state.push(json!({"name": "o", "type": "ordinal?"}));
        state.push(json!({"name": "q", "type": "ordinal"}));
        v["actions"][0]["guard"] = json!("p[x] == idle && o >= q");
    });
    let d = sk.designs()[0].clone();
    let cfg = tiny_cfg(&sk, 1);
    let inst = instance(&sk, &d, &cfg);
    let err = inst.successors(&inst.initial()).unwrap_err();
    assert!(
        err.contains("env.go") && err.contains("actions[0].guard") && err.contains("none"),
        "{err}"
    );
}

/// A tiny sketch with `o: ordinal?` (always none) and `q: ordinal` in its state.
fn tiny_with_none(f: impl FnOnce(&mut Value)) -> Sketch {
    tiny(|v| {
        let state = v["state"].as_array_mut().unwrap();
        state.push(json!({"name": "o", "type": "ordinal?"}));
        state.push(json!({"name": "q", "type": "ordinal"}));
        f(v);
    })
}

#[test]
fn a_none_in_a_hypothesis_names_the_hypothesis_and_the_field() {
    let sk = tiny_with_none(|v| v["hypotheses"][0]["while"] = json!("o >= q"));
    let d = sk.designs()[0].clone();
    let cfg = config(&sk, &[("n".into(), 1)], &[], &[], &["h".into()], &[], None).unwrap();
    let err = check(&sk, &d, &cfg, "on").unwrap_err();
    assert!(
        err.contains("hypothesis h") && err.contains("hypotheses[0].while"),
        "{err}"
    );
}

#[test]
fn a_none_in_a_property_names_the_property_and_the_field() {
    let sk = tiny_with_none(|v| v["properties"][0]["converge"] = json!("o >= q"));
    let d = sk.designs()[0].clone();
    let cfg = tiny_cfg(&sk, 1);
    let err = check(&sk, &d, &cfg, "on").unwrap_err();
    assert!(
        err.contains("property on") && err.contains("properties[0].converge"),
        "{err}"
    );
}

#[test]
fn a_run_bound_to_the_first_phase_value_runs_from_the_start() {
    // Every index starts in its phase's first value: a run bound to it is in progress.
    let sk = tiny(|v| {
        v["runs"][0]["phase"] = json!("idle");
        v["actions"][0]["guard"] = json!("false");
    });
    let d = sk.designs()[0].clone();
    let cfg = tiny_cfg(&sk, 1);
    let inst = instance(&sk, &d, &cfg);
    let succs = inst.successors(&inst.initial()).unwrap();
    take(&succs, "x1 run sets s");
}

#[test]
fn a_phase_change_in_end_keeps_the_locals_for_the_rest_of_end() {
    let sk = tiny(|v| {
        v["runs"][0]["locals"] = json!([{"name": "w", "type": "bool"}]);
        v["runs"][0]["steps"][0]["do"] = json!(["w = true", "s = on"]);
        v["runs"][0]["end"] = json!(["p[self] = done", "if w: s = off"]);
    });
    // The design with f off: the run has one step, then its end.
    let d = sk.designs()[0].clone();
    let cfg = tiny_cfg(&sk, 1);
    let inst = instance(&sk, &d, &cfg);
    let s = take(&inst.successors(&inst.initial()).unwrap(), "x1 goes").next;
    let s = take(&inst.successors(&s).unwrap(), "x1 run sets s").next;
    assert_eq!(inst.describe(&s).unwrap(), "s off");
}

#[test]
fn a_step_that_restarts_its_own_run_leaves_it_at_its_first_step() {
    // The design with f on: the run sets s, then unsets it. Its first step restarts it, so
    // the run never reaches its second step.
    let by_phase = |v: &mut Value| {
        v["runs"][0]["steps"][0]["do"] = json!(["s = on", "p[self] = idle", "p[self] = busy"]);
    };
    let by_start = |v: &mut Value| {
        let run = v["runs"][0].as_object_mut().unwrap();
        run.remove("phase");
        run.remove("end");
        v["runs"][0]["steps"][0]["do"] = json!(["s = on", "start r(self)"]);
        v["actions"][0]["do"] = json!(["start r(x)"]);
        v["faults"][0]["actions"][0]["do"] = json!(["stop r(x)"]);
    };
    for sk in [tiny(by_phase), tiny(by_start)] {
        let d = sk.designs()[1].clone();
        assert_eq!(sk.code(&d), "f");
        let cfg = tiny_cfg(&sk, 1);
        let inst = instance(&sk, &d, &cfg);
        let s = take(&inst.successors(&inst.initial()).unwrap(), "x1 goes").next;
        let s = take(&inst.successors(&s).unwrap(), "x1 run sets s").next;
        take(&inst.successors(&s).unwrap(), "x1 run sets s");
    }
}

#[test]
fn a_cycle_shows_its_steady_steps() {
    // Two self-loops on the wrong end: the cycle is the steady one, declared second.
    let sk = tiny(|v| {
        let action = |key: &str, steady: bool| {
            json!({"key": key, "text": key, "actor": "env", "steady": steady,
                   "guard": "true", "do": [], "label": key})
        };
        v["actions"] = json!([action("env.look", false), action("env.tick", true)]);
    });
    let d = sk.designs()[0].clone();
    let c = check(&sk, &d, &tiny_cfg(&sk, 1), "on").unwrap();
    let cycle: Vec<String> = c
        .counterexample
        .expect("s stays off")
        .cycle
        .into_iter()
        .map(|s| s.kind)
        .collect();
    assert_eq!(cycle, ["env.tick"]);
}

#[test]
fn same_label_different_steadiness_is_an_error() {
    let sk = tiny(|v| {
        let mut other = v["actions"][0].clone();
        other["key"] = json!("env.again");
        other["steady"] = json!(true);
        v["actions"].as_array_mut().unwrap().push(other);
    });
    let d = sk.designs()[0].clone();
    let cfg = tiny_cfg(&sk, 1);
    let inst = instance(&sk, &d, &cfg);
    let err = inst.successors(&inst.initial()).unwrap_err();
    assert!(err.contains("env.go") && err.contains("env.again"), "{err}");
}

#[test]
fn lowest_takes_the_lowest_eligible_index() {
    let sk = tiny(|v| v["actions"][0]["lowest"] = json!(true));
    let d = sk.designs()[0].clone();
    let cfg = tiny_cfg(&sk, 2);
    let inst = instance(&sk, &d, &cfg);
    let goes: Vec<String> = inst
        .successors(&inst.initial())
        .unwrap()
        .into_iter()
        .filter(|s| s.key == "env.go")
        .map(|s| s.label)
        .collect();
    assert_eq!(goes, ["x1 goes"]);
}

// ---------------------------------------------------------------- symmetry

/// A renaming of indices in a label, word by word.
type Names = [(&'static str, &'static str)];

fn renamed(label: &str, names: &Names) -> String {
    label
        .split(' ')
        .map(|w| names.iter().find(|(a, _)| *a == w).map_or(w, |(_, b)| b))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Every concrete state with its image under each renaming: the images follow the same
/// path with the indices renamed. The representative takes no part in it.
fn images(inst: &Instance, renamings: &[&Names]) -> Vec<Vec<Box<[u8]>>> {
    let init = inst.concrete_initial().unwrap();
    let mut seen = HashSet::from([init.clone()]);
    let mut out = vec![vec![init; renamings.len() + 1]];
    let mut k = 0;
    while k < out.len() {
        let row = out[k].clone();
        k += 1;
        let next: Vec<Vec<Succ>> = row.iter().map(|s| inst.successors(s).unwrap()).collect();
        for x in &next[0] {
            let mut to = vec![x.next.clone()];
            for (succs, names) in next[1..].iter().zip(renamings) {
                let want = renamed(&x.label, names);
                let y = succs.iter().find(|y| y.label == want);
                to.push(y.unwrap_or_else(|| panic!("no '{want}'")).next.clone());
            }
            if seen.insert(to[0].clone()) {
                out.push(to);
            }
        }
    }
    out
}

/// The representative is the least image, and `check` keeps one state per class.
fn symmetry_is_exact_for(sk: &Sketch, cfg: &RunConfig, renamings: &[&Names]) {
    for d in sk.designs() {
        let inst = instance(sk, &d, cfg);
        let rows = images(&inst, renamings);
        let mut classes = HashSet::new();
        for row in &rows {
            let least = row.iter().min().unwrap();
            for s in row {
                assert_eq!(&inst.canonical(s), least, "{}", sk.code(&d));
            }
            classes.insert(least.clone());
        }
        let c = check(sk, &d, cfg, "on").unwrap();
        assert_eq!(c.states, classes.len(), "{}", sk.code(&d));
        assert!(classes.len() < rows.len(), "nothing was reduced");
    }
}

const SWAP_X: &Names = &[("x1", "x2"), ("x2", "x1")];

fn stop_cfg(sk: &Sketch, params: &[(&str, usize)]) -> RunConfig {
    let params: Vec<(String, usize)> = params.iter().map(|(n, v)| (n.to_string(), *v)).collect();
    config(sk, &params, &["stop".into()], &[], &[], &[], None).unwrap()
}

#[test]
fn symmetry_is_exact_at_two_and_three_indices() {
    let sk = tiny(|v| v["params"][0]["max"] = json!(3));
    // Below the maximum, the third position never moves: it would give a lesser state.
    symmetry_is_exact_for(&sk, &stop_cfg(&sk, &[("n", 2)]), &[SWAP_X]);
    symmetry_is_exact_for(
        &sk,
        &stop_cfg(&sk, &[("n", 3)]),
        &[
            SWAP_X,
            &[("x1", "x3"), ("x3", "x1")],
            &[("x2", "x3"), ("x3", "x2")],
            &[("x1", "x2"), ("x2", "x3"), ("x3", "x1")],
            &[("x1", "x3"), ("x3", "x2"), ("x2", "x1")],
        ],
    );
}

#[test]
fn symmetry_moves_and_renames_stored_sets() {
    // A set in a run's local, an array of sets and a shared set.
    let sk = tiny(|v| {
        v["runs"][0]["locals"] = json!([{"name": "seen", "type": "set i"}]);
        v["state"].as_array_mut().unwrap().extend([
            json!({"name": "last", "type": "i -> set i"}),
            json!({"name": "marks", "type": "set i"}),
        ]);
        v["runs"][0]["steps"][0]["do"] = json!([
            "s = on",
            "seen = {c in i | p[c] == busy}",
            "marks = marks + {self}"
        ]);
        v["runs"][0]["steps"][1]["do"] = json!(["s = off", "last[self] = seen"]);
    });
    symmetry_is_exact_for(&sk, &stop_cfg(&sk, &[("n", 2)]), &[SWAP_X]);
}

/// Tiny with a second symmetric index, `k`, over a second parameter.
fn two_sets(max: usize) -> Sketch {
    tiny(|v| {
        v["params"][0]["max"] = json!(max);
        v["params"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name": "m", "min": 1, "max": max, "default": 1}));
        v["index"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name": "k", "size": "m", "symmetric": true, "show": "y{n}"}));
        v["phases"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name": "q", "over": "k", "values": ["up", "down"]}));
        v["actions"].as_array_mut().unwrap().push(json!(
            {"key": "env.flip", "text": "an index of the second set flips", "for": "y in k",
             "actor": "env", "steady": false, "guard": "q[y] == up", "do": ["q[y] = down"],
             "label": "{y} flips"}));
    })
}

#[test]
fn symmetry_of_two_sets_is_the_product_of_theirs() {
    let sk = two_sets(2);
    let swap_y: &Names = &[("y1", "y2"), ("y2", "y1")];
    let both: &Names = &[("x1", "x2"), ("x2", "x1"), ("y1", "y2"), ("y2", "y1")];
    let cfg = stop_cfg(&sk, &[("n", 2), ("m", 2)]);
    symmetry_is_exact_for(&sk, &cfg, &[SWAP_X, swap_y, both]);
}

#[test]
fn symmetry_with_too_many_permutations_is_an_input_error() {
    let sk = two_sets(8);
    let cfg = |n, m| {
        let p = [("n".to_string(), n), ("m".to_string(), m)];
        config(&sk, &p, &[], &[], &[], &[], None).map(|_| ())
    };
    assert_eq!(cfg(8, 1), Ok(()));
    let e = cfg(8, 2).unwrap_err();
    assert!(e.contains("80640 permutations"), "{e}");
}

#[test]
fn a_non_symmetric_index_is_not_reduced() {
    let sk = tiny(|v| v["index"][0]["symmetric"] = json!(false));
    let cfg = stop_cfg(&sk, &[("n", 2)]);
    let d = sk.designs()[1].clone();
    let rows = images(&instance(&sk, &d, &cfg), &[]);
    assert_eq!(check(&sk, &d, &cfg, "on").unwrap().states, rows.len());
}

#[test]
fn symmetry_counts_presence_states_as_native_at_two_connections() {
    let sk = presence();
    let faults = [native::Fault::Lapse, native::Fault::Crash];
    for code in [
        "separate+loaded",
        "separate+guarded+rec",
        "atomic+versioned+hb",
    ] {
        let ncfg = native::Config {
            connections: 2,
            ..native_cfg(&faults, false, (false, false))
        };
        let nd = native::Design::parse(code).unwrap();
        let n = native::check(&nd, &ncfg, native::Prop::Converge);
        let cfg = RunConfig {
            params: vec![2],
            ..presence_cfg(&sk, &["lapse", "crash"], (false, false))
        };
        let f = check(&sk, &design(&sk, code), &cfg, "converge").unwrap();
        assert_eq!(f.states, n.states, "{code}");
        let (fv, nv) = (format!("{:?}", f.verdict), format!("{:?}", n.verdict));
        assert_eq!(fv, nv, "{code}");
    }
}

/// A run that ends as it starts would apply its `end` in the middle of `p[{set}] = v`, one
/// index before the other: positions would not be interchangeable. This one has a first
/// step at one index, the size `keel sketch check` looks at, and none at two.
#[test]
fn a_run_that_ends_as_it_starts_stops_the_check() {
    let sk = tiny(|v| {
        let steps = v["runs"][0]["steps"].as_array_mut().unwrap();
        steps.insert(0, json!({"end_if": "{c in i | c != self} != {}"}));
    });
    let d = sk.designs()[0].clone();
    assert!(check(&sk, &d, &tiny_cfg(&sk, 1), "on").is_ok());
    let e = check(&sk, &d, &tiny_cfg(&sk, 2), "on").unwrap_err();
    assert!(e.contains("run 'r' ends as it starts"), "{e}");
}

#[test]
fn symmetry_limit_does_not_overflow() {
    let sk = tiny(|v| {
        v["params"][0]["max"] = json!(8);
        for k in 0..9 {
            let more = json!({"name": format!("k{k}"), "size": "n", "symmetric": true,
                              "show": format!("k{k}_{{n}}")});
            v["index"].as_array_mut().unwrap().push(more);
        }
    });
    // 8! to the power 10 is a multiple of 2 to the power 64.
    let e = config(&sk, &[("n".into(), 8)], &[], &[], &[], &[], None).unwrap_err();
    assert!(e.contains("permutations"), "{e}");
}

// ---------------------------------------------------------------- check (Task 5)

fn native_cfg(faults: &[native::Fault], manual: bool, hyp: (bool, bool)) -> native::Config {
    native::Config {
        connections: 1,
        faults: faults.to_vec(),
        manual,
        heartbeat_before_close: hyp.0,
        heartbeat_write_before_close: hyp.1,
        ..native::Config::default()
    }
}

#[test]
fn check_is_native_check() {
    let sk = presence();
    let d = design(&sk, "separate+loaded");
    let nd = native::Design::parse("separate+loaded").unwrap();
    for (hname, before, write) in HYPS {
        let n = native::check(
            &nd,
            &native_cfg(&[], false, (before, write)),
            native::Prop::Converge,
        );
        let cfg = presence_cfg(&sk, &[], (before, write));
        let f = check(&sk, &d, &cfg, "converge").unwrap();
        assert_eq!(
            serde_json::to_value(f.verdict).unwrap(),
            serde_json::to_value(n.verdict).unwrap(),
            "{hname}"
        );
        assert_eq!(f.states, n.states, "{hname}");
        let (fx, nx) = (f.counterexample, n.counterexample);
        assert_eq!(fx.is_some(), nx.is_some(), "{hname}");
        if let (Some(fx), Some(nx)) = (fx, nx) {
            for (a, b) in [(&fx.prefix, &nx.prefix), (&fx.cycle, &nx.cycle)] {
                assert_eq!(a.len(), b.len(), "{hname}");
                for (x, y) in a.iter().zip(b.iter()) {
                    assert_eq!(
                        (&x.action, &x.state, &x.actor, x.kind.as_str()),
                        (&y.action, &y.state, &y.actor, y.kind),
                        "{hname}"
                    );
                }
            }
        }
    }
}

#[test]
fn json_has_the_native_keys() {
    let sk = presence();
    let d = design(&sk, "separate+loaded");
    let nd = native::Design::parse("separate+loaded").unwrap();
    let n = native::check(
        &nd,
        &native_cfg(&[], false, (false, false)),
        native::Prop::Converge,
    );
    let f = check(&sk, &d, &presence_cfg(&sk, &[], (false, false)), "converge").unwrap();
    let (n, f) = (
        serde_json::to_value(&n).unwrap(),
        serde_json::to_value(&f).unwrap(),
    );
    let keys = |v: &Value| {
        let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
        k.sort();
        k
    };
    assert_eq!(keys(&f), keys(&n));
    for k in [
        "design",
        "prop",
        "faults",
        "manual",
        "connections",
        "verdict",
        "states",
    ] {
        assert_eq!(f[k], n[k], "{k}");
    }
}

#[test]
fn text_is_the_native_text() {
    let sk = presence();
    // converge, no fault, neither hypothesis.
    let n = native::check(
        &native::Design::parse("separate+loaded").unwrap(),
        &native_cfg(&[], false, (false, false)),
        native::Prop::Converge,
    );
    let d = design(&sk, "separate+loaded");
    let f = check(&sk, &d, &presence_cfg(&sk, &[], (false, false)), "converge").unwrap();
    assert_eq!(render_check(&sk, &f), native::render_check(&n));
    // manual, with the user.
    let n = native::check(
        &native::Design::parse("atomic+loaded").unwrap(),
        &native_cfg(&[], true, (false, false)),
        native::Prop::Manual,
    );
    let d = design(&sk, "atomic+loaded");
    let cfg = config(
        &sk,
        &[("connections".into(), 1)],
        &[],
        &["manual".into()],
        &[],
        &[],
        None,
    )
    .unwrap();
    let f = check(&sk, &d, &cfg, "manual").unwrap();
    assert_eq!(render_check(&sk, &f), native::render_check(&n));
}

fn keel(args: &[&str]) -> (bool, String) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_keel"))
        .args(args)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), text)
}

#[test]
fn cli_runs_a_design() {
    let (ok, out) = keel(&[
        "sketch",
        PRESENCE,
        "--design",
        "separate+loaded",
        "--connections",
        "1",
    ]);
    assert!(ok, "{out}");
    assert!(
        out.contains("separate+loaded converge with faults none (1 connections,"),
        "{out}"
    );
    assert!(out.contains("FAILS"), "{out}");
    assert!(out.contains("Hypotheses:"), "{out}");
}

#[test]
fn cli_input_errors() {
    let base = ["sketch", PRESENCE, "--design", "separate+loaded"];
    for (extra, want) in [
        (&["--connections", "4"][..], "connections must be 1 to 3"),
        (&["--design", "bogus"][..], "unknown design 'bogus'"),
        (
            &["--faults", "nope"][..],
            "unknown fault 'nope': lapse, crash",
        ),
        (
            &[
                "--assume",
                "heartbeat_before_close",
                "--withdraw",
                "heartbeat_write_before_close",
            ][..],
            "the first implies the second",
        ),
    ] {
        let args: Vec<&str> = base.iter().chain(extra).copied().collect();
        let (ok, out) = keel(&args);
        assert!(!ok, "{extra:?}: {out}");
        assert!(out.contains(want), "{extra:?}: {out}");
    }
}

#[test]
fn budget_cut_is_inconclusive() {
    let (ok, out) = keel(&[
        "sketch",
        PRESENCE,
        "--design",
        "separate+loaded+rec",
        "--connections",
        "1",
        "--max-states",
        "5",
    ]);
    assert!(ok, "{out}");
    assert!(out.contains("inconclusive"), "{out}");
    assert!(!out.contains("holds"), "{out}");
}

// ---------------------------------------------------------------- the matrix

/// The presence matrix of the file and the native one, for the same hypothesis values.
fn matrices(
    sk: &Sketch,
    (before, write): (bool, bool),
    max: usize,
) -> (FileMatrix, native::Matrix) {
    let base = RunConfig {
        max_states: max,
        ..presence_cfg(sk, &[], (before, write))
    };
    let values = native::Values {
        heartbeat_write_before_close: write,
        heartbeat_before_close: before,
    };
    (matrix(sk, &base).unwrap(), native::matrix(1, values, max))
}

#[test]
fn matrix_is_native_at_one_connection() {
    let sk = presence();
    for (hname, before, write) in HYPS {
        let (f, n) = matrices(&sk, (before, write), 4_000_000);
        assert_eq!(f.checks.len(), 240, "{hname}");
        assert_eq!(render_matrix(&sk, &f), native::render_matrix(&n), "{hname}");
        let (f, n) = (serde_json::to_value(&f), serde_json::to_value(&n));
        assert!(f.unwrap() == n.unwrap(), "{hname}: the JSON differs");
    }
}

#[test]
fn matrix_cut_by_the_budget_counts_no_inconclusive_cell() {
    let sk = presence();
    let (f, n) = matrices(&sk, (false, false), 300);
    let text = render_matrix(&sk, &f);
    assert_eq!(text, native::render_matrix(&n));
    assert!(text.contains("inconclusive"), "{text}");
    for (faults, codes) in &f.minimal {
        for code in codes {
            let c = f
                .checks
                .iter()
                .find(|c| c.design == *code && c.faults == *faults && c.prop == "converge");
            assert_eq!(format!("{:?}", c.unwrap().verdict), "Holds", "{code}");
        }
    }
}

/// With equal verdicts, this makes the minimal designs equal at any size.
#[test]
fn designs_are_within_as_native() {
    let sk = presence();
    let nd = |d: &Design| native::Design::parse(&sk.code(d)).unwrap();
    for a in sk.designs() {
        for b in sk.designs() {
            let (x, y) = (sk.code(&a), sk.code(&b));
            assert_eq!(sk.within(&a, &b), nd(&a).within(&nd(&b)), "{x} {y}");
        }
    }
}

#[test]
fn matrix_without_scenarios_is_an_error() {
    let sk = tiny(|v| v["scenarios"] = json!([]));
    let e = matrix(&sk, &tiny_cfg(&sk, 1)).unwrap_err();
    assert!(e.contains("no scenario"), "{e}");
}

#[test]
fn matrix_names_the_scenarios_that_have_the_same_faults() {
    let sk = tiny(|v| {
        v["properties"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name": "off", "converge": "s == off"}));
        v["scenarios"] = json!([
            {"name": "on/none", "property": "on", "faults": []},
            {"name": "off/none", "property": "off", "faults": []},
            {"name": "off/stop", "property": "off", "faults": ["stop"]}
        ]);
    });
    let text = render_matrix(&sk, &matrix(&sk, &tiny_cfg(&sk, 1)).unwrap());
    assert!(text.contains("\n  none (on/none): "), "{text}");
    assert!(text.contains("\n  none (off/none): "), "{text}");
    assert!(text.contains("\n  stop: "), "{text}");
}

#[test]
fn matrix_names_a_design_without_a_code() {
    // Tiny's only hole is a flag: the design as built has an empty code.
    let sk = tiny(|v| v["properties"][0]["converge"] = json!("true"));
    let m = matrix(&sk, &tiny_cfg(&sk, 1)).unwrap();
    assert_eq!(m.minimal[0].1, [""]);
    let text = render_matrix(&sk, &m);
    assert!(text.contains("\n(as built)  "), "{text}");
    assert!(text.trim_end().contains(": (as built)\n"), "{text}");
    let c = check(&sk, &sk.designs()[0], &tiny_cfg(&sk, 1), "on").unwrap();
    assert!(
        render_check(&sk, &c).starts_with("(as built) on with"),
        "{text}"
    );
}

/// The output from the matrix's title on, without the hypotheses above it.
fn from_title(out: &str) -> &str {
    &out[out
        .find("Presence sketch,")
        .unwrap_or_else(|| panic!("{out}"))..]
}

/// Both hypotheses withdrawn: one way to run (`tests/sketch_ways.rs` has the others).
const WITHDRAWN: &[&str] = &[
    "--withdraw",
    "heartbeat_write_before_close",
    "--withdraw",
    "heartbeat_before_close",
];

#[test]
fn cli_runs_the_matrix() {
    let on = |what: &str| {
        let (ok, out) = keel(&[&["sketch", what, "--connections", "1"], WITHDRAWN].concat());
        assert!(ok, "{out}");
        out
    };
    let (f, n) = (on(PRESENCE), on("--presence"));
    assert!(
        f.starts_with(
            "Hypotheses:\n  heartbeat_write_before_close: withdrawn (chosen on the command line)\n"
        ),
        "{f}"
    );
    assert_eq!(from_title(&f), from_title(&n));
}

#[test]
fn cli_matrix_json() {
    let args = ["sketch", PRESENCE, "--connections", "1", "--json"];
    let (ok, out) = keel(&[&args[..], WITHDRAWN].concat());
    assert!(ok, "{out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v.as_array().unwrap().len(), 1);
    assert_eq!(v[0]["checks"].as_array().unwrap().len(), 240);
    assert_eq!(v[0]["minimal"].as_array().unwrap().len(), 4);
}

#[test]
fn cli_matrix_refuses_the_options_of_one_design() {
    for (extra, want) in [
        (
            &["--faults", "lapse"][..],
            "--faults runs one design: the matrix takes its faults from the file's scenarios",
        ),
        (
            &["--manual"][..],
            "--manual runs one design: the matrix takes its actors from the file's scenarios",
        ),
    ] {
        let args: Vec<&str> = ["sketch", PRESENCE].iter().chain(extra).copied().collect();
        let (ok, out) = keel(&args);
        assert!(!ok, "{extra:?}: {out}");
        assert!(out.contains(want), "{extra:?}: {out}");
    }
}
