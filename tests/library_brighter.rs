//! Brighter 10.8.2's transactional outbox (BrighterCommand/Brighter tag 10.8.2, commit d79d5cd7),
//! PostgreSQL outbox, RabbitMQ async transport and TimedOutboxSweeper, modeled from the code in
//! `validation/library/brighter/` with Keel's vocabulary frozen: nothing in `src/` was changed
//! for the model. Each asserted hypothesis cites the library or a bench test;
//! batch_items_isolated and single_instance(outbox_relay) are contradicted by the code and by
//! bench tests (`validation/library/brighter/bench`); fair_progress has no source. No
//! documented loss on this path, so no exception.
//!
//! After the study, out of the freeze: INV-14 (a confirmed message stays held by the broker
//! until a consumer takes it), added because of Brighter's transient default, and checked here
//! with broker_keeps_accepted contradicted by that default. This keeps the verdict that
//! `validation/library/brighter/REPORT.md` reports.

use keel::ablation::{Cause, JudgedProperty, Judgement, Need, Support, judge};
use keel::hypotheses::{Component, Hypothesis};
use keel::protocol::Protocol;
use keel::spec::Problem;
use keel::verify::{Counterexample, PropId, Verdict};
use serde_json::Value;

const PIN: &str = "BrighterCommand/Brighter@d79d5cd70fe830d061f382ad5c416056c055d304:";
const STOP: &str = "BATCH: a record that fails at every pass enters the outbox relay's batch; the pass stops at it, and no record of the batch advances";

