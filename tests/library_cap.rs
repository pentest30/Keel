//! CAP v10.1.0's publish path (dotnetcore/CAP tag v10.1.0, commit 601a52ac), modeled from the
//! code in `validation/library/cap/`. Each asserted hypothesis cites the library; the others
//! are contradicted by the library or by a bench test (`validation/library/cap/bench`), or have
//! no source. This keeps the verdict that `validation/library/cap/REPORT.md` reports.

use keel::ablation::{Cause, JudgedProperty, Judgement, Need, Support, judge};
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

/// INV-03 fails with every hypothesis asserted: under the default options CAP does not await
/// the broker's confirmation (AMQP's behavior without publisher confirms; bench test
/// broker-nacks). LIV-01 fails that way too, and through the documented give-up and expiry;
/// those three are declared as exceptions of LIV-01, so its verdict comes from what is left.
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

    assert!(inv03.exceptions.is_empty());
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
}

/// LIV-01's documented exceptions, each with its source: the give-up after FailedRetryCount
/// and the expiry of Failed rows (configuration.md), the send without confirmation by default
/// (rabbitmq.md:55, AMQP without publisher confirms).
#[test]
fn liv01_is_checked_without_its_documented_exceptions() {
    let (p, d) = cap();
    let j = judge(&p, &d);
    let liv01 = property(&j, PropId::Liv01);
    let applied: Vec<&str> = liv01
        .exceptions
        .iter()
        .map(|x| x.behavior.as_str())
        .collect();
    assert_eq!(
        applied,
        ["relay_gives_up", "expiry_before_done", "relay_unconfirmed"]
    );
    for x in &liv01.exceptions {
        assert_eq!(x.support, Support::Sourced, "{}", x.behavior);
    }
    let expiry = liv01
        .exceptions
        .iter()
        .find(|x| x.behavior == "expiry_before_done")
        .unwrap();
    assert!(
        expiry
            .sources
            .iter()
            .any(|e| e.source.ends_with("configuration.md") && e.line == Some(192)),
        "{:?}",
        expiry.sources
    );
    // The exceptions are LIV-01's: INV-03 still sees the unconfirmed send.
    assert!(property(&j, PropId::Inv03).exceptions.is_empty());
}

/// The defect of dotnetcore/CAP#1827, found by Keel itself on the real model: once the
/// documented losses are exceptions, LIV-01 needs batch_items_isolated. Without a source,
/// it is a needed premise with the trace it excludes: the rows are committed, a record that
/// fails enters the batch, and no row is sent again.
#[test]
fn keel_finds_the_stopped_batch_as_a_needed_premise() {
    let (mut p, d) = cap();
    p.contradicted_by.remove(&Hypothesis::BatchItemsIsolated);
    let j = judge(&p, &d);
    let liv01 = property(&j, PropId::Liv01);
    let premise = liv01
        .premises
        .iter()
        .find(|x| x.hypotheses == [Hypothesis::BatchItemsIsolated])
        .unwrap_or_else(|| panic!("{:?}", liv01.premises));
    assert_eq!(premise.need, Need::Needed);
    assert_eq!(premise.support, Support::Unsourced);
    let trace = match &premise.counterexample {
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
    // Found without the documented losses: in CAP, the row stays stuck only until it
    // expires. The give-up cannot end it (the relay is stopped), nor the unconfirmed send.
    let until = match &premise.counterexample {
        Some(Counterexample::Liveness { until, .. }) => until.clone(),
        _ => unreachable!(),
    };
    assert_eq!(until.len(), 1, "{until:?}");
    assert!(until[0].starts_with("expiry_before_done: "), "{until:?}");
    assert!(until[0].contains("FailedMessageExpiredAfter"), "{until:?}");
    assert!(until[0].contains("configuration.md:192-196"), "{until:?}");
    // LIV-01 also rests on single_instance(outbox_cleanup), which the code contradicts and
    // Keel does not model: UNKNOWN rather than CONDITIONAL.
    assert_eq!(liv01.verdict, Verdict::Unknown, "{}", liv01.detail);
}

/// With the citations of IDataStorage.PostgreSql.cs:367-376 and IProcessor.NeedRetry.cs:
/// 110-122 in contradicted_by, the needed premise is contradicted: REJECTED, with the trace.
#[test]
fn keel_rejects_the_stopped_batch_once_the_code_contradicts_isolation() {
    let (p, d) = cap();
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

/// Without the exceptions, the documented losses hide the stopped batch: LIV-01 fails with
/// every hypothesis asserted, and the contradiction of batch_items_isolated changes nothing.
#[test]
fn without_the_exceptions_the_documented_losses_hide_the_stopped_batch() {
    let (mut p, d) = cap();
    p.exceptions.clear();
    let liv01 = property(&judge(&p, &d), PropId::Liv01).clone();
    assert_eq!(liv01.verdict, Verdict::Rejected);
    assert_eq!(liv01.cause, Cause::EveryHypothesis);
    assert!(!actions(&liv01).contains(STOP));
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
