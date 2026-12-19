//! Sketch synthesis, saga variant: a creation calls two external systems, L then P, then
//! commits locally. The verdicts and searches below are the experiment's results, kept as
//! regression tests.

use keel::sketch_saga::{
    Config, Create, Design, FAULTS, Fault, Guard, L, P, PROPS, Prop, causes, check, deletions,
    references, repair, search, space,
};

fn designs(cfg: &Config) -> Vec<String> {
    search(cfg)
        .solutions
        .iter()
        .map(|s| s.design.clone())
        .collect()
}

fn faults(fs: &[Fault]) -> Config {
    Config {
        faults: fs.to_vec(),
        ..Config::default()
    }
}

fn counted_in_catch() -> Config {
    Config {
        count_in_catch: true,
        ..Config::default()
    }
}

fn cause_sets(d: &Design, cfg: &Config) -> Vec<Vec<Fault>> {
    causes(d, cfg).into_iter().map(|c| c.faults).collect()
}

const DESCRIBED: &str =
    "attempt: call(L); call(P); tx(B) | catch: comp(P); comp(L) | give-up: tx(Failed)";
const AS_BUILT: &str = "attempt: call(L,replace,find); call(P,find); tx(B) | catch: comp(P) if called; comp(L) if held | give-up: tx(Failed)";
const RECONCILE: &str = "attempt: call(L,or-return,find); call(P,or-return,find); tx(B) | catch: - | give-up: tx(Failed) | reconcile(L,P)";
const OWED_AT_GIVE_UP: &str = "attempt: call(L,or-return,find); call(P,or-return,find); tx(B) | catch: - | give-up: tx(S:owe comp(P), comp(L)); tx(Failed)";
const OWED_IN_CATCH: &str = "attempt: call(L,or-return,find); call(P,or-return,find); tx(B) | catch: tx(S:owe comp(P), comp(L)) | give-up: tx(Failed)";

/// The four ways to make both calls idempotent, in the search's order.
fn idempotent() -> Vec<[Create; 2]> {
    let k = [Create::OrReturn, Create::Replace];
    k.iter()
        .flat_map(|&l| k.iter().map(move |&p| [l, p]))
        .collect()
}

fn keyed(create: [Create; 2], d: Design) -> Design {
    Design {
        create,
        find: [true, true],
        ..d
    }
}

fn reconcile(create: [Create; 2]) -> Design {
    keyed(
        create,
        Design {
            reconcile: true,
            ..Design::default()
        },
    )
}

fn owed(create: [Create; 2], in_catch: bool) -> Design {
    keyed(
        create,
        Design {
            comp: [true, true],
            in_catch,
            at_give_up: !in_catch,
            persisted: true,
            ..Design::default()
        },
    )
}

#[test]
fn the_sketch_has_every_combination_of_the_holes() {
    // Per system: 3 ways to create x find or not; then records, compensations, reconcile.
    assert_eq!(space(&Config::default()).len(), 6 * 6 * 4 * 19 * 2);
    assert_eq!(
        space(&Config {
            keys: false,
            ..Config::default()
        })
        .len(),
        4 * 19 * 2
    );
    assert_eq!(Design::described().code(), DESCRIBED);
    assert_eq!(Design::described().size(), 6);
    assert_eq!(Design::real().code(), AS_BUILT);
    // replace at L, find at L and P, two compensations, in the catch: the guards are
    // conditions, not operations.
    assert_eq!(Design::real().size(), 9);
    assert_eq!(reconcile([Create::OrReturn; 2]).code(), RECONCILE);
    assert_eq!(owed([Create::OrReturn; 2], false).code(), OWED_AT_GIVE_UP);
    assert_eq!(owed([Create::OrReturn; 2], true).code(), OWED_IN_CATCH);
}

#[test]
fn every_run_ends_or_loops_on_a_deletion_that_never_succeeds() {
    // `check` asserts that the only cycles are final self-loops: liveness is checked where
    // runs end or loop. Every design, under each reading, with every fault; one of each
    // where the state spaces are largest.
    let all = Config {
        faults: FAULTS.to_vec(),
        ..Config::default()
    };
    for (count_in_catch, delete_always, budget) in [
        (false, false, 2),
        (false, true, 2),
        (true, false, 1),
        (true, true, 1),
    ] {
        let cfg = Config {
            count_in_catch,
            delete_always,
            budget,
            ..all.clone()
        };
        for d in space(&cfg) {
            check(&d, &cfg);
        }
        for d in [Design::real(), Design::described()] {
            check(&d, &cfg);
        }
    }
}

