//! MassTransit v8.5.13's bus outbox (MassTransit/MassTransit tag v8.5.13, commit 42e28676),
//! EF Core with PostgreSQL and RabbitMQ, modeled from the code in
//! `validation/library/masstransit/`. Each asserted hypothesis cites the library or its
//! documentation; batch_process_isolated is contradicted by the code and a bench test
//! (`validation/library/masstransit/bench`); fair_progress has no source. No documented loss,
//! so no exception. This keeps the verdict that `validation/library/masstransit/REPORT.md`
//! reports.

use keel::ablation::{Cause, JudgedProperty, Judgement, Need, Support, judge};
use keel::hypotheses::{Component, Hypothesis};
use keel::protocol::Protocol;
use keel::spec::Problem;
use keel::verify::{Counterexample, PropId, Verdict};
use serde_json::Value;

const PIN: &str = "MassTransit/MassTransit@42e28676e3037acdf496b36b35b959bfe6318802:";
const STOP: &str = "BATCH: a record that fails at every processing enters the outbox relay's batch; the records the pass reaches after it do not advance";

fn masstransit() -> (Problem, Protocol) {
    let p: Problem = serde_json::from_str(include_str!(
        "../validation/library/masstransit/masstransit.problem.json"
    ))
    .expect("valid problem");
    let d: Value = serde_json::from_str(include_str!(
        "../validation/library/masstransit/masstransit.design.json"
    ))
    .unwrap();
    (p, serde_json::from_value(d).expect("valid design"))
}

fn property(j: &Judgement, id: PropId) -> &JudgedProperty {
    j.properties
        .iter()
        .find(|x| x.property == id)
        .unwrap_or_else(|| panic!("{} not judged", id.code()))
}

fn trace(cx: Option<&Counterexample>) -> Vec<String> {
    match cx {
        Some(Counterexample::Liveness { prefix, cycle, .. }) => prefix
            .iter()
            .chain(cycle.iter())
            .map(|s| s.action.clone())
            .collect(),
        Some(Counterexample::Safety { trace, .. }) => {
            trace.iter().map(|s| s.action.clone()).collect()
        }
        None => Vec::new(),
    }
}

#[test]
fn the_model_is_valid_pinned_and_every_asserted_hypothesis_has_a_source() {
    let (p, d) = masstransit();
    assert!(p.validate().is_ok(), "{:?}", p.validate());
    assert!(p.exceptions.is_empty(), "no documented loss on this path");
    assert_eq!(d.batched, vec![Component::OutboxRelay]);
    for h in &p.assumes {
        let key = format!("assumes.{}", h.key());
        let sources = p.evidence.get(&key);
        assert!(
            sources.is_some_and(|s| !s.is_empty()),
            "{} is asserted without a source",
            h.key()
        );
    }
    // Every citation of the library is pinned to the tag's commit.
    let all = p
        .evidence
        .values()
        .chain(d.evidence.values())
        .chain(p.contradicted_by.values())
        .flatten();
    for e in all {
        if e.source.contains("MassTransit/") {
            assert!(e.source.starts_with(PIN), "{}", e.source);
        }
    }
}

/// The head-of-line block: each pass locks the oldest outbox and stops at its first send
/// fault. With the citations in contradicted_by, LIV-01 is REJECTED with the trace. Nothing
/// documented ends it: no give-up, no expiry, so no `until`.
#[test]
fn keel_rejects_eventual_publication_on_the_oldest_outbox_lock() {
    let (p, d) = masstransit();
    let j = judge(&p, &d);
    assert_eq!(j.verdict, Verdict::Rejected, "{:?}", j.reasons);
    let liv01 = property(&j, PropId::Liv01);
    assert_eq!(liv01.verdict, Verdict::Rejected, "{}", liv01.detail);
    assert_eq!(liv01.cause, Cause::ContradictedPremise);
    assert!(
        liv01
            .detail
            .contains("PostgresLockStatementFormatter.cs:29"),
        "{}",
        liv01.detail
    );
    let t = trace(liv01.counterexample.as_ref());
    assert!(t.iter().any(|a| a == STOP), "{t:#?}");
    assert!(liv01.exceptions.is_empty());
    match &liv01.counterexample {
        Some(Counterexample::Liveness { until, .. }) => assert!(until.is_empty(), "{until:?}"),
        other => panic!("{other:?}"),
    }
    // The only property rejected.
    let rejected: Vec<&str> = j
        .properties
        .iter()
        .filter(|x| x.verdict == Verdict::Rejected)
        .map(|x| x.property.code())
        .collect();
    assert_eq!(rejected, ["LIV-01"]);
}

/// Without the contradiction, the premise shows as needed and unsourced, with its trace.
#[test]
fn without_the_citations_the_stopped_batch_is_an_unsourced_premise() {
    let (mut p, d) = masstransit();
    p.contradicted_by.clear();
    let j = judge(&p, &d);
    let liv01 = property(&j, PropId::Liv01);
    assert_eq!(liv01.verdict, Verdict::Conditional, "{}", liv01.detail);
    let premise = liv01
        .premises
        .iter()
        .find(|x| x.hypotheses == [Hypothesis::BatchProcessIsolated])
        .unwrap_or_else(|| panic!("{:?}", liv01.premises));
    assert_eq!(premise.need, Need::Needed);
    assert_eq!(premise.support, Support::Unsourced);
    assert!(
        trace(premise.counterexample.as_ref())
            .iter()
            .any(|a| a == STOP)
    );
}

/// The publication gap and database-first visibility rest only on cited premises: VERIFIED,
/// with what they depend on. The liveness of the database side waits on fair_progress.
#[test]
fn safety_is_verified_on_cited_code_and_fair_progress_stays_unsourced() {
    let (p, d) = masstransit();
    let j = judge(&p, &d);
    for id in [PropId::Inv03, PropId::Inv05, PropId::Inv06] {
        let x = property(&j, id);
        assert_eq!(x.verdict, Verdict::Verified, "{}: {}", id.code(), x.detail);
        assert!(
            x.depends_on
                .iter()
                .any(|d| d == "assumes.commit_errors_propagate"),
            "{}: {:?}",
            id.code(),
            x.depends_on
        );
    }
    assert!(
        property(&j, PropId::Inv03)
            .depends_on
            .iter()
            .any(|d| d == "assumes.single_instance(outbox_relay)")
    );
    for id in [PropId::Liv02, PropId::Liv05] {
        let x = property(&j, id);
        assert_eq!(
            x.verdict,
            Verdict::Conditional,
            "{}: {}",
            id.code(),
            x.detail
        );
        assert!(x.detail.contains("assumes.fair_progress"), "{}", x.detail);
    }
}
