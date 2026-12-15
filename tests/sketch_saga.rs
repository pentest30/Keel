//! Sketch synthesis, saga variant: a creation calls two external systems, L then P, then
//! commits locally. The verdicts and searches below are the experiment's results, kept as
//! regression tests.

use keel::sketch_saga::{
    Config, Design, FAULTS, Fault, L, P, Prop, check, deletions, search, space,
};

fn without(faults: &[Fault]) -> Vec<Fault> {
    FAULTS
        .iter()
        .copied()
        .filter(|f| !faults.contains(f))
        .collect()
}

fn designs(cfg: &Config) -> Vec<String> {
    search(cfg)
        .solutions
        .iter()
        .map(|s| s.design.clone())
        .collect()
}

const CURRENT: &str =
    "attempt: call(L); call(P); tx(B) | catch: comp(P); comp(L) | give-up: tx(Failed)";
const KEYS_RECONCILE: &str =
    "attempt: call(L,key); call(P,key); tx(B) | catch: - | give-up: tx(Failed) | reconcile(L,P)";
const KEYS_OWED_AT_GIVE_UP: &str = "attempt: call(L,key); call(P,key); tx(B) | catch: - | give-up: tx(S:owe comp(P), comp(L)); tx(Failed)";
const KEYS_OWED_IN_CATCH: &str = "attempt: call(L,key); call(P,key); tx(B) | catch: tx(S:owe comp(P), comp(L)) | give-up: tx(Failed)";

#[test]
fn the_sketch_has_every_combination_of_the_holes() {
    let cfg = Config::default();
    assert_eq!(space(&cfg).len(), 608);
    assert_eq!(
        space(&Config {
            keys: false,
            ..Config::default()
        })
        .len(),
        152
    );
    let current = Design::current([false, false]);
    assert_eq!(current.code(), CURRENT);
    assert_eq!(current.size(), 6);
}

#[test]
fn every_design_has_an_acyclic_state_graph_under_every_reading() {
    // `check` asserts it: liveness is checked where runs end, which needs every run to end.
    for count_in_catch in [false, true] {
        for comp_by_id in [false, true] {
            // With three attempts, the searches of the bounds test check it too.
            let cfg = Config {
                count_in_catch,
                comp_by_id,
                ..Config::default()
            };
            for d in space(&cfg) {
                check(&d, &cfg);
            }
        }
    }
}

#[test]
fn without_keys_the_current_design_breaks_no_orphan_and_at_most_once() {
    let cfg = Config::default();
    for key in [[false, false], [true, false], [false, true]] {
        let r = check(&Design::current(key), &cfg);
        let broken = r.broken();
        assert!(broken.contains(&Prop::NoOrphan), "{key:?}: {broken:?}");
        assert!(broken.contains(&Prop::AtMostOnce), "{key:?}: {broken:?}");
    }
    // A lost reply alone is enough: no crash, no failed deletion.
    let lost = Config {
        faults: vec![Fault::LostReply],
        ..Config::default()
    };
    let r = check(&Design::current([false, false]), &lost);
    assert!(r.broken().contains(&Prop::NoOrphan));
}

#[test]
fn with_both_keys_the_current_design_still_breaks_no_orphan() {
    let r = check(&Design::current([true, true]), &Config::default());
    assert_eq!(r.broken(), vec![Prop::NoOrphan, Prop::NoLoss]);
    // A failed compensation on the last attempt does it, without any crash.
    let comp = Config {
        faults: without(&[Fault::Crash]),
        ..Config::default()
    };
    let r = check(&Design::current([true, true]), &comp);
    let v = r.verdict(Prop::NoOrphan).unwrap();
    assert!(!v.holds);
    assert!(v.trace.iter().any(|t| t.contains("FAILS")), "{:?}", v.trace);
    // Counting the attempt in the catch does not help there.
    assert!(
        !check(
            &Design::current([true, true]),
            &Config {
                count_in_catch: true,
                ..comp
            }
        )
        .valid()
    );
}

