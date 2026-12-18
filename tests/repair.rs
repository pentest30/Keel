//! Repair: smallest changes from an existing design to an admissible one.

use keel::catalog;
use keel::engine::synthesize;
use keel::protocol::{Dedup, Protocol, Step, Worker};
use keel::repair::{Edit, RepairOutcome, edits, repair};
use keel::spec::{Authority, Problem};
use keel::verify::Verdict;

fn proto(id: &str) -> Protocol {
    catalog::get(id).unwrap_or_else(|| panic!("no protocol {id}"))
}

fn design(steps: Vec<Step>, workers: Vec<Worker>, dedup: Dedup) -> Protocol {
    Protocol {
        id: "current".into(),
        name: "current design".into(),
        pattern: None,
        authority: Authority::Database,
        steps,
        workers,
        dedup,
        acks_failures: false,
        batched: Vec::new(),
        outside_model: Vec::new(),
        description: String::new(),
        evidence: Default::default(),
    }
}

const COMMIT_OUTBOX: Step = Step::DbCommit {
    check: true,
    effect: true,
    outbox: true,
    history: false,
    swallows_errors: false,
};
const RELAY: Worker = Worker::OutboxRelay {
    ordered: false,
    positional: false,
    unconfirmed: false,
    gives_up: false,
    skips_aged: false,
};

/// Scheduled jobs: the job row is committed in the database, a worker runs an external
/// program and then marks the job done. A crash between the two runs the program again,
/// whatever the scheduler's retry setting.
fn scheduled_jobs_problem() -> Problem {
    serde_json::from_str(
        r#"{
          "schema": "keel.problem/0.1",
          "name": "Scheduled jobs run by an external program",
          "allowed_authorities": ["database"],
          "capabilities": {
            "atomic_local_transaction": "yes", "durable_broker_log": "no",
            "conditional_append": "no", "durable_staging": "no",
            "committed_change_history": "no", "atomic_deduplication": "unknown"
          },
          "requirements": {
            "db_first_visibility": true, "at_most_once_effect": true,
            "eventual_publication": true, "eventual_materialization": true,
            "eventual_consumer_effect": true
          },
          "domain": { "stock": 2, "quantities": [1, 1], "keys": [0, 1] },
          "failures": { "max_crashes": 2, "client_retries": true, "lost_acks": true,
                        "db_rollback": true, "broker_unavailable": false },
          "limits": { "max_states": 500000 }
        }"#,
    )
    .map(|mut p: Problem| {
        // Written when every hypothesis was implicit: they are stated here.
        p.assumes = keel::hypotheses::Hypothesis::ALL.into_iter().collect();
        p
    })
    .expect("valid problem")
}

#[test]
fn identical_designs_need_no_change() {
    let p = proto("outbox");
    assert!(edits(&p, &p).is_empty());
}

#[test]
fn request_path_changes_are_aligned() {
    let a = design(vec![COMMIT_OUTBOX, Step::Publish], vec![], Dedup::Atomic);
    let b = design(vec![Step::Stage, COMMIT_OUTBOX], vec![], Dedup::Atomic);
    let e = edits(&a, &b);
    assert_eq!(e.len(), 2, "{e:?}");
    assert!(matches!(&e[0], Edit::InsertStep { position: 1, step } if step == "STAGE"));
    assert!(matches!(&e[1], Edit::RemoveStep { position: 2, step } if step == "PUBLISH(direct)"));
}

#[test]
fn a_worker_variant_change_counts_once() {
    let a = design(
        vec![COMMIT_OUTBOX],
        vec![
            RELAY,
            Worker::OutboxCleanup {
                require_sent: false,
            },
        ],
        Dedup::None,
    );
    let b = design(
        vec![COMMIT_OUTBOX],
        vec![Worker::OutboxCleanup { require_sent: true }, RELAY],
        Dedup::Atomic,
    );
    let e = edits(&a, &b);
    assert_eq!(e.len(), 2, "{e:?}");
    assert!(matches!(&e[0], Edit::ChangeWorker { .. }));
    assert!(matches!(
        &e[1],
        Edit::ChangeDedup {
            from: Dedup::None,
            to: Dedup::Atomic
        }
    ));
}

#[test]
fn a_verified_design_needs_no_repair() {
    let r = repair(&catalog::db_first_problem(), &proto("outbox"), 0);
    assert_eq!(r.outcome, RepairOutcome::AlreadyVerified);
    assert!(r.verified.is_empty() && r.conditional.is_empty());
}

#[test]
fn unsafe_cleanup_is_repaired_by_one_change() {
    let r = repair(
        &catalog::db_first_problem(),
        &proto("outbox-unsafe-cleanup"),
        0,
    );
    assert_eq!(r.current.verdict, Verdict::Rejected);
    assert_eq!(r.outcome, RepairOutcome::VerifiedRepair);
    let fixes: Vec<String> = r.verified.iter().map(|x| x.edits[0].describe()).collect();
    assert!(r.verified.iter().all(|x| x.distance == 1), "{fixes:?}");
    assert!(
        fixes.contains(&"background: EXPIRE(outbox, any time) -> EXPIRE(outbox, after ACK)".into()),
        "{fixes:?}"
    );
    assert!(
        fixes.contains(&"background: remove EXPIRE(outbox, any time)".into()),
        "{fixes:?}"
    );
}