fn brighter() -> (Problem, Protocol) {
    let p: Problem = serde_json::from_str(include_str!(
        "../validation/library/brighter/brighter.problem.json"
    ))
    .expect("valid problem");
    let d: Value = serde_json::from_str(include_str!(
        "../validation/library/brighter/brighter.design.json"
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
    let (p, d) = brighter();
    assert!(p.validate().is_ok(), "{:?}", p.validate());
    assert!(p.exceptions.is_empty(), "no documented loss on this path");
    assert_eq!(d.batched, vec![Component::OutboxRelay]);
    for h in &p.assumes {
        let key = format!("assumes.{}", h.key());
        assert!(
            p.evidence.get(&key).is_some_and(|s| !s.is_empty()),
            "{} is asserted without a source",
            h.key()
        );
    }
    let all = p
        .evidence
        .values()
        .chain(d.evidence.values())
        .chain(p.contradicted_by.values())
        .flatten();
    for e in all {
        if e.source.contains("Brighter/") {
            assert!(e.source.starts_with(PIN), "{}", e.source);
        }
    }
}

/// Keel's own finding, with the vocabulary frozen: without batch_items_isolated a record that
/// fails at every pass stops the batch. The citations of the read loop contradict it, so
/// LIV-01 is REJECTED with that trace. Nothing documented ends it: no `until`.
#[test]
fn keel_rejects_eventual_publication_on_the_unisolated_batch_read() {
    let (p, d) = brighter();
    let j = judge(&p, &d);
    assert_eq!(j.verdict, Verdict::Rejected, "{:?}", j.reasons);
    let liv01 = property(&j, PropId::Liv01);
    assert_eq!(liv01.verdict, Verdict::Rejected, "{}", liv01.detail);
    assert_eq!(liv01.cause, Cause::ContradictedPremise);
    assert!(
        liv01.detail.contains("RelationDatabaseOutbox.cs:1697-1712"),
        "{}",
        liv01.detail
    );
    assert!(
        trace(liv01.counterexample.as_ref())
            .iter()
            .any(|a| a == STOP)
    );
    match &liv01.counterexample {
        Some(Counterexample::Liveness { until, .. }) => assert!(until.is_empty(), "{until:?}"),
        other => panic!("{other:?}"),
    }
    // The only REJECTED property: the others that fail are UNKNOWN, on premises Keel does not
    // model (several relays for INV-03, the broker's own loss for INV-14).
    let rejected: Vec<&str> = j
        .properties
        .iter()
        .filter(|x| x.verdict == Verdict::Rejected)
        .map(|x| x.property.code())
        .collect();
    assert_eq!(rejected, ["LIV-01"]);
}

/// Without the contradiction, Keel names the premise itself: needed, unsourced, with the trace.
/// This is what pointed the bench at the read loop.
#[test]
fn without_the_citations_the_stopped_batch_is_an_unsourced_premise() {
    let (mut p, d) = brighter();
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
    assert!(
        trace(premise.counterexample.as_ref())
            .iter()
            .any(|a| a == STOP)
    );
}

/// Several sweepers, and ClearOutbox beside them: Keel does not model several relays, so the
/// publication gap is UNKNOWN on a contradicted premise, not VERIFIED. The bench answers it:
/// nothing lost, every message sent twice.
#[test]
fn several_senders_leave_the_publication_gap_unknown() {
    let (p, d) = brighter();
    let j = judge(&p, &d);
    let inv03 = property(&j, PropId::Inv03);
    assert_eq!(inv03.verdict, Verdict::Unknown, "{}", inv03.detail);
    assert_eq!(inv03.cause, Cause::ContradictedPremise);
    assert!(
        inv03.detail.contains("InMemoryLock.cs:31-33"),
        "{}",
        inv03.detail
    );
}

/// Database-first visibility and the materialization gap rest on cited code: VERIFIED. The
/// liveness of the database side waits on fair_progress.
#[test]
fn safety_is_verified_on_cited_code_and_fair_progress_stays_unsourced() {
    let (p, d) = brighter();
    let j = judge(&p, &d);
    for id in [PropId::Inv05, PropId::Inv06] {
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

/// INV-14, added after Brighter: messages are transient and the exchange is not durable by
/// default, so a broker restart drops messages the outbox already marked dispatched (bench
/// test broker-restart). Keel has no trace of a broker losing a confirmed message: the
/// premise, broker_keeps_accepted, is not modeled, and contradicted it gives UNKNOWN with its
/// citation, never VERIFIED.
#[test]
fn a_transient_default_leaves_the_held_message_unknown_on_a_contradicted_premise() {
    let (p, d) = brighter();
    assert!(p.requirements.broker_holds_confirmed);
    let j = judge(&p, &d);
    let inv14 = property(&j, PropId::Inv14);
    assert_eq!(inv14.verdict, Verdict::Unknown, "{}", inv14.detail);
    assert_eq!(inv14.cause, Cause::ContradictedPremise);
    assert!(
        inv14
            .detail
            .contains("RmqMessagingGatewayConnection.cs:61-64"),
        "{}",
        inv14.detail
    );

    // Without the citations, the premise is still there, unsourced: CONDITIONAL on it.
    let (mut p, d) = brighter();
    p.contradicted_by.remove(&Hypothesis::BrokerKeepsAccepted);
    let inv14 = property(&judge(&p, &d), PropId::Inv14).clone();
    assert_eq!(inv14.verdict, Verdict::Conditional, "{}", inv14.detail);
    assert_eq!(inv14.cause, Cause::UnsourcedPremise);
    assert!(
        inv14.detail.contains("broker_keeps_accepted"),
        "{}",
        inv14.detail
    );
}

/// PR #4725 (open, BrighterCommand/Brighter@908de745) adds a MaxAge per publication: a sweep
/// leaves out, in SQL, an undispatched message older than it, and the archiver moves it to its
/// archive provider and notifies it. Modeled as an expiry that does not wait for the send (the
/// worst of its ends: NullOutboxArchiveProvider only deletes), and declared as an exception
/// on both properties it touches, LIV-01 and INV-03, since it is one documented, optional and
/// notified behavior. LIV-01 stays REJECTED on the stopped batch, and the counterexample now
/// says what ends it in the real system; INV-03 is what it is without the expiry, UNKNOWN on
/// several senders.
#[test]
fn a_max_age_would_bound_the_stopped_batch_as_a_documented_loss() {
    let (p, d) = brighter();
    let mut p = serde_json::to_value(p).unwrap();
    let mut d = serde_json::to_value(d).unwrap();
    d["workers"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"worker": "outbox_cleanup", "require_sent": false}));
    let expiry = |property: &str| {
        serde_json::json!({
            "property": property,
            "behavior": "expiry_before_done",
            "description": "with PR #4725, a sweep leaves out an undispatched message older than its publication's MaxAge, and the archiver removes it",
            "sources": [{
                "source": "BrighterCommand/Brighter@908de745:src/Paramore.Brighter/Publication.cs",
                "line": 115, "end_line": 128,
                "quote": "The age after which a sweep leaves an undispatched message on this publication's"
            }]
        })
    };
    p["exceptions"] = serde_json::json!([expiry("LIV-01"), expiry("INV-03")]);
    let p: Problem = serde_json::from_value(p).unwrap();
    let d: Protocol = serde_json::from_value(d).unwrap();
    assert!(p.validate().is_ok(), "{:?}", p.validate());
    let j = judge(&p, &d);
    let liv01 = property(&j, PropId::Liv01);
    assert_eq!(liv01.verdict, Verdict::Rejected, "{}", liv01.detail);
    assert_eq!(liv01.cause, Cause::ContradictedPremise);
    match &liv01.counterexample {
        Some(Counterexample::Liveness { until, .. }) => {
            assert!(until.iter().any(|u| u.contains("MaxAge")), "{until:?}")
        }
        other => panic!("{other:?}"),
    }
    let inv03 = property(&j, PropId::Inv03);
    assert_eq!(inv03.verdict, Verdict::Unknown, "{}", inv03.detail);
    assert_eq!(inv03.cause, Cause::ContradictedPremise);
    assert!(
        inv03
            .exceptions
            .iter()
            .any(|x| x.behavior == "expiry_before_done")
    );

    // Excepted on LIV-01 alone, the same behavior would reject INV-03: the loss it accepts.
    let mut p = p;
    p.exceptions.retain(|x| x.property == PropId::Liv01);
    assert_eq!(
        property(&judge(&p, &d), PropId::Inv03).verdict,
        Verdict::Rejected
    );
}
