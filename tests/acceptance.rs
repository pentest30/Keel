//! Acceptance scenarios from MVP_REQUIREMENTS §8 that belong to the formal core (M1),
//! plus checks on the checker itself.

use keel::catalog::{self, db_first_problem, event_first_problem};
use keel::explore::explore;
use keel::protocol::{Protocol, Worker};
use keel::reconstruction::check_reconstruction;
use keel::spec::{Capability, Problem, Tri};
use keel::verify::{CandidateReport, Counterexample, PropId, Verdict, verify};

fn proto(id: &str) -> Protocol {
    catalog::get(id).unwrap_or_else(|| panic!("no protocol {id}"))
}

fn prop(r: &CandidateReport, id: PropId) -> &keel::verify::PropertyResult {
    r.properties
        .iter()
        .find(|p| p.id == id)
        .unwrap_or_else(|| panic!("{} not checked", id.code()))
}

fn trace_actions(r: &CandidateReport, id: PropId) -> Vec<String> {
    match &prop(r, id).counterexample {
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

// ---------------------------------------------------------------- M1 exit criterion

#[test]
fn m1_direct_dual_write_is_rejected() {
    let r = verify(&db_first_problem(), &proto("dual-write-db-first"));
    assert_eq!(r.verdict, Verdict::Rejected);
    assert_eq!(prop(&r, PropId::Inv03).verdict, Verdict::Rejected);
}

#[test]
fn m1_reference_outbox_passes_bounded_checks() {
    let r = verify(&db_first_problem(), &proto("outbox"));
    assert!(r.exploration.complete);
    for p in &r.properties {
        assert_eq!(p.verdict, Verdict::Verified, "{} {}", p.id.code(), p.detail);
    }
    assert_eq!(r.verdict, Verdict::Verified);
}

// ---------------------------------------------------------------- acceptance scenarios

/// AC-01 (verification part): with database-first visibility required, broker-first
/// designs are rejected while outbox-like designs verify. Synthesis comes in M2.
#[test]
fn ac01_db_first_rejects_broker_first_designs() {
    let p = db_first_problem();
    let lty = verify(&p, &proto("listen-to-yourself"));
    assert_eq!(lty.verdict, Verdict::Rejected);
    assert_eq!(prop(&lty, PropId::Inv05).verdict, Verdict::Rejected);
    assert_eq!(verify(&p, &proto("outbox")).verdict, Verdict::Verified);
}

/// AC-02 (verification part): event-first acceptance with eventual projection verifies.
#[test]
fn ac02_event_first_verifies_when_projection_is_allowed() {
    let r = verify(&event_first_problem(), &proto("listen-to-yourself"));
    assert_eq!(r.verdict, Verdict::Verified, "{:?}", r.reasons);
    assert_eq!(prop(&r, PropId::Liv02).verdict, Verdict::Verified);
    assert_eq!(prop(&r, PropId::Inv06).verdict, Verdict::Verified);
}

/// AC-03: dual write shows a lost event (commit, crash) and a ghost event (publish, rollback).
#[test]
fn ac03_dual_write_loss_and_ghost_counterexamples() {
    let p = db_first_problem();
    let loss = verify(&p, &proto("dual-write-db-first"));
    let lasso = trace_actions(&loss, PropId::Liv01);
    assert!(lasso.iter().any(|a| a.contains("DB_COMMIT commits")));
    assert!(lasso.iter().any(|a| a.contains("CRASH")));

    let ghost = verify(&p, &proto("dual-write-publish-first"));
    assert_eq!(prop(&ghost, PropId::Inv01).verdict, Verdict::Rejected);
    let t = trace_actions(&ghost, PropId::Inv01);
    assert!(t.iter().any(|a| a.contains("PUBLISH accepted")));
    assert!(t.last().unwrap().contains("PUBLISH accepted"));
}

/// AC-04: staged event, commit, crash before release: the fenced resolver releases it;
/// the discard-on-timeout variant is rejected.
#[test]
fn ac04_commit_gated_recovery_and_unsafe_expiry() {
    let p = db_first_problem();
    let safe = verify(&p, &proto("commit-gated"));
    assert_eq!(safe.verdict, Verdict::Verified, "{:?}", safe.reasons);

    // The crash-before-release state is reachable and the resolver can release from it.
    let g = explore(&p, &proto("commit-gated"), p.limits.max_states);
    let recovered = g.states.iter().enumerate().any(|(i, s)| {
        let d = &s.durable[0];
        d.authorized
            && d.staged
            && s.crashes == 1
            && g.edges[i]
                .iter()
                .any(|&(l, _)| g.labels[l as usize].contains("commit evidence found -> RELEASE"))
    });
    assert!(recovered);

    let unsafe_ = verify(&p, &proto("commit-gated-timeout-discard"));
    assert_eq!(unsafe_.verdict, Verdict::Rejected);
    let t = trace_actions(&unsafe_, PropId::Inv03);
    assert!(t.iter().any(|a| a.contains("DISCARD")));
}

/// AC-05: a rolled-back commit never leaves a visible event.
#[test]
fn ac05_rollback_leaves_no_visible_event() {
    let p = db_first_problem();
    assert!(p.failures.db_rollback);
    for id in ["outbox", "commit-gated", "cdc-reconstruction"] {
        let r = verify(&p, &proto(id));
        assert_eq!(prop(&r, PropId::Inv01).verdict, Verdict::Verified, "{id}");
    }
}

/// AC-06: lost ACKs cause multiple physical publications; atomic dedup keeps N <= 1.
#[test]
fn ac06_lost_ack_duplicates_and_atomic_dedup() {
    let p = db_first_problem();
    let g = explore(&p, &proto("outbox"), p.limits.max_states);
    assert!(
        g.states
            .iter()
            .any(|s| s.durable.iter().any(|d| d.published >= 2))
    );
    assert_eq!(verify(&p, &proto("outbox")).verdict, Verdict::Verified);

    let no_dedup = verify(&p, &proto("outbox-no-dedup"));
    assert_eq!(prop(&no_dedup, PropId::Inv04).verdict, Verdict::Rejected);
}

/// AC-07: two commands of 60 against stock 100: check-then-act over-allocates;
/// in-transaction check and expected-version append do not.
#[test]
fn ac07_concurrent_over_allocation() {
    let p = event_first_problem();
    for id in ["outbox-unchecked", "listen-to-yourself-unchecked"] {
        let r = verify(&p, &proto(id));
        assert_eq!(prop(&r, PropId::Inv08).verdict, Verdict::Rejected, "{id}");
    }
    for id in ["outbox", "listen-to-yourself", "commit-gated"] {
        let r = verify(&p, &proto(id));
        assert_eq!(prop(&r, PropId::Inv08).verdict, Verdict::Verified, "{id}");
    }
}

/// AC-08: identical retained history requiring different events is ambiguous.
#[test]
fn ac08_ambiguous_reconstruction_rejected() {
    let domain = [
        ("status: pending -> confirmed", vec!["OrderConfirmed"]),
        ("status: pending -> cancelled", vec!["OrderCancelled"]),
        (
            "status: pending -> confirmed",
            vec!["OrderConfirmed", "LoyaltyPointsGranted"],
        ),
    ];
    let err = check_reconstruction(&domain).unwrap_err();
    assert_eq!((err.first_transaction, err.second_transaction), (0, 2));
    assert!(check_reconstruction(&domain[..2]).is_ok());
}

/// AC-09: change history deleted before publication is rejected with a counterexample.
#[test]
fn ac09_unsafe_history_retention() {
    let p = db_first_problem();
    assert_eq!(
        verify(&p, &proto("cdc-reconstruction")).verdict,
        Verdict::Verified
    );
    let r = verify(&p, &proto("cdc-unsafe-retention"));
    assert_eq!(prop(&r, PropId::Inv03).verdict, Verdict::Rejected);
    assert!(
        trace_actions(&r, PropId::Inv03)
            .last()
            .unwrap()
            .contains("EXPIRE UNPUBLISHED")
    );
}

/// AC-12: no candidate satisfies everything -> no admissible solution, reasons cited.
#[test]
fn ac12_no_valid_solution() {
    let mut p = db_first_problem();
    p.capabilities
        .insert(Capability::AtomicLocalTransaction, Tri::No);
    let run = keel::run(&p, &catalog::all());
    assert!(run.admissible.is_empty());
    for c in &run.candidates {
        assert_eq!(c.verdict, Verdict::Rejected, "{}", c.protocol.id);
        assert!(!c.reasons.is_empty());
    }
}

/// AC-13: reaching the state cap yields Inconclusive with bounds, never Verified.
#[test]
fn ac13_state_cap_is_inconclusive() {
    let mut p = db_first_problem();
    p.limits.max_states = 50;
    let r = verify(&p, &proto("outbox"));
    assert!(!r.exploration.complete);
    assert_eq!(r.exploration.states, 50);
    assert_eq!(r.verdict, Verdict::Inconclusive);
    assert!(r.properties.iter().all(|x| x.verdict != Verdict::Verified));
}

/// AC-16: progress that depends only on an unfair action (a client retry after a crash)
/// is a liveness violation; with a fair recovery worker it is not.
#[test]
fn ac16_liveness_depends_on_fair_recovery() {
    let p = db_first_problem();
    let mut no_relay = proto("outbox");
    no_relay.id = "outbox-without-relay".into();
    no_relay
        .workers
        .retain(|w| !matches!(w, Worker::OutboxRelay { .. }));
    let r = verify(&p, &no_relay);
    assert_eq!(prop(&r, PropId::Inv03).verdict, Verdict::Verified);
    assert_eq!(prop(&r, PropId::Liv01).verdict, Verdict::Rejected);
    assert!(
        r.assumptions
            .iter()
            .any(|a| a.contains("At most 1 application crash"))
    );
}

// ---------------------------------------------------------------- checker properties

#[test]
fn unknown_capability_is_conditional_not_verified() {
    let mut p = event_first_problem();
    p.capabilities.remove(&Capability::ConditionalAppend);
    let r = verify(&p, &proto("listen-to-yourself"));
    assert_eq!(r.verdict, Verdict::Conditional);
}

#[test]
fn disallowed_authority_is_rejected() {
    let mut p = event_first_problem();
    p.allowed_authorities = vec![keel::spec::Authority::Database];
    let r = verify(&p, &proto("listen-to-yourself"));
    assert_eq!(r.verdict, Verdict::Rejected);
}

#[test]
fn safety_counterexamples_are_shortest() {
    // The INV-03 violation of dual write needs exactly one step: commit without a record.
    let r = verify(&db_first_problem(), &proto("dual-write-db-first"));
    assert_eq!(trace_actions(&r, PropId::Inv03).len(), 2); // initial + one step
}

#[test]
fn deterministic_results_and_json_round_trip() {
    let p = db_first_problem();
    let a = serde_json::to_string(&keel::run(&p, &catalog::all())).unwrap();
    let b = serde_json::to_string(&keel::run(&p, &catalog::all())).unwrap();
    assert_eq!(a, b);

    let text = serde_json::to_string(&p).unwrap();
    let back: Problem = serde_json::from_str(&text).unwrap();
    assert_eq!(back, p);
    let c = serde_json::to_string(&keel::run(&back, &catalog::all())).unwrap();
    assert_eq!(a, c);
}

#[test]
fn invalid_input_is_reported() {
    let mut p = db_first_problem();
    p.allowed_authorities.clear();
    p.domain.quantities = vec![0, 1, 2, 3];
    p.schema = "other".into();
    let errors = p.validate().unwrap_err();
    assert_eq!(errors.len(), 4, "{errors:?}");
}

#[test]
fn reference_cases_meet_the_state_budget_target() {
    // NFR-03: reference cases stay well under 10,000 reachable states.
    for p in [db_first_problem(), event_first_problem()] {
        for proto in catalog::all() {
            let r = verify(&p, &proto);
            assert!(
                r.exploration.complete && r.exploration.states <= 10_000,
                "{}",
                proto.id
            );
        }
    }
}
