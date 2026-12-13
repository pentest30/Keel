//! The weaker variants of the primitives: a relay that gives up or does not wait for the
//! broker's confirmation, a commit that swallows errors, a consumer that acknowledges
//! failures, and a crash between a send and its record. Each loses work only through a
//! failure the model already has, and the property that should catch it does.

use keel::catalog::{self, db_first_problem};
use keel::protocol::{Protocol, Step, Worker};
use keel::repair::{Diff, Edit, RepairOutcome, repair};
use keel::spec::Problem;
use keel::unknowns::{Decision, Fact, UnknownsOutcome, unknowns};
use keel::verify::{CandidateReport, Counterexample, PropId, Verdict, verify};
use serde_json::json;

fn proto(id: &str) -> Protocol {
    catalog::get(id).unwrap_or_else(|| panic!("no protocol {id}"))
}

/// The outbox, its relay changed by `f(unconfirmed, gives_up)`.
fn outbox_relay(f: impl Fn(&mut bool, &mut bool)) -> Protocol {
    let mut d = proto("outbox");
    for w in &mut d.workers {
        if let Worker::OutboxRelay {
            unconfirmed,
            gives_up,
            ..
        } = w
        {
            f(unconfirmed, gives_up);
        }
    }
    d
}

/// The outbox, its commit swallowing errors.
fn swallowing_outbox() -> Protocol {
    let mut d = proto("outbox");
    for s in &mut d.steps {
        if let Step::DbCommit {
            swallows_errors, ..
        } = s
        {
            *swallows_errors = true;
        }
    }
    d
}

/// The db-first problem without crashes: what the variants lose needs none.
fn no_crash() -> Problem {
    let mut p = db_first_problem();
    p.failures.max_crashes = 0;
    p
}

fn rejected(r: &CandidateReport) -> Vec<&'static str> {
    let mut v: Vec<&str> = r
        .properties
        .iter()
        .filter(|p| p.verdict == Verdict::Rejected)
        .map(|p| p.id.code())
        .collect();
    v.sort_unstable();
    v
}

fn actions(r: &CandidateReport, id: PropId) -> Vec<String> {
    let p = r
        .properties
        .iter()
        .find(|p| p.id == id)
        .unwrap_or_else(|| panic!("{} not checked", id.code()));
    match &p.counterexample {
        Some(Counterexample::Safety { trace, .. }) => {
            trace.iter().map(|s| s.action.clone()).collect()
        }
        Some(Counterexample::Liveness { prefix, cycle, .. }) => prefix
            .iter()
            .chain(cycle)
            .map(|s| s.action.clone())
            .collect(),
        None => panic!("{} has no counterexample", id.code()),
    }
}

fn shows(r: &CandidateReport, id: PropId, action: &str) -> bool {
    actions(r, id).iter().any(|a| a.contains(action))
}

#[test]
fn the_reference_outbox_is_verified() {
    let r = verify(&no_crash(), &proto("outbox"));
    assert_eq!(r.verdict, Verdict::Verified, "{:?}", r.reasons);
}

#[test]
fn a_relay_that_gives_up_loses_the_event_without_a_crash() {
    let d = outbox_relay(|_, gives_up| *gives_up = true);
    let r = verify(&no_crash(), &d);
    // The failed row still holds the event (INV-03 holds), but nothing sends it.
    assert_eq!(rejected(&r), ["LIV-01", "LIV-03"]);
    assert!(shows(
        &r,
        PropId::Liv01,
        "row marked failed and never sent again"
    ));
    // Without an outage, its retries never all fail.
    let mut calm = no_crash();
    calm.failures.broker_unavailable = false;
    assert_eq!(verify(&calm, &d).verdict, Verdict::Verified);
}

