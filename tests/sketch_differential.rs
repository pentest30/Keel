//! The presence file, run by the interpreter, equals the native presence sketch: same
//! verdicts, same state counts and same length of counterexamples at 1 and 2 connections,
//! and at 1 connection the same counterexamples step by step.
//!
//! The successor order has no test of its own (native `successors` is private): equal
//! counterexamples pin it, because a counterexample is the first wrong state in BFS order
//! and BFS order follows the successor order.

use keel::sketch_file::load;
use keel::sketch_interp::{self as file, check, config, instance};
use keel::sketch_presence as native;

const PRESENCE: &str = "docs/sketches/presence.sketch.json";

/// The three effective hypothesis values: neither, the write only, both.
const HYPS: [(&str, bool, bool); 3] = [
    ("neither", false, false),
    ("write", false, true),
    ("both", true, true),
];

fn steps_differ(f: &[file::Step], n: &[native::Step]) -> Option<String> {
    if f.len() != n.len() {
        return Some(format!("{} steps against {} native", f.len(), n.len()));
    }
    for (k, (x, y)) in f.iter().zip(n).enumerate() {
        let fx = (&x.action, &x.state, &x.actor, x.kind.as_str());
        let ny = (&y.action, &y.state, &y.actor, y.kind);
        if fx != ny {
            return Some(format!("step {k}: {fx:?} against native {ny:?}"));
        }
    }
    None
}

/// What must be equal at any size: the verdict, the number of states, the length of the
/// prefix, and whether a cycle is left.
fn differs(f: &file::FileCheck, n: &native::Check) -> Option<String> {
    let (fv, nv) = (
        serde_json::to_value(f.verdict).unwrap(),
        serde_json::to_value(n.verdict).unwrap(),
    );
    if fv != nv {
        return Some(format!("verdict {fv} against native {nv}"));
    }
    if f.states != n.states {
        return Some(format!("{} states against native {}", f.states, n.states));
    }
    let shape = |x: Option<(usize, usize)>| x.map(|(prefix, cycle)| (prefix, cycle > 0));
    let fx = f.counterexample.as_ref();
    let nx = n.counterexample.as_ref();
    let fx = shape(fx.map(|c| (c.prefix.len(), c.cycle.len())));
    let nx = shape(nx.map(|c| (c.prefix.len(), c.cycle.len())));
    (fx != nx).then(|| format!("counterexample (prefix, cycle) {fx:?} against native {nx:?}"))
}

/// What differs in the steps of two counterexamples: every field of every step.
fn trace_differs(f: &file::FileCheck, n: &native::Check) -> Option<String> {
    let (fx, nx) = (f.counterexample.as_ref()?, n.counterexample.as_ref()?);
    steps_differ(&fx.prefix, &nx.prefix)
        .map(|e| format!("prefix, {e}"))
        .or_else(|| steps_differ(&fx.cycle, &nx.cycle).map(|e| format!("cycle, {e}")))
}

/// How the steps of two counterexamples differ by their keys: `None` when they are the same
/// in the same order.
fn keys_differ(f: &file::FileCheck, n: &native::Check) -> Option<&'static str> {
    let (fx, nx) = (f.counterexample.as_ref()?, n.counterexample.as_ref()?);
    let file_keys = |x: &[file::Step]| x.iter().map(|s| s.kind.clone()).collect::<Vec<_>>();
    let native_keys = |x: &[native::Step]| x.iter().map(|s| s.kind.to_string()).collect();
    let mut a = file_keys(&fx.prefix);
    let mut b: Vec<String> = native_keys(&nx.prefix);
    let cycles: Vec<String> = native_keys(&nx.cycle);
    if file_keys(&fx.cycle) != cycles {
        return Some("another cycle");
    }
    if a == b {
        return None;
    }
    a.sort();
    b.sort();
    let same_end = fx.prefix.last().map(|s| &s.state) == nx.prefix.last().map(|s| &s.state);
    if a == b && same_end {
        Some(OTHER_ORDER)
    } else {
        Some("other steps")
    }
}

