//! A pass that processes a batch of records (`design.batched`), and the two hypotheses that
//! say what one failing record does to it.
//!
//! - `batch_read_isolated`: a record that cannot be read does not fail the read of its
//!   batch. Without it, Keel takes the worst case: a record that fails at every pass enters
//!   the batch, the pass stops at it each time, and no record of the batch advances. This
//!   is the mechanism of dotnetcore/CAP#1827 (`tests/library_cap.rs`), here on the catalog's
//!   outbox.
//! - `batch_process_isolated`: an item whose processing fails does not stop the items after
//!   it. Without it, a record that fails at every processing enters the batch, and the
//!   records the pass reaches after it do not advance; the others still do. The read order
//!   is not modeled, so any pending record may sort on either side.

use keel::catalog::{self, db_first_problem};
use keel::explore::explore;
use keel::hypotheses::{Component, Hypothesis};
use keel::protocol::Protocol;
use keel::spec::Problem;
use keel::verify::{CandidateReport, Counterexample, PropId, PropertyResult, Verdict, verify};
use serde_json::json;

const STOP: &str = "BATCH: a record that fails at every pass enters the outbox relay's batch; the pass stops at it, and no record of the batch advances";
const STALL: &str = "BATCH: a record that fails at every processing enters the outbox relay's batch; the records the pass reaches after it do not advance";
const BEHIND: &str = "sorts after the failing record";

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

/// Every hypothesis but `h`, with two decisions so the batch holds a row of another
/// operation.
fn all_but(h: Hypothesis) -> Problem {
    let mut p = db_first_problem();
    p.assumes.remove(&h);
    p.domain.quantities = vec![30, 30];
    p
}