#[test]
fn the_described_design_breaks_no_orphan_without_keys_and_with_them() {
    let cfg = Config::default();
    let r = check(&Design::described(), &cfg);
    assert_eq!(
        r.broken(),
        vec![Prop::NoOrphan, Prop::NoLoss, Prop::AtMostOnce]
    );
    assert_eq!(
        cause_sets(&Design::described(), &cfg),
        vec![
            vec![Fault::Crash],
            vec![Fault::LostReply],
            vec![Fault::Refusal, Fault::DeleteFails]
        ]
    );
    // Idempotent calls found by key: a lost reply alone no longer does it, a failed
    // compensation on the last attempt still does.
    let k = Design::described_keyed();
    assert_eq!(check(&k, &cfg).broken(), vec![Prop::NoOrphan, Prop::NoLoss]);
    assert_eq!(
        cause_sets(&k, &cfg),
        vec![
            vec![Fault::Crash],
            vec![Fault::Refusal, Fault::DeleteFails],
            vec![Fault::LostReply, Fault::DeleteFails]
        ]
    );
}

#[test]
fn the_described_design_with_keys_holds_only_if_a_crashed_attempt_is_not_counted() {
    let no_delete = faults(&[Fault::Crash, Fault::Refusal, Fault::LostReply]);
    let k = Design::described_keyed();
    let r = check(&k, &no_delete);
    let v = r.verdict(Prop::NoOrphan).unwrap();
    assert!(!v.holds);
    assert!(v.trace.iter().any(|t| t.contains("CRASH")), "{v:?}");
    let in_catch = Config {
        count_in_catch: true,
        ..no_delete.clone()
    };
    assert!(check(&k, &in_catch).valid());
    assert!(check(&k, &faults(&[Fault::Refusal, Fault::LostReply])).valid());
    // Without find, the catch deletes only by the id it holds: a reply lost on the last
    // attempt leaves the resource.
    let by_id = Design {
        find: [false, false],
        ..k
    };
    let r = check(&by_id, &in_catch);
    let v = r.verdict(Prop::NoOrphan).unwrap();
    assert!(!v.holds);
    assert!(v.trace.iter().any(|t| t.contains("LOST")), "{v:?}");
}

#[test]
fn the_minimal_designs_are_a_reconciliation_or_a_compensation_owed_at_give_up() {
    let r = search(&Config::default());
    let expected: Vec<String> = idempotent()
        .into_iter()
        .map(|c| reconcile(c).code())
        .chain(idempotent().into_iter().map(|c| owed(c, false).code()))
        .collect();
    let got: Vec<String> = r.solutions.iter().map(|s| s.design.clone()).collect();
    assert_eq!(got, expected);
    assert_eq!(r.solutions[0].size, 8);
    assert_eq!(r.solutions[4].size, 11);
    // The reconciliation: without an idempotent creation only at-most-once breaks (it
    // cleans the duplicate up later); without find or the reconciliation, no-orphan.
    let needs = &r.solutions[0].needs;
    let breaks = |w: &str| {
        needs
            .iter()
            .find(|n| n.without == w)
            .unwrap_or_else(|| panic!("no need {w}: {needs:?}"))
            .breaks
            .clone()
    };
    assert_eq!(
        breaks("create-or-return on call(L)"),
        vec![Prop::AtMostOnce]
    );
    assert_eq!(
        breaks("find by key at L"),
        vec![Prop::NoOrphan, Prop::NoLoss]
    );
    assert_eq!(
        breaks("the reconciliation"),
        vec![Prop::NoOrphan, Prop::NoLoss]
    );
    // Every removal from every solution breaks something.
    for s in &r.solutions {
        for n in &s.needs {
            assert!(!n.breaks.is_empty(), "{}: {}", s.design, n.without);
        }
    }
}

#[test]
fn the_minimal_designs_do_not_depend_on_the_bounds() {
    let base = designs(&Config::default());
    assert_eq!(
        designs(&Config {
            budget: 1,
            ..Config::default()
        }),
        base
    );
    assert_eq!(
        designs(&Config {
            attempts: 3,
            ..Config::default()
        }),
        base
    );
}

