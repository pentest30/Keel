//! Unknowns: which facts nobody knows yet decide the verdict.

use keel::catalog::{self, db_first_problem};
use keel::protocol::{Dedup, Protocol, Step, Worker};
use keel::spec::{Authority, Capability, Problem};
use keel::unknowns::{Decision, Fact, UnknownsOutcome, unknowns};
use keel::verify::Verdict;

/// Scheduled jobs: the job row is committed in the database, a worker runs an external
/// program and then marks the job done, so a crash between the two runs the program again.
/// Atomic deduplication is not known to be available.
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

fn job_runner(dedup: Dedup) -> Protocol {
    Protocol {
        id: "job-runner".into(),
        name: "job row committed, worker runs the program then marks the job".into(),
        pattern: None,
        authority: Authority::Database,
        steps: vec![Step::DbCommit {
            check: true,
            effect: true,
            outbox: true,
            history: false,
            swallows_errors: false,
        }],
        workers: vec![Worker::OutboxRelay {
            ordered: false,
            positional: false,
            unconfirmed: false,
            gives_up: false,
            skips_aged: false,
        }],
        dedup,
        acks_failures: false,
        batched: Vec::new(),
        outside_model: Vec::new(),
        description: String::new(),
        evidence: Default::default(),
    }
}

fn leaf(d: &Decision) -> (Verdict, Vec<String>) {
    match d {
        Decision::Verdict {
            verdict, reasons, ..
        } => (*verdict, reasons.clone()),
        Decision::Ask { question, .. } => panic!("expected a verdict, got question {question}"),
    }
}

fn ask(d: &Decision) -> (usize, &[Decision]) {
    match d {
        Decision::Ask { question, branches } => (*question, branches),
        Decision::Verdict { verdict, .. } => panic!("expected a question, got {verdict:?}"),
    }
}

#[test]
fn facts_are_named_as_in_the_problem_json() {
    for name in [
        "design.dedup",
        "design.acks_failures",
        "failures.lost_acks",
        "failures.max_crashes",
        "capability.atomic_deduplication",
    ] {
        assert_eq!(Fact::parse(name).expect(name).id(), name);
    }
    assert_eq!(
        Fact::parse("capability.atomic_deduplication").unwrap(),
        Fact::Capability(Capability::AtomicDeduplication)
    );
    for bad in ["failures.nope", "capability.nope", "dedup"] {
        assert!(Fact::parse(bad).is_err(), "{bad}");
    }
}

/// A retired hypothesis is refused with the message that names what replaced it, as in a
/// problem's `assumes` or `evidence`.
#[test]
fn a_retired_hypothesis_names_its_replacements() {
    let e = Fact::parse("assumes.batch_items_isolated").unwrap_err();
    assert_eq!(
        Some(e.as_str()),
        keel::hypotheses::retired("batch_items_isolated")
    );
    assert!(e.contains("batch_read_isolated") && e.contains("batch_process_isolated"));
    assert_eq!(
        Fact::parse("assumes.batch_read_isolated").unwrap(),
        Fact::Assumes(keel::hypotheses::Hypothesis::BatchReadIsolated)
    );
}