#[test]
fn the_read_block_stops_the_whole_batch() {
    let p = all_but(Hypothesis::BatchReadIsolated);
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
fn the_process_block_stops_only_what_sorts_after_it() {
    let p = all_but(Hypothesis::BatchProcessIsolated);
    let d = batched("outbox", &[Component::OutboxRelay]);
    let r = verify(&p, &d);

    let liv01 = prop(&r, PropId::Liv01);
    assert_eq!(liv01.verdict, Verdict::Rejected, "{}", liv01.detail);
    let trace = actions(liv01);
    let stall = trace
        .iter()
        .position(|a| a == STALL)
        .unwrap_or_else(|| panic!("{trace:#?}"));
    assert!(
        trace[stall..]
            .iter()
            .any(|a| a.ends_with(&format!("{BEHIND} in the outbox relay's batch"))),
        "{trace:#?}"
    );
    assert!(!trace.iter().any(|a| a == STOP), "{trace:#?}");

    // The records before the failing one keep advancing: in some run, one operation is
    // published while the relay is stalled and the other operation's row is behind.
    let g = explore(&p, &d, p.limits.max_states);
    assert!(g.complete);
    let relay = Component::OutboxRelay;
    let found = g.states.iter().zip(&g.edges).any(|(a, es)| {
        a.is_stalled(relay)
            && es.iter().any(|&(l, t)| {
                let b = &g.states[t as usize];
                g.labels[l as usize].contains("RELAY")
                    && (0..2).any(|f| {
                        b.durable[f].published > a.durable[f].published && a.is_behind(relay, 1 - f)
                    })
            })
    });
    assert!(found, "no op published while the other is behind");
}

/// The mechanism is general: a batched consumer under the read block never applies the
/// effect.
#[test]
fn a_batched_consumer_stops_the_consumer_effect() {
    let p = all_but(Hypothesis::BatchReadIsolated);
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

/// Under the process block, a batched consumer holds the copies that sort after the
/// failing one: their effect never happens.
#[test]
fn a_batched_consumer_holds_only_the_items_behind() {
    let p = all_but(Hypothesis::BatchProcessIsolated);
    let r = verify(&p, &batched("outbox", &[Component::Consumer]));
    let liv03 = prop(&r, PropId::Liv03);
    assert_eq!(liv03.verdict, Verdict::Rejected, "{}", liv03.detail);
    let trace = actions(liv03);
    assert!(
        trace.iter().any(|a| a.starts_with(
            "BATCH: a record that fails at every processing enters the consumer's batch"
        )),
        "{trace:#?}"
    );
    assert!(
        trace
            .iter()
            .any(|a| a.ends_with(&format!("{BEHIND} in the consumer's batch"))),
        "{trace:#?}"
    );
    assert_eq!(prop(&r, PropId::Liv01).verdict, Verdict::Verified);
}

#[test]
fn with_isolation_the_batched_relay_keeps_its_verdict() {
    let p = db_first_problem();
    assert!(p.assumes.contains(&Hypothesis::BatchReadIsolated));
    assert!(p.assumes.contains(&Hypothesis::BatchProcessIsolated));
    let r = verify(&p, &batched("outbox", &[Component::OutboxRelay]));
    assert_eq!(r.verdict, Verdict::Verified, "{:?}", r.reasons);
    let liv01 = prop(&r, PropId::Liv01);
    for h in ["batch_read_isolated", "batch_process_isolated"] {
        assert!(
            liv01
                .depends_on
                .iter()
                .any(|d| *d == format!("assumes.{h}")),
            "{h}: {:?}",
            liv01.depends_on
        );
    }
}

/// A design that declares no batched pass needs neither hypothesis.
#[test]
fn without_a_batched_pass_the_hypotheses_do_not_apply() {
    let mut p = db_first_problem();
    p.assumes.remove(&Hypothesis::BatchReadIsolated);
    p.assumes.remove(&Hypothesis::BatchProcessIsolated);
    let d = batched("outbox", &[]);
    assert!(!Hypothesis::BatchReadIsolated.applies(&p, &d));
    assert!(!Hypothesis::BatchProcessIsolated.applies(&p, &d));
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
fn batched_and_the_hypotheses_round_trip_through_json() {
    let d = batched("outbox", &[Component::OutboxRelay]);
    let v = serde_json::to_value(&d).unwrap();
    assert_eq!(v["batched"], serde_json::json!(["outbox_relay"]));
    let back: Protocol = serde_json::from_value(v).unwrap();
    assert_eq!(back.batched, vec![Component::OutboxRelay]);
    // Left out when empty.
    let v = serde_json::to_value(batched("outbox", &[])).unwrap();
    assert!(v.get("batched").is_none());

    for (h, key) in [
        (Hypothesis::BatchReadIsolated, "batch_read_isolated"),
        (Hypothesis::BatchProcessIsolated, "batch_process_isolated"),
    ] {
        assert_eq!(Hypothesis::parse(key), Some(h));
        assert_eq!(h.key(), key);
    }
}

/// The old name was split in two: a problem that still uses it is refused with a message
/// naming the two new ones, wherever it appears.
#[test]
fn the_old_name_is_refused_with_the_new_ones() {
    let cite = json!([{"source": "src/relay.rs", "line": 3}]);
    let mut assumes = serde_json::to_value(db_first_problem()).unwrap();
    assumes["assumes"]
        .as_array_mut()
        .unwrap()
        .push(json!("batch_items_isolated"));
    let mut evidence = serde_json::to_value(db_first_problem()).unwrap();
    evidence["evidence"] = json!({"assumes.batch_items_isolated": cite});
    let mut contradicted = serde_json::to_value(db_first_problem()).unwrap();
    contradicted["contradicted_by"] = json!({"batch_items_isolated": cite});

    for (what, v) in [
        ("assumes", assumes),
        ("evidence", evidence),
        ("contradicted_by", contradicted),
    ] {
        let err = match serde_json::from_value::<Problem>(v) {
            Err(e) => e.to_string(),
            Ok(p) => p
                .validate()
                .err()
                .unwrap_or_else(|| panic!("{what}: accepted"))
                .join("; "),
        };
        // The refusal itself names both, not only a list of every known name.
        assert!(
            err.contains(
                "'batch_items_isolated' was split: batch_read_isolated (a record that cannot be read does not fail the read of its batch) and batch_process_isolated (an item whose processing fails does not stop the items after it)"
            ),
            "{what}: {err}"
        );
    }
}