#[test]
fn when_a_crashed_attempt_is_not_counted_the_catch_may_record_what_it_owes() {
    let got = designs(&counted_in_catch());
    assert_eq!(got.len(), 12);
    assert!(got.contains(&OWED_IN_CATCH.to_string()));
    // A crash counted when the attempt starts: the catch-recorded compensation falls.
    let d = owed([Create::OrReturn; 2], true);
    assert!(check(&d, &counted_in_catch()).valid());
    let r = check(&d, &Config::default());
    assert!(!r.valid());
    assert!(
        r.first_failure()
            .unwrap()
            .trace
            .iter()
            .any(|t| t.contains("CRASH"))
    );
}

#[test]
fn for_cleanup_alone_a_reconciliation_needs_find_but_not_idempotent_calls() {
    let cfg = Config {
        props: vec![Prop::NoOrphan, Prop::NoLoss],
        ..Config::default()
    };
    let got = designs(&cfg);
    assert_eq!(
        got[0],
        "attempt: call(L,find); call(P,find); tx(B) | catch: - | give-up: tx(Failed) | reconcile(L,P)"
    );
    // A compensation owed at give-up still needs them: a later attempt that succeeds
    // leaves the duplicate of an earlier one, and the job never gives up.
    assert_eq!(&got[1..], &designs(&Config::default())[4..]);
}

#[test]
fn without_keys() {
    let no_keys = Config {
        keys: false,
        ..Config::default()
    };
    assert!(designs(&no_keys).is_empty());
    let cleanup = Config {
        props: vec![Prop::NoOrphan, Prop::NoLoss],
        ..no_keys.clone()
    };
    assert!(designs(&cleanup).is_empty());
    // Every id comes back when nothing crashes and no reply is lost.
    let known = Config {
        faults: vec![Fault::Refusal, Fault::DeleteFails],
        ..cleanup
    };
    assert_eq!(
        designs(&known),
        vec![
            "attempt: call(L); tx(S:L); call(P); tx(B) | catch: - | give-up: tx(Failed) | reconcile(L,P)",
            "attempt: call(L); call(P); tx(B) | catch: tx(S:owe comp(L)) | give-up: tx(Failed)",
            "attempt: call(L); tx(S:L); call(P); tx(B) | catch: - | give-up: tx(S:owe comp(L)); tx(Failed)",
        ]
    );
}

#[test]
fn the_design_as_built() {
    let cfg = counted_in_catch();
    let d = Design::real();
    assert_eq!(d.create, [Create::Replace, Create::Plain]);
    assert_eq!(d.guard, [Guard::IfHeld, Guard::IfCalled]);
    let r = check(&d, &cfg);
    assert_eq!(
        r.broken(),
        vec![Prop::NoOrphan, Prop::NoLoss, Prop::AtMostOnce]
    );
    let cs = causes(&d, &cfg);
    let sets: Vec<Vec<Fault>> = cs.iter().map(|c| c.faults.clone()).collect();
    assert_eq!(
        sets,
        vec![
            vec![Fault::Crash],
            vec![Fault::LostReply],
            vec![Fault::Refusal, Fault::DeleteFails]
        ]
    );
    // A crash after call(P): the plain retry creates P#2, P#1 stays beside the contract.
    assert!(
        cs[0]
            .end
            .contains("still live, held by no active contract: P#1")
    );
    // A reply of call(L) lost on the last attempt: the catch holds no id and does not
    // look L up by its key.
    assert!(
        cs[1]
            .trace
            .iter()
            .any(|t| t.contains("comp(L) if held: holds no id"))
    );
    assert!(cs[1].end.contains("Failed"));
}

#[test]
fn the_design_as_built_needs_two_changes() {
    let cfg = counted_in_catch();
    let (r, repaired) = repair(&Design::real(), &cfg, 3);
    assert_eq!(r.distance, Some(2));
    let expected: Vec<Design> = [Create::OrReturn, Create::Replace]
        .into_iter()
        .map(|p| Design {
            create: [Create::Replace, p],
            reconcile: true,
            ..Design::real()
        })
        .collect();
    assert_eq!(repaired, expected);
    for p in &r.repairs {
        assert_eq!(p.changes.len(), 2);
        assert_eq!(p.changes[1], "add the reconciliation");
        for n in &p.needs {
            assert!(!n.breaks.is_empty(), "{}: {}", p.design, n.without);
        }
        assert_eq!(p.needs[0].breaks, vec![Prop::AtMostOnce]);
        // The catch compensations are no longer needed once the reconciliation runs.
        assert_eq!(p.removable, vec!["comp(P)", "comp(L)"]);
    }
}