/// Why the native counterexample is not a path of the file, if it is not: each native step
/// must be a step of the file with the same label, key, actor and state after it.
fn not_a_path(inst: &file::Instance, n: &native::Check) -> Option<String> {
    let cx = n.counterexample.as_ref()?;
    let mut state = inst.concrete_initial().unwrap();
    for (k, step) in cx.prefix.iter().chain(&cx.cycle).enumerate() {
        let succs = inst.successors(&state).unwrap();
        let next = succs.into_iter().find(|x| {
            x.label == step.action
                && x.key == step.kind
                && x.actor == step.actor
                && inst.describe(&x.next).unwrap() == step.state
        });
        match next {
            Some(x) => state = x.next,
            None => {
                return Some(format!(
                    "native step {k} is not in the file: {}",
                    step.action
                ));
            }
        }
    }
    None
}

/// Runs the file and the native sketch on every scenario of the designs whose rank is
/// `part` modulo `parts`, and gives each pair to `see` with the name of the check. Every
/// native counterexample must be a path of the file.
fn compare(
    connections: usize,
    (hname, before, write): (&str, bool, bool),
    (part, parts): (usize, usize),
    mut see: impl FnMut(String, &file::FileCheck, &native::Check),
) {
    let sk = load(PRESENCE).unwrap_or_else(|e| panic!("{PRESENCE}: {e:?}"));
    let (assume, withdraw): (Vec<String>, Vec<String>) = match (before, write) {
        (true, _) => (vec!["heartbeat_before_close".into()], vec![]),
        (false, true) => (
            vec!["heartbeat_write_before_close".into()],
            vec!["heartbeat_before_close".into()],
        ),
        (false, false) => (vec![], vec![]),
    };
    // converge under each fault set, then manual with the user and no fault.
    let mut scenarios: Vec<(Vec<native::Fault>, bool)> = native::fault_sets()
        .into_iter()
        .map(|f| (f, false))
        .collect();
    scenarios.push((vec![], true));
    for d in sk.designs().iter().skip(part).step_by(parts) {
        let code = sk.code(d);
        let nd = native::Design::parse(&code).unwrap_or_else(|| panic!("native {code}"));
        for (faults, manual) in &scenarios {
            let names: Vec<String> = faults.iter().map(|f| f.name().to_string()).collect();
            let flags: Vec<String> = manual.then(|| "manual".into()).into_iter().collect();
            let cfg = config(
                &sk,
                &[("connections".into(), connections)],
                &names,
                &flags,
                &assume,
                &withdraw,
                None,
            )
            .unwrap();
            let ncfg = native::Config {
                connections,
                faults: faults.clone(),
                manual: *manual,
                heartbeat_before_close: before,
                heartbeat_write_before_close: write,
                ..native::Config::default()
            };
            let (prop, nprop) = if *manual {
                ("manual", native::Prop::Manual)
            } else {
                ("converge", native::Prop::Converge)
            };
            let what = format!("{code} {prop} [{}] {hname}", names.join("+"));
            let f = check(&sk, d, &cfg, prop).unwrap_or_else(|e| panic!("{what}: {e}"));
            let n = native::check(&nd, &ncfg, nprop);
            if let Some(e) = not_a_path(&instance(&sk, d, &cfg), &n) {
                panic!("{what}: {e}");
            }
            see(what, &f, &n);
        }
    }
}