#[test]
fn with_keys_and_compensations_that_never_fail_a_crash_on_the_last_attempt_leaves_an_orphan() {
    let d = Design::current([true, true]);
    let cfg = Config {
        faults: without(&[Fault::DeleteFails]),
        ..Config::default()
    };
    let r = check(&d, &cfg);
    let v = r.verdict(Prop::NoOrphan).unwrap();
    assert!(!v.holds);
    assert!(v.trace.iter().any(|t| t.contains("CRASH")), "{:?}", v.trace);
    // Holds when a crashed attempt is not counted, or when the service never crashes.
    assert!(
        check(
            &d,
            &Config {
                count_in_catch: true,
                ..cfg.clone()
            }
        )
        .valid()
    );
    assert!(
        check(
            &d,
            &Config {
                faults: vec![Fault::Refusal, Fault::LostReply],
                ..cfg.clone()
            }
        )
        .valid()
    );
    // But not if the catch deletes only what it holds an id for: a lost reply on the last
    // attempt leaves the resource.
    let by_id = check(
        &d,
        &Config {
            count_in_catch: true,
            comp_by_id: true,
            ..cfg
        },
    );
    let v = by_id.verdict(Prop::NoOrphan).unwrap();
    assert!(!v.holds);
    assert!(v.trace.iter().any(|t| t.contains("LOST")), "{:?}", v.trace);
}

#[test]
fn the_minimal_designs_are_keys_with_a_reconciliation_or_a_compensation_owed_at_give_up() {
    let r = search(&Config::default());
    let found: Vec<&str> = r.solutions.iter().map(|s| s.design.as_str()).collect();
    assert_eq!(found, vec![KEYS_RECONCILE, KEYS_OWED_AT_GIVE_UP]);
    let needs = |k: usize| -> Vec<(String, Prop)> {
        r.solutions[k]
            .needs
            .iter()
            .map(|n| (n.without.clone(), n.breaks[0]))
            .collect()
    };
    let reconcile = needs(0);
    assert!(reconcile.contains(&("the key on call(L)".to_string(), Prop::AtMostOnce)));
    assert!(reconcile.contains(&("the reconciliation".to_string(), Prop::NoOrphan)));
    // Without a key, the reconciliation still cleans up: only the duplicate remains.
    let without_key = &r.solutions[0].needs[0];
    assert_eq!(without_key.breaks, vec![Prop::AtMostOnce]);
    let owed = needs(1);
    assert!(owed.contains(&("the key on call(P)".to_string(), Prop::NoOrphan)));
    assert!(r.solutions[1].needs[1].breaks.contains(&Prop::AtMostOnce));
    assert!(owed.contains(&(
        "the owed record (compensations tried once)".to_string(),
        Prop::NoOrphan
    )));
    assert!(owed.contains(&("comp(L)".to_string(), Prop::NoOrphan)));
}

#[test]
fn when_a_crashed_attempt_is_not_counted_the_catch_may_record_the_compensation() {
    let found = designs(&Config {
        count_in_catch: true,
        ..Config::default()
    });
    assert_eq!(
        found,
        vec![KEYS_RECONCILE, KEYS_OWED_AT_GIVE_UP, KEYS_OWED_IN_CATCH]
    );
}

#[test]
fn when_a_compensation_cannot_find_a_resource_by_its_key_only_the_reconciliation_holds() {
    for count_in_catch in [false, true] {
        let found = designs(&Config {
            comp_by_id: true,
            count_in_catch,
            ..Config::default()
        });
        assert_eq!(
            found,
            vec![KEYS_RECONCILE],
            "count_in_catch {count_in_catch}"
        );
    }
}

#[test]
fn without_keys_nothing_holds_at_most_once_and_no_orphan_needs_the_reconciliation() {
    let no_keys = Config {
        keys: false,
        ..Config::default()
    };
    assert!(designs(&no_keys).is_empty());
    let r = search(&Config {
        props: vec![Prop::NoOrphan, Prop::NoLoss],
        ..no_keys.clone()
    });
    assert!(!r.solutions.is_empty());
    for s in &r.solutions {
        assert!(s.design.contains("reconcile"), "{}", s.design);
    }
    // Without crashes and lost replies, every resource's id is known: a compensation
    // suffices, and the reconciliation is no longer needed.
    let r = search(&Config {
        props: vec![Prop::NoOrphan, Prop::NoLoss],
        faults: vec![Fault::Refusal, Fault::DeleteFails],
        ..no_keys
    });
    assert!(r.solutions.iter().any(|s| !s.design.contains("reconcile")));
}

#[test]
fn every_removal_from_a_solution_breaks_a_property() {
    let cfg = Config::default();
    for s in search(&cfg).solutions {
        assert_eq!(s.needs.len(), {
            let d = space(&cfg)
                .into_iter()
                .find(|d| d.code() == s.design)
                .unwrap();
            deletions(&d).len()
        });
        for n in &s.needs {
            assert!(!n.breaks.is_empty(), "{} without {}", s.design, n.without);
        }
    }
}