#[test]
fn a_commit_whose_outcome_is_unknown_makes_the_catch_delete_a_complete_contract() {
    let unknown = faults(&[Fault::CommitUnknown]);
    for (d, cfg) in [
        (Design::described(), unknown.clone()),
        (Design::described_keyed(), unknown.clone()),
        (
            Design::real(),
            Config {
                count_in_catch: true,
                ..unknown.clone()
            },
        ),
    ] {
        let r = check(&d, &cfg);
        assert_eq!(r.broken(), vec![Prop::NoLoss], "{}", d.code());
        let v = r.verdict(Prop::NoLoss).unwrap();
        assert!(v.trace.iter().any(|t| t.contains("ERROR")), "{v:?}");
        assert!(
            v.end.contains("Complete") && v.end.contains("(deleted)"),
            "{v:?}"
        );
    }
    // The minimal designs do not delete in the catch: they hold.
    let with = |cfg: Config| Config {
        faults: [cfg.faults.clone(), vec![Fault::CommitUnknown]].concat(),
        ..cfg
    };
    assert_eq!(
        designs(&with(Config::default())),
        designs(&Config::default())
    );
    // Neither does the catch that records what it owes: the job runs it only while the
    // transaction is Planned.
    assert!(
        check(
            &owed([Create::OrReturn; 2], true),
            &with(counted_in_catch())
        )
        .valid()
    );
    // The design as built: three changes, the catch's deletions becoming owed records.
    let (r, _) = repair(&Design::real(), &with(counted_in_catch()), 3);
    assert_eq!(r.distance, Some(3));
    assert_eq!(r.repairs.len(), 4);
    for p in &r.repairs {
        assert!(
            p.changes
                .iter()
                .any(|c| c.starts_with("record the compensations owed")),
            "{:?}",
            p.changes
        );
    }
}

#[test]
fn a_commit_that_fails_is_retried_like_a_refusal() {
    let cfg = Config {
        faults: [FAULTS[..4].to_vec(), vec![Fault::CommitFails]].concat(),
        ..Config::default()
    };
    assert_eq!(designs(&cfg), designs(&Config::default()));
    assert!(
        cause_sets(&Design::described(), &cfg)
            .contains(&vec![Fault::DeleteFails, Fault::CommitFails])
    );
}

fn always(props: &[Prop]) -> Config {
    Config {
        delete_always: true,
        props: props.to_vec(),
        ..Config::default()
    }
}

const DEBT: [Prop; 3] = [Prop::FailedIsClean, Prop::NoSilentOrphan, Prop::AtMostOnce];

#[test]
fn a_deletion_that_always_fails_leaves_an_orphan_silent_or_owed() {
    // No design can delete it: no-orphan has no solution.
    assert!(designs(&always(&[Prop::NoOrphan])).is_empty());
    // Keeping it named by an owed compensation, and never marking Failed while it lives:
    // the compensations owed at give-up.
    let expected: Vec<String> = idempotent()
        .into_iter()
        .map(|c| owed(c, false).code())
        .collect();
    assert_eq!(designs(&always(&DEBT)), expected);
    // How the runs of each reference design end.
    let every = always(&PROPS);
    let ends = |d: &Design| {
        let r = check(d, &every);
        (r.silent.is_some(), r.debt.is_some())
    };
    let refs = references(&every);
    let get = |name: &str| refs.iter().find(|(n, _)| n == name).unwrap().1;
    assert_eq!(ends(&Design::real()), (true, false));
    assert_eq!(ends(&get("as described, keyed")), (true, false));
    // The as-built design's smallest repair, by a reconciliation, stays silent too.
    assert_eq!(
        ends(&get(
            "as built, call(P) create-or-return, and a reconciliation"
        )),
        (true, false)
    );
    // The reconciliation retries forever, but nothing names what it cannot delete.
    let r = check(&get("reconciliation"), &every);
    assert!(r.debt.is_none());
    let silent = r.silent.unwrap();
    assert!(
        silent.end.contains("the reconciliation retries"),
        "{silent:?}"
    );
    assert!(silent.end.contains("Failed"), "{silent:?}");
    // The compensation owed keeps the debt in sight, and never marks Failed.
    let r = check(&get("owed at give-up"), &every);
    assert!(r.silent.is_none());
    assert!(r.debt.as_ref().unwrap().end.contains("(owed)"));
    assert_eq!(r.broken(), vec![Prop::NoOrphan, Prop::NoLoss]);
}