#[test]
fn presence_file_equals_native_at_one_connection() {
    let mut checks = 0;
    let mut wrong = Vec::new();
    for hyp in HYPS {
        compare(1, hyp, (0, 1), |what, f, n| {
            checks += 1;
            if let Some(e) = differs(f, n).or_else(|| trace_differs(f, n)) {
                wrong.push(format!("{what}: {e}"));
            }
        });
    }
    assert_eq!(checks, 720);
    assert!(
        wrong.is_empty(),
        "{} of {checks} checks differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

const OTHER_ORDER: &str = "the same steps in another order, to the same state";

/// The checks at 2 connections whose prefix has the native steps in another order: design,
/// faults, hypothesis values. Two runs that do not depend on each other interleave
/// otherwise. The file keeps the least state in the order of its bytes, native the least in
/// the order of its fields, so breadth-first order meets another state of the same depth
/// first.
const OTHER_ORDERS: &[(&str, &[&str], &[&str])] = &[
    ("atomic+loaded", &["", "lapse"], ALL),
    ("atomic+loaded+tomb", &["", "lapse"], ALL),
    ("atomic+versioned", &["lapse"], ALL),
    ("atomic+versioned+tomb", &["lapse"], ALL),
    ("separate+loaded", &["", "lapse"], &["write", "both"]),
    ("separate+loaded+excl", &["", "lapse"], ALL),
    ("separate+loaded+tomb", &["", "lapse"], ALL),
];
const ALL: &[&str] = &["neither", "write", "both"];

/// At 2 connections: the verdicts, the state counts, the lengths of the prefixes and the
/// cycles are the native ones. So are the step keys, except their order in the checks of
/// `OTHER_ORDERS`. The minimal designs follow from equal verdicts
/// (`designs_are_within_as_native`).
fn equal_at_two_connections(hyp: (&str, bool, bool), part: usize) {
    let listed: Vec<String> = OTHER_ORDERS
        .iter()
        .flat_map(|(code, faults, hyps)| {
            let of = |f: &&str| {
                hyps.iter()
                    .map(|h| format!("{code} converge [{f}] {h}"))
                    .collect::<Vec<_>>()
            };
            faults.iter().flat_map(of).collect::<Vec<_>>()
        })
        .collect();
    let mut checks = 0;
    let mut wrong = Vec::new();
    compare(2, hyp, (part, PARTS), |what, f, n| {
        checks += 1;
        if let Some(e) = differs(f, n) {
            wrong.push(format!("{what}: {e}"));
            return;
        }
        let want = listed.contains(&what).then_some(OTHER_ORDER);
        let got = keys_differ(f, n);
        if got != want {
            wrong.push(format!("{what}: {got:?}, OTHER_ORDERS says {want:?}"));
        }
    });
    assert_eq!(checks, 240 / PARTS);
    assert!(
        wrong.is_empty(),
        "checks that differ:\n{}",
        wrong.join("\n")
    );
}

const PARTS: usize = 4;

#[test]
fn presence_file_equals_native_at_two_connections_part_0() {
    equal_at_two_connections(HYPS[1], 0);
}

#[test]
fn presence_file_equals_native_at_two_connections_part_1() {
    equal_at_two_connections(HYPS[1], 1);
}

#[test]
fn presence_file_equals_native_at_two_connections_part_2() {
    equal_at_two_connections(HYPS[1], 2);
}

#[test]
fn presence_file_equals_native_at_two_connections_part_3() {
    equal_at_two_connections(HYPS[1], 3);
}

/// The two other hypothesis values: too long for the CI, run with `--ignored`.
#[test]
#[ignore = "minutes of CPU: run locally with --ignored"]
fn presence_file_equals_native_at_two_connections_other_values() {
    let failed: Vec<String> = std::thread::scope(|s| {
        let runs: Vec<_> = [HYPS[0], HYPS[2]]
            .into_iter()
            .flat_map(|h| (0..PARTS).map(move |p| (h, p)))
            .map(|(h, p)| (h.0, p, s.spawn(move || equal_at_two_connections(h, p))))
            .collect();
        runs.into_iter()
            .filter_map(|(h, p, r)| r.join().is_err().then(|| format!("{h} part {p}")))
            .collect()
    });
    assert!(failed.is_empty(), "{failed:?}: see the panics above");
}