#[test]
fn every_repair_is_verified_by_the_full_check() {
    let r = repair(
        &catalog::db_first_problem(),
        &proto("dual-write-db-first"),
        1,
    );
    assert_eq!(r.outcome, RepairOutcome::VerifiedRepair);
    let best = r.verified[0].distance;
    assert_eq!(
        best, 2,
        "dual write needs a recovery record and the worker that relays it"
    );
    assert!(
        r.verified
            .iter()
            .all(|x| x.report.verdict == Verdict::Verified)
    );
    assert!(r.verified.iter().all(|x| x.distance == x.edits.len()));
    assert!(
        r.verified
            .windows(2)
            .all(|w| w[0].distance <= w[1].distance)
    );
    assert!(
        r.verified.iter().any(|x| x.distance == best + 1),
        "slack 1 keeps the next distance"
    );
    assert!(
        r.verified.iter().any(|x| x.distance == best
            && x.edits.contains(&Edit::AddWorker {
                worker: "RELAY(outbox)".into()
            })),
        "the outbox repair is among the closest"
    );
}

#[test]
fn scheduled_jobs_need_one_change_where_synthesis_proposes_two() {
    let p = scheduled_jobs_problem();
    let current = design(vec![COMMIT_OUTBOX], vec![RELAY], Dedup::None);
    let r = repair(&p, &current, 0);
    assert_eq!(r.current.verdict, Verdict::Rejected);
    assert_eq!(r.outcome, RepairOutcome::ConditionalRepairOnly);
    assert_eq!(r.conditional.len(), 1);
    let fix = &r.conditional[0];
    assert_eq!(fix.distance, 1);
    assert_eq!(
        fix.edits,
        vec![Edit::ChangeDedup {
            from: Dedup::None,
            to: Dedup::Atomic
        }]
    );
    assert_eq!(fix.report.verdict, Verdict::Conditional);

    // The minimal synthesized design is smaller but farther from the running code.
    let minimal = &synthesize(&p).minimal_conditional[0].report.protocol;
    assert_eq!(edits(&current, minimal).len(), 2);
}

/// A mechanism outside the model belongs to the system: a repair cannot drop it, so no
/// candidate comes back VERIFIED at distance zero for a design that is UNKNOWN.
#[test]
fn a_repair_keeps_the_mechanisms_outside_the_model() {
    let mut current = proto("outbox");
    current.outside_model.push(keel::hypotheses::OutsideModel {
        mechanism: "the consumer claims messages with a lease that can expire".into(),
        affects: vec![keel::verify::PropId::Inv04],
    });
    let p = catalog::db_first_problem();
    assert_eq!(keel::verify::verify(&p, &current).verdict, Verdict::Unknown);
    let r = repair(&p, &current, 0);
    assert!(
        r.verified.iter().all(|x| x.distance > 0),
        "{:?}",
        r.verified.iter().map(|x| x.distance).collect::<Vec<_>>()
    );
    for x in r.verified.iter().chain(&r.conditional) {
        assert_eq!(x.report.protocol.outside_model, current.outside_model);
    }
}

/// A design with a `dispatch` whose defect is elsewhere (a cleanup that may delete an unsent
/// row): the closest repair fixes the cleanup and keeps the dispatch. Removing the dispatch
/// is still a scored repair, one change farther. With a relay that also skips aged rows,
/// the flag and the dispatch are carried over independently.
#[test]
fn a_repair_keeps_a_dispatch_the_defect_does_not_involve() {
    let p = catalog::db_first_problem();
    let mut current = proto("outbox-unsafe-cleanup");
    current.steps.push(Step::Dispatch);
    current.id = "outbox-unsafe-cleanup+dispatch".into();
    let r = repair(&p, &current, 1);
    assert_eq!(r.current.verdict, Verdict::Rejected);
    assert_eq!(r.outcome, RepairOutcome::VerifiedRepair);
    let dispatch_removed = |x: &keel::repair::Repair| {
        x.edits
            .iter()
            .any(|e| matches!(e, Edit::RemoveStep { step, .. } if step.starts_with("DISPATCH")))
    };
    let best = &r.verified[0];
    assert_eq!(best.distance, 1, "{:?}", best.edits);
    assert!(best.report.protocol.steps.contains(&Step::Dispatch));
    assert!(
        r.verified
            .iter()
            .filter(|x| x.distance == 1)
            .all(|x| !dispatch_removed(x)),
        "{:?}",
        r.verified.iter().map(|x| &x.edits).collect::<Vec<_>>()
    );
    assert!(
        r.verified
            .iter()
            .any(|x| x.distance == 2 && dispatch_removed(x)),
        "{:?}",
        r.verified.iter().map(|x| &x.edits).collect::<Vec<_>>()
    );

    // The same design whose relay skips aged rows: the flag is one change of its own.
    let mut aging = current.clone();
    for w in &mut aging.workers {
        if let Worker::OutboxRelay { skips_aged, .. } = w {
            *skips_aged = true;
        }
    }
    let r = repair(&p, &aging, 0);
    assert_eq!(r.outcome, RepairOutcome::VerifiedRepair);
    for x in &r.verified {
        assert!(!dispatch_removed(x), "{:?}", x.edits);
    }
}