#[test]
fn scheduled_jobs_hinge_on_consumer_dedup_then_on_what_runs_a_job_twice() {
    let asked = [
        Fact::Dedup,
        Fact::LostAcks,
        Fact::ClientRetries,
        Fact::DbRollback,
        Fact::MaxCrashes,
    ];
    let r = unknowns(&scheduled_jobs_problem(), &job_runner(Dedup::None), &asked).expect("valid");
    assert_eq!(r.outcome, UnknownsOutcome::DependsOnAnswers);
    assert_eq!(r.combinations.len(), 64);
    // The unknown capability is asked too, because dedup needs it.
    let cap = &r.questions[5];
    assert_eq!(cap.fact, "capability.atomic_deduplication");
    assert!(cap.automatic);

    // Dedup first. Without it, the verdict hinges on what runs a job twice: a lost
    // acknowledgement, or else a crash between the run and its record.
    let (first, by_dedup) = ask(&r.decision);
    assert_eq!(r.questions[first].fact, "design.dedup");
    let (second, by_ack) = ask(&by_dedup[0]);
    assert_eq!(r.questions[second].fact, "failures.lost_acks");
    assert_eq!(
        leaf(&by_ack[1]),
        (Verdict::Rejected, vec!["INV-04".to_string()])
    );
    let (third, by_crash) = ask(&by_ack[0]);
    assert_eq!(r.questions[third].fact, "failures.max_crashes");
    assert_eq!(leaf(&by_crash[0]).0, Verdict::Verified);
    assert_eq!(
        leaf(&by_crash[1]),
        (Verdict::Rejected, vec!["INV-04".to_string()])
    );
    // With dedup, only the capability matters.
    let (fourth, by_cap) = ask(&by_dedup[1]);
    assert_eq!(fourth, 5);
    assert_eq!(leaf(&by_cap[0]).0, Verdict::Verified);
    assert_eq!(leaf(&by_cap[1]).0, Verdict::Rejected);

    let idle: Vec<&str> = r
        .questions
        .iter()
        .filter(|q| q.flips == 0)
        .map(|q| q.fact.as_str())
        .collect();
    assert_eq!(
        idle,
        vec!["failures.client_retries", "failures.db_rollback"]
    );
    // Every verdict other than VERIFIED comes with its reasons.
    assert!(
        r.combinations
            .iter()
            .all(|c| c.verdict == Verdict::Verified || !c.reasons.is_empty())
    );
}

#[test]
fn a_forbidden_authority_is_the_reason_whatever_the_answers() {
    let problem = catalog::scenario("broker-only-db-first").expect("scenario");
    let r = unknowns(
        &problem,
        &catalog::get("outbox").unwrap(),
        &[Fact::LostAcks],
    )
    .expect("valid");
    assert_eq!(r.outcome, UnknownsOutcome::NeverVerified);
    let (verdict, reasons) = leaf(&r.decision);
    assert_eq!(verdict, Verdict::Rejected);
    assert!(
        reasons.contains(&"authority 'database' not allowed".to_string()),
        "{reasons:?}"
    );
    assert!(r.combinations.iter().all(|c| !c.reasons.is_empty()));
}

#[test]
fn a_robust_design_is_verified_whatever_the_answers() {
    let asked = [
        Fact::LostAcks,
        Fact::ClientRetries,
        Fact::DbRollback,
        Fact::MaxCrashes,
    ];
    let r = unknowns(
        &db_first_problem(),
        &catalog::get("outbox").unwrap(),
        &asked,
    )
    .expect("valid");
    assert_eq!(r.outcome, UnknownsOutcome::AlwaysVerified);
    match &r.decision {
        Decision::Verdict {
            verdict,
            combinations,
            ..
        } => {
            assert_eq!(*verdict, Verdict::Verified);
            assert_eq!(*combinations, 16);
        }
        other => panic!("no question should be needed, got {other:?}"),
    }
    assert!(r.questions.iter().all(|q| q.flips == 0));
}

#[test]
fn unknown_capabilities_are_asked_without_being_listed() {
    let r = unknowns(&scheduled_jobs_problem(), &job_runner(Dedup::Atomic), &[]).expect("valid");
    assert_eq!(r.questions.len(), 1);
    assert!(r.questions[0].automatic);
    let (q, branches) = ask(&r.decision);
    assert_eq!(q, 0);
    assert_eq!(leaf(&branches[0]).0, Verdict::Verified);
    assert_eq!(leaf(&branches[1]).0, Verdict::Rejected);
}

#[test]
fn nothing_unknown_is_an_input_error() {
    let err = unknowns(&db_first_problem(), &catalog::get("outbox").unwrap(), &[]).unwrap_err();
    assert!(err.contains("nothing is unknown"), "{err}");
}

#[test]
fn too_many_combinations_are_refused_before_any_verification() {
    let asked: Vec<Fact> = [
        "design.dedup",
        "failures.max_crashes",
        "failures.client_retries",
        "failures.lost_acks",
        "failures.db_rollback",
        "failures.broker_unavailable",
        "failures.journal_unavailable",
        "failures.dedup_expiry",
        "failures.append_dedup_window",
    ]
    .iter()
    .map(|f| Fact::parse(f).unwrap())
    .collect();
    let err = unknowns(
        &db_first_problem(),
        &catalog::get("outbox").unwrap(),
        &asked,
    )
    .unwrap_err();
    assert!(err.contains("512 combinations"), "{err}");
}
