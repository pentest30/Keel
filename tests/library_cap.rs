//! CAP v10.1.0's publish path (dotnetcore/CAP tag v10.1.0, commit 601a52ac), modeled from the
//! code in `validation/library/cap/`. Each asserted hypothesis cites the library; the others
//! are contradicted by the library or by a bench test (`validation/library/cap/bench`), or have
//! no source. This keeps the verdict that `validation/library/cap/REPORT.md` reports.

use keel::ablation::{Cause, JudgedProperty, Judgement, Need, Support, judge};
use keel::hypotheses::{Component, Hypothesis};
use keel::protocol::{Protocol, Worker};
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
/// several collectors (the code starts one per host).
#[test]
fn contradicted_premises_leave_materialization_unknown() {
    let (p, d) = cap();
    let j = judge(&p, &d);
    for id in [PropId::Inv06, PropId::Liv02] {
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
        p.contradicted_by
            .contains_key(&Hypothesis::SingleInstance(Component::OutboxCleanup))
    );
    // fair_progress has neither a source nor a contradiction: what the bench found is
    // batch_items_isolated (below).
    assert!(!p.contradicted_by.contains_key(&Hypothesis::FairProgress));
    let liv05 = property(&j, PropId::Liv05);
    assert_eq!(liv05.verdict, Verdict::Conditional, "{}", liv05.detail);
    assert_eq!(liv05.cause, Cause::UnsourcedPremise);
}

/// The defect of dotnetcore/CAP#1827, found by Keel itself: the retry pass is batched
/// (`design.batched`), and one record that fails at every pass stops the whole batch.
///
/// In the model as it stands, LIV-01 already fails with every hypothesis asserted (the
/// documented give-up and expiry, the unconfirmed send), which hides every other trace of
/// LIV-01. Set aside those three, as if CAP awaited confirmations, retried without limit and
/// expired only sent rows: LIV-01 then rests on batch_items_isolated alone.
fn cap_without_its_documented_losses() -> Protocol {
    let (_, mut d) = cap();
    d.workers = vec![
        Worker::OutboxRelay {
            ordered: false,
            positional: false,
            unconfirmed: false,
            gives_up: false,
        },
        Worker::OutboxCleanup { require_sent: true },
    ];
    d.evidence.clear();
    d
}

const STOP: &str = "BATCH: a record that fails at every pass enters the outbox relay's batch; the pass stops at it, and no record of the batch advances";

#[test]
fn the_design_declares_its_batched_retry_pass_and_the_bench_contradicts_isolation() {
    let (p, d) = cap();
    assert_eq!(d.batched, vec![Component::OutboxRelay]);
    assert!(d.evidence.contains_key("design.batched"));
    let cited: Vec<String> = p.contradicted_by[&Hypothesis::BatchItemsIsolated]
        .iter()
        .map(|e| {
            format!(
                "{}:{}-{}",
                e.source,
                e.line.unwrap_or(0),
                e.end_line.unwrap_or(0)
            )
        })
        .collect();
    for want in [
        "src/DotNetCore.CAP.PostgreSql/IDataStorage.PostgreSql.cs:367-376",
        "src/DotNetCore.CAP/Processor/IProcessor.NeedRetry.cs:110-122",
    ] {
        assert!(cited.iter().any(|c| c.ends_with(want)), "{cited:?}");
    }
    assert_eq!(judge(&p, &d).verdict, Verdict::Rejected);
}

/// Without a source, batch_items_isolated is a premise of LIV-01, with the trace it
/// excludes: the rows are committed, a record that fails enters the batch, and no row is
/// sent again. (LIV-01 is UNKNOWN rather than CONDITIONAL: it also rests on
/// single_instance(outbox_cleanup), which the code contradicts and Keel does not model.)
#[test]
fn keel_finds_the_stopped_batch_as_an_unsourced_premise() {
    let (mut p, _) = cap();
    p.contradicted_by.remove(&Hypothesis::BatchItemsIsolated);
    let d = cap_without_its_documented_losses();

    let j = judge(&p, &d);
    let liv01 = property(&j, PropId::Liv01);
    assert_eq!(liv01.verdict, Verdict::Unknown, "{}", liv01.detail);
    assert!(
        liv01.detail.contains("single_instance(outbox_cleanup)"),
        "{}",
        liv01.detail
    );
    let premise = liv01
        .premises
        .iter()
        .find(|x| x.hypotheses == [Hypothesis::BatchItemsIsolated])
        .unwrap_or_else(|| panic!("{:?}", liv01.premises));
    assert_eq!(premise.need, Need::Needed);
    assert_eq!(premise.support, Support::Unsourced);

    // The counterexample: verified under the problem as written, which does not assert it.
    assert!(!p.assumes.contains(&Hypothesis::BatchItemsIsolated));
    let r = keel::verify::verify(&p, &d);
    let x = r.properties.iter().find(|x| x.id == PropId::Liv01).unwrap();
    assert_eq!(x.verdict, Verdict::Rejected, "{}", x.detail);
    let trace = match &x.counterexample {
        Some(Counterexample::Liveness { prefix, cycle, .. }) => prefix
            .iter()
            .chain(cycle.iter())
            .map(|s| s.action.as_str())
            .collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    let stop = trace
        .iter()
        .position(|a| *a == STOP)
        .unwrap_or_else(|| panic!("{trace:#?}"));
    assert!(
        trace[..stop]
            .iter()
            .any(|a| a.contains("DB_COMMIT commits")),
        "{trace:#?}"
    );
    assert!(
        !trace[stop..].iter().any(|a| a.contains("RELAY")),
        "{trace:#?}"
    );
}

/// With the citations of IDataStorage.PostgreSql.cs:367-376 and IProcessor.NeedRetry.cs:
/// 110-122 in contradicted_by, the needed premise is contradicted: REJECTED, with the trace.
#[test]
fn keel_rejects_the_stopped_batch_once_the_code_contradicts_isolation() {
    let (p, _) = cap();
    let d = cap_without_its_documented_losses();
    let j = judge(&p, &d);
    assert_eq!(j.verdict, Verdict::Rejected, "{:?}", j.reasons);
    let liv01 = property(&j, PropId::Liv01);
    assert_eq!(liv01.verdict, Verdict::Rejected, "{}", liv01.detail);
    assert_eq!(liv01.cause, Cause::ContradictedPremise);
    assert!(
        liv01.detail.contains("IDataStorage.PostgreSql.cs:367-376"),
        "{}",
        liv01.detail
    );
    assert!(actions(liv01).contains(STOP), "{}", actions(liv01));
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