#[test]
fn a_relay_that_does_not_wait_for_confirmation_marks_a_dropped_message_sent() {
    let d = outbox_relay(|unconfirmed, _| *unconfirmed = true);
    let r = verify(&no_crash(), &d);
    // The row says sent: nothing durable is left to send the event from.
    assert_eq!(rejected(&r), ["INV-03", "LIV-01", "LIV-03"]);
    assert!(shows(
        &r,
        PropId::Inv03,
        "the broker drops it, row marked sent"
    ));
    let mut calm = no_crash();
    calm.failures.broker_unavailable = false;
    assert_eq!(verify(&calm, &d).verdict, Verdict::Verified);
}

#[test]
fn a_consumer_that_acknowledges_failures_never_applies_the_effect() {
    let mut d = proto("outbox");
    d.acks_failures = true;
    let r = verify(&no_crash(), &d);
    assert_eq!(rejected(&r), ["LIV-03"]);
    assert!(shows(&r, PropId::Liv03, "ACK sent anyway"));
    // A handler that never fails never drops a delivery.
    let mut sure = no_crash();
    sure.failures.db_rollback = false;
    assert_eq!(verify(&sure, &d).verdict, Verdict::Verified);
}

#[test]
fn a_commit_that_swallows_errors_commits_part_of_its_writes() {
    let r = verify(&no_crash(), &swallowing_outbox());
    let broken = rejected(&r);
    // The outbox row commits without the order, and the relay publishes it.
    assert!(broken.contains(&"INV-05"), "{broken:?}");
    assert!(shows(&r, PropId::Inv05, "the error is swallowed"));
    // The order commits without its outbox row: the event is lost.
    assert!(broken.contains(&"INV-03"), "{broken:?}");
    let mut sure = no_crash();
    sure.failures.db_rollback = false;
    assert_eq!(
        verify(&sure, &swallowing_outbox()).verdict,
        Verdict::Verified
    );
}

#[test]
fn a_crash_between_a_send_and_its_record_sends_it_again_without_lost_acks() {
    let mut p = db_first_problem();
    p.failures.lost_acks = false;
    p.failures.max_crashes = 1;
    let r = verify(&p, &proto("outbox-no-dedup"));
    assert_eq!(rejected(&r), ["INV-04"]);
    assert!(shows(&r, PropId::Inv04, "crashes before"));
    // Deduplication makes the second copy harmless.
    assert_eq!(verify(&p, &proto("outbox")).verdict, Verdict::Verified);
    // Without crashes or lost acknowledgements, every send is recorded with it.
    p.failures.max_crashes = 0;
    assert_eq!(
        verify(&p, &proto("outbox-no-dedup")).verdict,
        Verdict::Verified
    );
}

#[test]
fn reports_say_how_a_weaker_variant_loses_work() {
    let d = outbox_relay(|_, gives_up| *gives_up = true);
    let r = verify(&no_crash(), &d);
    assert!(
        r.assumptions
            .iter()
            .any(|a| a.contains("marks the row failed and never sends it again")),
        "{:?}",
        r.assumptions
    );
    let mut calm = no_crash();
    calm.failures.broker_unavailable = false;
    let r = verify(&calm, &d);
    assert!(
        r.assumptions
            .iter()
            .any(|a| a.contains("it never gives up")),
        "{:?}",
        r.assumptions
    );
}

#[test]
fn designs_without_the_weaker_variants_keep_their_json() {
    for p in catalog::all() {
        let json = serde_json::to_string(&p).unwrap();
        for key in [
            "swallows_errors",
            "unconfirmed",
            "gives_up",
            "acks_failures",
        ] {
            assert!(!json.contains(key), "{}: {key}", p.id);
        }
        let back: Protocol = serde_json::from_str(&json).unwrap();
        assert_eq!(back, p);
    }
}

#[test]
fn the_weaker_variants_read_from_json() {
    let d: Protocol = serde_json::from_value(json!({
        "id": "weak",
        "name": "weak",
        "authority": "database",
        "steps": [{"primitive": "db_commit", "check": true, "effect": true, "outbox": true,
                   "history": false, "swallows_errors": true}],
        "workers": [{"worker": "outbox_relay", "ordered": true, "unconfirmed": true,
                     "gives_up": true}],
        "dedup": "none",
        "acks_failures": true,
        "description": ""
    }))
    .unwrap();
    assert_eq!(
        d.signature(),
        "authority=database | DB_COMMIT[check+effect+outbox, swallows errors] | workers: \
         RELAY(outbox, ordered, unconfirmed, gives up) | dedup=None, acks failures"
    );
    let back: Protocol = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
    assert_eq!(back, d);
}

