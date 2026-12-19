//! The presence file, run by the interpreter, equals the native presence sketch at one
//! connection: same verdicts, same state counts, same counterexamples step by step.
//!
//! The successor order has no test of its own (native `successors` is private): equal
//! counterexamples pin it, because a counterexample is the first wrong state in BFS order
//! and BFS order follows the successor order.

use keel::sketch_file::load;
use keel::sketch_interp::{self as file, check, config};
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

/// What differs between the file's check and the native one, if anything.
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
    match (&f.counterexample, &n.counterexample) {
        (None, None) => None,
        (Some(fx), Some(nx)) => steps_differ(&fx.prefix, &nx.prefix)
            .map(|e| format!("prefix, {e}"))
            .or_else(|| steps_differ(&fx.cycle, &nx.cycle).map(|e| format!("cycle, {e}"))),
        (a, b) => Some(format!(
            "counterexample {} against native {}",
            a.is_some(),
            b.is_some()
        )),
    }
}

#[test]
fn presence_file_equals_native_at_one_connection() {
    let sk = load(PRESENCE).unwrap_or_else(|e| panic!("{PRESENCE}: {e:?}"));
    let mut checks = 0;
    let mut wrong = Vec::new();
    for d in sk.designs() {
        let code = sk.code(&d);
        let nd = native::Design::parse(&code).unwrap_or_else(|| panic!("native {code}"));
        for (hname, before, write) in HYPS {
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
            for (faults, manual) in scenarios {
                let names: Vec<String> = faults.iter().map(|f| f.name().to_string()).collect();
                let flags: Vec<String> = if manual {
                    vec!["manual".into()]
                } else {
                    vec![]
                };
                let cfg = config(
                    &sk,
                    &[("connections".into(), 1)],
                    &names,
                    &flags,
                    &assume,
                    &withdraw,
                    None,
                )
                .unwrap();
                let ncfg = native::Config {
                    connections: 1,
                    faults: faults.clone(),
                    manual,
                    heartbeat_before_close: before,
                    heartbeat_write_before_close: write,
                    ..native::Config::default()
                };
                let (prop, nprop) = if manual {
                    ("manual", native::Prop::Manual)
                } else {
                    ("converge", native::Prop::Converge)
                };
                let f = check(&sk, &d, &cfg, prop)
                    .unwrap_or_else(|e| panic!("{code} {prop} {names:?} {hname}: {e}"));
                let n = native::check(&nd, &ncfg, nprop);
                checks += 1;
                if let Some(e) = differs(&f, &n) {
                    wrong.push(format!(
                        "{code} {prop} faults {names:?}, hypotheses {hname}: {e}"
                    ));
                }
            }
        }
    }
    assert_eq!(checks, 720);
    assert!(
        wrong.is_empty(),
        "{} of {checks} checks differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
