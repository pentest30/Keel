//! A pass that processes a batch of records (`design.batched`), and the hypothesis
//! `batch_items_isolated`: the failure of one record does not stop the others. Without it,
//! Keel takes the worst case: a record that fails at every pass enters the batch, the pass
//! stops at it each time, and no record of the batch advances. This is the mechanism of
//! dotnetcore/CAP#1827 (`tests/library_cap.rs`), here on the catalog's outbox.

use keel::catalog::{self, db_first_problem};
use keel::hypotheses::{Component, Hypothesis};
use keel::protocol::Protocol;
use keel::verify::{CandidateReport, Counterexample, PropId, PropertyResult, Verdict, verify};

const STOP: &str = "BATCH: a record that fails at every pass enters the outbox relay's batch; the pass stops at it, and no record of the batch advances";

fn batched(id: &str, components: &[Component]) -> Protocol {
    let mut d = catalog::get(id).unwrap_or_else(|| panic!("no protocol {id}"));
    d.batched = components.to_vec();
    d
}

fn prop(r: &CandidateReport, id: PropId) -> &PropertyResult {
    r.properties
        .iter()
        .find(|p| p.id == id)
        .unwrap_or_else(|| panic!("{} not checked", id.code()))
}

fn actions(p: &PropertyResult) -> Vec<String> {
    match &p.counterexample {
        Some(Counterexample::Safety { trace, .. }) => {
            trace.iter().map(|s| s.action.clone()).collect()
        }
        Some(Counterexample::Liveness { prefix, cycle, .. }) => prefix
            .iter()
            .chain(cycle.iter())
            .map(|s| s.action.clone())
            .collect(),
        None => Vec::new(),
    }
}

#[test]
fn without_isolation_one_failing_record_stops_the_whole_batch() {
    let mut p = db_first_problem();
    p.assumes.remove(&Hypothesis::BatchItemsIsolated);
    // Two decisions, so the batch holds a row of another operation.
    p.domain.quantities = vec![30, 30];
    let r = verify(&p, &batched("outbox", &[Component::OutboxRelay]));

    let liv01 = prop(&r, PropId::Liv01);
    assert_eq!(liv01.verdict, Verdict::Rejected, "{}", liv01.detail);
    let trace = actions(liv01);
    let stop = trace
        .iter()
        .position(|a| a == STOP)
        .unwrap_or_else(|| panic!("{trace:#?}"));
    // Both rows are committed before the failing record enters the batch, and neither is
    // sent afterwards.
    assert!(
        trace[..stop]
            .iter()
            .filter(|a| a.contains("DB_COMMIT commits"))
            .count()
            == 2,
        "{trace:#?}"
    );
    assert!(
        !trace[stop..].iter().any(|a| a.contains("RELAY")),
        "{trace:#?}"
    );
    assert_eq!(r.verdict, Verdict::Rejected);
}

#[test]
fn with_isolation_the_batched_relay_keeps_its_verdict() {
    let p = db_first_problem();
    assert!(p.assumes.contains(&Hypothesis::BatchItemsIsolated));
    let r = verify(&p, &batched("outbox", &[Component::OutboxRelay]));
    assert_eq!(r.verdict, Verdict::Verified, "{:?}", r.reasons);
    let liv01 = prop(&r, PropId::Liv01);
    assert!(
        liv01
            .depends_on
            .iter()
            .any(|d| d == "assumes.batch_items_isolated"),
        "{:?}",
        liv01.depends_on
    );
}

/// The mechanism is general: a batched consumer that stops never applies the effect.
#[test]
fn a_batched_consumer_stops_the_consumer_effect() {
    let mut p = db_first_problem();
    p.assumes.remove(&Hypothesis::BatchItemsIsolated);
    let r = verify(&p, &batched("outbox", &[Component::Consumer]));
    let liv03 = prop(&r, PropId::Liv03);
    assert_eq!(liv03.verdict, Verdict::Rejected, "{}", liv03.detail);
    assert!(
        actions(liv03).iter().any(|a| a
            .starts_with("BATCH: a record that fails at every pass enters the consumer's batch")),
        "{:#?}",
        actions(liv03)
    );
    // The relay is not batched: publication is not stopped.
    assert_eq!(prop(&r, PropId::Liv01).verdict, Verdict::Verified);
}

/// A design that declares no batched pass does not need the hypothesis.
#[test]
fn without_a_batched_pass_the_hypothesis_does_not_apply() {
    let mut p = db_first_problem();
    p.assumes.remove(&Hypothesis::BatchItemsIsolated);
    let d = batched("outbox", &[]);
    assert!(!Hypothesis::BatchItemsIsolated.applies(&p, &d));
    assert_eq!(verify(&p, &d).verdict, Verdict::Verified);
}

#[test]
fn batched_names_a_component_of_the_design() {
    let d = batched("outbox", &[Component::Handler]);
    let e = d.validate().unwrap_err();
    assert!(e.contains("request handler"), "{e}");
    let d = batched("outbox", &[Component::Projector]);
    let e = d.validate().unwrap_err();
    assert!(e.contains("does not have"), "{e}");
    assert!(
        batched("outbox", &[Component::OutboxRelay])
            .validate()
            .is_ok()
    );
}

#[test]
fn batched_and_the_hypothesis_round_trip_through_json() {
    let d = batched("outbox", &[Component::OutboxRelay]);
    let v = serde_json::to_value(&d).unwrap();
    assert_eq!(v["batched"], serde_json::json!(["outbox_relay"]));
    let back: Protocol = serde_json::from_value(v).unwrap();
    assert_eq!(back.batched, vec![Component::OutboxRelay]);
    // Left out when empty.
    let v = serde_json::to_value(batched("outbox", &[])).unwrap();
    assert!(v.get("batched").is_none());

    assert_eq!(
        Hypothesis::parse("batch_items_isolated"),
        Some(Hypothesis::BatchItemsIsolated)
    );
    assert_eq!(Hypothesis::BatchItemsIsolated.key(), "batch_items_isolated");
}