#[test]
fn each_weaker_variant_is_one_change_away_from_the_design_it_weakens() {
    let mut weak = swallowing_outbox();
    weak.workers = outbox_relay(|_, gives_up| *gives_up = true).workers;
    weak.acks_failures = true;
    let diff = Diff::between(&weak, &proto("outbox"));
    let changes: Vec<String> = diff.edits().iter().map(Edit::describe).collect();
    assert_eq!(
        changes,
        [
            "request path: step 1 DB_COMMIT[check+effect+outbox, swallows errors] -> DB_COMMIT[check+effect+outbox]",
            "background: RELAY(outbox, gives up) -> RELAY(outbox)",
            "consumer: acknowledge a delivery only once its effect is applied, so a failed one is delivered again (acks_failures true -> false)",
        ]
    );
    // Each change applies on its own.
    let consumer_only = diff.apply(&[false, false, true]);
    assert!(!consumer_only.acks_failures);
    assert_eq!(consumer_only.steps, weak.steps);
    assert_eq!(consumer_only.workers, weak.workers);
}

#[test]
fn the_repair_of_a_relay_that_gives_up_keeps_retrying() {
    let r = repair(
        &db_first_problem(),
        &outbox_relay(|_, gives_up| *gives_up = true),
        0,
    );
    assert_eq!(r.current.verdict, Verdict::Rejected);
    assert_eq!(r.outcome, RepairOutcome::VerifiedRepair);
    let fixes: Vec<String> = r.verified.iter().map(|x| x.edits[0].describe()).collect();
    assert!(r.verified.iter().all(|x| x.distance == 1), "{fixes:?}");
    assert!(
        fixes.contains(&"background: RELAY(outbox, gives up) -> RELAY(outbox)".to_string()),
        "{fixes:?}"
    );
}

#[test]
fn whether_a_consumer_acknowledges_failures_is_a_question() {
    let fact = Fact::parse("design.acks_failures").expect("a fact");
    assert_eq!(fact.id(), "design.acks_failures");

    // It decides the verdict only when a handler can fail.
    let r = unknowns(&no_crash(), &proto("outbox"), &[fact, Fact::DbRollback]).expect("valid");
    assert_eq!(r.outcome, UnknownsOutcome::DependsOnAnswers);
    let Decision::Ask { question, branches } = &r.decision else {
        panic!("expected a question, got {:?}", r.decision);
    };
    assert_eq!(r.questions[*question].fact, "design.acks_failures");
    assert!(matches!(
        branches[0],
        Decision::Verdict {
            verdict: Verdict::Verified,
            ..
        }
    ));
    let Decision::Ask { question, branches } = &branches[1] else {
        panic!("expected a second question, got {:?}", branches[1]);
    };
    assert_eq!(r.questions[*question].fact, "failures.db_rollback");
    assert!(matches!(
        branches[0],
        Decision::Verdict {
            verdict: Verdict::Verified,
            ..
        }
    ));
    match &branches[1] {
        Decision::Verdict {
            verdict, reasons, ..
        } => assert_eq!(
            (*verdict, reasons.as_slice()),
            (Verdict::Rejected, &["LIV-03".to_string()][..])
        ),
        other => panic!("expected a verdict, got {other:?}"),
    }

    // When no transaction can fail, nobody needs to ask it.
    let mut calm = no_crash();
    calm.failures.db_rollback = false;
    let r = unknowns(&calm, &proto("outbox"), &[fact]).expect("valid");
    assert_eq!(r.outcome, UnknownsOutcome::AlwaysVerified);
    assert_eq!(r.questions[0].flips, 0);
}