#[test]
fn the_minimal_designs_do_not_depend_on_the_bounds() {
    for cfg in [
        Config {
            budget: 1,
            ..Config::default()
        },
        Config {
            attempts: 3,
            ..Config::default()
        },
    ] {
        assert_eq!(
            designs(&cfg),
            vec![KEYS_RECONCILE, KEYS_OWED_AT_GIVE_UP],
            "{} attempts, budget {}",
            cfg.attempts,
            cfg.budget
        );
    }
}

#[test]
fn with_one_failure_per_fault_a_deletion_tried_twice_passes_for_a_retried_one() {
    // A budget artefact, and why the default budget is two: with one failed deletion, a
    // compensation run in the catch and again at give-up always succeeds once.
    let twice = Design {
        key: [true, true],
        comp: [true, true],
        in_catch: true,
        at_give_up: true,
        ..Design::default()
    };
    let one = Config {
        budget: 1,
        count_in_catch: true,
        ..Config::default()
    };
    assert!(check(&twice, &one).valid());
    assert!(!check(&twice, &Config { budget: 2, ..one }).valid());
}

#[test]
fn the_smallest_fault_sets_that_break_the_current_design() {
    let r = search(&Config::default());
    let sets = |k: usize| -> Vec<Vec<Fault>> {
        r.current[k]
            .causes
            .iter()
            .map(|c| c.faults.clone())
            .collect()
    };
    use Fault::*;
    // No key: a crash, or a lost reply, alone; or a refused call whose compensation fails.
    assert_eq!(
        sets(0),
        vec![vec![Crash], vec![LostReply], vec![Refusal, DeleteFails]]
    );
    // Keys on L and P: the lost reply no longer breaks it alone.
    assert_eq!(
        r.current[3].check.design,
        Design::current([true, true]).code()
    );
    assert_eq!(
        sets(3),
        vec![
            vec![Crash],
            vec![Refusal, DeleteFails],
            vec![LostReply, DeleteFails]
        ]
    );
    // Without a key, a compensation that fails on the first attempt is enough: the retry
    // creates another L, and the first is forgotten.
    let refusal = &r.current[0].causes[2];
    let first_fail = refusal
        .trace
        .iter()
        .position(|t| t.contains("FAILS"))
        .unwrap();
    let second_start = refusal
        .trace
        .iter()
        .position(|t| t.contains("starts attempt 2"))
        .unwrap();
    assert!(first_fail < second_start, "{:?}", refusal.trace);
    assert!(refusal.end.contains("Complete"), "{}", refusal.end);
}

#[test]
fn the_ids_and_names_of_the_systems_are_stable() {
    assert_eq!((L, P), (0, 1));
    let d = Design {
        key: [true, false],
        ..Design::current([false, false])
    };
    assert!(d.code().starts_with("attempt: call(L,key); call(P);"));
}

#[test]
fn a_compensation_recorded_by_the_catch_falls_when_a_crashed_attempt_is_counted() {
    let d = Design {
        key: [true, true],
        comp: [true, true],
        in_catch: true,
        persisted: true,
        ..Design::default()
    };
    assert_eq!(d.code(), KEYS_OWED_IN_CATCH);
    let r = check(&d, &Config::default());
    let v = r.verdict(Prop::NoOrphan).unwrap();
    assert!(!v.holds);
    assert!(v.trace.iter().any(|t| t.contains("CRASH")), "{:?}", v.trace);
    assert!(
        check(
            &d,
            &Config {
                count_in_catch: true,
                ..Config::default()
            }
        )
        .valid()
    );
}

#[test]
fn the_minimal_designs_also_create_each_resource_once() {
    let strict = Config {
        props: vec![
            Prop::NoOrphan,
            Prop::NoLoss,
            Prop::AtMostOnce,
            Prop::CreatedOnce,
        ],
        ..Config::default()
    };
    assert_eq!(designs(&strict), vec![KEYS_RECONCILE, KEYS_OWED_AT_GIVE_UP]);
    // The current design with keys deletes, then creates again: a refusal is enough.
    let r = check(
        &Design::current([true, true]),
        &Config {
            faults: vec![Fault::Refusal],
            ..strict.clone()
        },
    );
    assert_eq!(r.broken(), vec![Prop::CreatedOnce]);
    // So does the catch that records its compensation, which no longer is minimal.
    let found = designs(&Config {
        count_in_catch: true,
        ..strict
    });
    assert!(
        !found.contains(&KEYS_OWED_IN_CATCH.to_string()),
        "{found:?}"
    );
}
