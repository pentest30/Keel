//! CAP v10.1.0's publish path (dotnetcore/CAP tag v10.1.0, commit 601a52ac), modeled from the
//! code in `validation/library/cap/`. Each asserted hypothesis cites the library; the others
//! are contradicted by the library or by a bench test (`validation/library/cap/bench`), or have
//! no source. This keeps the verdict that `validation/library/cap/REPORT.md` reports.

use keel::ablation::{Cause, JudgedProperty, Judgement, judge};
use keel::hypotheses::{Component, Hypothesis};
use keel::protocol::Protocol;
use keel::spec::Problem;
use keel::verify::{Counterexample, PropId, Verdict};
use serde_json::Value;

fn cap() -> (Problem, Protocol) {
    let p: Problem =
        serde_json::from_str(include_str!("../validation/library/cap/cap.problem.json"))
            .expect("valid problem");
    let d: Value =
        serde_json::from_str(include_str!("../validation/library/cap/cap.design.json")).unwrap();
    (p, serde_json::from_value(d).expect("valid design"))
}

fn property(j: &Judgement, id: PropId) -> &JudgedProperty {
    j.properties
        .iter()
        .find(|x| x.property == id)
        .unwrap_or_else(|| panic!("{} not judged", id.code()))
}

fn actions(p: &JudgedProperty) -> String {
    match &p.counterexample {
        Some(Counterexample::Safety { trace, .. }) => trace
            .iter()
            .map(|s| s.action.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        Some(Counterexample::Liveness { prefix, cycle, .. }) => prefix
            .iter()
            .chain(cycle.iter())
            .map(|s| s.action.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        None => String::new(),
    }
}

#[test]
fn the_model_is_valid_and_every_hypothesis_it_asserts_has_a_source() {
    let (p, _) = cap();
    assert!(p.validate().is_ok(), "{:?}", p.validate());
    for h in &p.assumes {
        assert!(
            p.evidence.contains_key(&format!("assumes.{}", h.key())),
            "{} is asserted without a source",
            h.key()
        );
    }
}

/// Both rejections hold with every hypothesis asserted: they are the code's behavior under its
/// default options, not a missing premise. The bench reproduces each (broker-nacks,
/// failed-row-expires, broker-down-gives-up). All three are documented or AMQP behavior; the
/// defect is elsewhere: with PublishConfirms true, a nack is still recorded as a success.
#[test]
fn cap_loses_events_with_every_hypothesis_asserted() {
    let (p, d) = cap();
    let j = judge(&p, &d);
    assert_eq!(j.verdict, Verdict::Rejected, "{:?}", j.reasons);

    let inv03 = property(&j, PropId::Inv03);
    assert_eq!(inv03.verdict, Verdict::Rejected);
    assert_eq!(inv03.cause, Cause::EveryHypothesis);
    assert!(
        actions(inv03).contains("no confirmation awaited: the broker drops it, row marked sent"),
        "{}",
        actions(inv03)
    );

    let liv01 = property(&j, PropId::Liv01);
    assert_eq!(liv01.verdict, Verdict::Rejected);
    assert_eq!(liv01.cause, Cause::EveryHypothesis);
}

/// What rests on a contradicted premise Keel does not model is UNKNOWN, with its citation:
/// several collectors (the code starts one per host) and one unreadable row that stops every
/// retry (bench test poison-row).
#[test]
fn contradicted_premises_leave_materialization_unknown() {
    let (p, d) = cap();
    let j = judge(&p, &d);
    for id in [PropId::Inv06, PropId::Liv02, PropId::Liv05] {
        let x = property(&j, id);
        assert_eq!(x.verdict, Verdict::Unknown, "{}: {}", id.code(), x.detail);
        assert_eq!(x.cause, Cause::ContradictedPremise, "{}", id.code());
    }
    assert!(
        property(&j, PropId::Inv06)
            .detail
            .contains("IProcessingServer.Cap.cs:95-103"),
        "{}",
        property(&j, PropId::Inv06).detail
    );
    assert!(
        property(&j, PropId::Liv05)
            .detail
            .contains("bench/Program.cs:196-233"),
        "{}",
        property(&j, PropId::Liv05).detail
    );
    assert!(
        p.contradicted_by
            .contains_key(&Hypothesis::SingleInstance(Component::OutboxCleanup))
    );
    assert!(p.contradicted_by.contains_key(&Hypothesis::FairProgress));
}

#[test]
fn database_first_visibility_is_verified_on_cited_code() {
    let (p, d) = cap();
    let j = judge(&p, &d);
    let inv05 = property(&j, PropId::Inv05);
    assert_eq!(inv05.verdict, Verdict::Verified, "{}", inv05.detail);
    assert_eq!(inv05.cause, Cause::Sourced);
    assert!(
        inv05
            .depends_on
            .iter()
            .any(|x| x == "assumes.commit_errors_propagate"),
        "{:?}",
        inv05.depends_on
    );
}