#[test]
fn under_a_deletion_that_always_fails_the_design_as_built_needs_three_changes() {
    let cfg = Config {
        count_in_catch: true,
        ..always(&DEBT)
    };
    let (r, repaired) = repair(&Design::real(), &cfg, 3);
    assert_eq!(r.distance, Some(3));
    assert_eq!(repaired.len(), 2);
    for (p, d) in r.repairs.iter().zip(&repaired) {
        assert!(d.at_give_up && d.persisted && d.in_catch);
        assert_eq!(p.removable, vec!["the compensation in the catch"]);
        assert!(check(d, &cfg).debt.is_some());
    }
}

#[test]
fn failed_is_clean_separates_the_reconciliation_from_the_owed_compensation() {
    let every = Config {
        props: PROPS.to_vec(),
        ..Config::default()
    };
    let r = check(&reconcile([Create::OrReturn; 2]), &every);
    assert_eq!(r.broken(), vec![Prop::FailedIsClean]);
    assert!(check(&owed([Create::OrReturn; 2], false), &every).valid());
}

#[test]
fn the_stricter_reading_of_at_most_once() {
    let strict = Config {
        props: vec![
            Prop::NoOrphan,
            Prop::NoLoss,
            Prop::AtMostOnce,
            Prop::CreatedOnce,
        ],
        ..Config::default()
    };
    // Replacing creates again: only create-or-return remains.
    assert_eq!(designs(&strict), vec![RECONCILE, OWED_AT_GIVE_UP]);
    let r = check(
        &Design::described_keyed(),
        &Config {
            faults: vec![Fault::Refusal],
            ..strict
        },
    );
    assert_eq!(r.broken(), vec![Prop::CreatedOnce]);
}

#[test]
fn one_failure_of_each_kind_lets_a_twice_tried_compensation_pass() {
    // In the catch and again at give-up, each tried once: with one failed deletion per
    // run, the second try always succeeds. Two of each make it fall.
    let d = keyed(
        [Create::OrReturn; 2],
        Design {
            comp: [true, true],
            in_catch: true,
            at_give_up: true,
            ..Design::default()
        },
    );
    let budget = |b: u8| Config {
        budget: b,
        count_in_catch: true,
        ..Config::default()
    };
    assert!(check(&d, &budget(1)).valid());
    assert!(!check(&d, &budget(2)).valid());
}

#[test]
fn every_removal_makes_a_smaller_design_of_the_space() {
    // One operation, or, for the only compensation, it with where it runs and its record.
    let cfg = Config::default();
    let all: std::collections::HashSet<Design> = space(&cfg).into_iter().collect();
    for d in &all {
        for (label, e) in deletions(d) {
            assert!(e.size() < d.size(), "{}: {label}", d.code());
            assert!(all.contains(&e), "{}: {label}", d.code());
        }
    }
}

#[test]
fn codes_are_stable() {
    for p in PROPS {
        assert_eq!(Prop::parse(p.code()), Some(p));
    }
    for f in FAULTS {
        assert_eq!(Fault::parse(f.code()), Some(f));
    }
    assert_eq!(Config::default().faults, FAULTS[..4].to_vec());
    assert_eq!(L, 0);
    assert_eq!(P, 1);
}

/// Every step of the as-built design's traces has a kind the sketch declares, and with a
/// sources file each step cites the code of its kind.
#[test]
fn the_as_built_traces_cite_the_code_of_each_step() {
    use keel::sketch_saga::{STEPS, cite};
    use keel::sourcing::Sources;
    let src: Sources = serde_json::from_str(
        r#"{"evidence": {"step.call.L": [{"source": "creation.cs", "line": 41}]}}"#,
    )
    .unwrap();
    assert!(src.validate(&STEPS, &[]).is_empty());
    let mut cs = causes(&Design::real(), &counted_in_catch());
    cite(&mut cs, &src);
    assert!(!cs.is_empty());
    for c in &cs {
        assert_eq!(c.kinds.len(), c.trace.len());
        assert_eq!(c.sources.len(), c.trace.len());
        for (k, s) in c.kinds.iter().zip(&c.sources) {
            assert!(STEPS.iter().any(|x| x.key == *k), "undeclared kind {k}");
            let want: Vec<String> = if *k == "call.L" {
                vec!["creation.cs:41".into()]
            } else {
                vec![]
            };
            assert_eq!(s, &want);
        }
    }
}
