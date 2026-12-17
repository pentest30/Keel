//! `message_ids_unique`: two distinct messages never share an id, or a write whose id is
//! already there fails its transaction.
//!
//! - Producer: without it, the commit of an operation whose outbox row has the id of
//!   another operation's row still in the outbox commits its decision and effect, and the
//!   insert of its row does nothing: nothing durable is left to publish from (INV-03).
//! - Consumer: without it, a copy whose id is another operation's, already recorded by an
//!   atomic dedup consumer, is taken for a duplicate and acknowledged without its effect
//!   (LIV-03).
//! - With one operation there is nothing to collide with: the hypothesis does not apply.

use keel::ablation::ablate;
use keel::catalog::{self, db_first_problem};
use keel::explore::explore;
use keel::hypotheses::Hypothesis;
use keel::model::Row;
use keel::protocol::{Dedup, Protocol};
use keel::spec::Problem;
use keel::verify::{CandidateReport, Counterexample, PropId, PropertyResult, Verdict, verify};

const H: Hypothesis = Hypothesis::MessageIdsUnique;

/// The producer label when operation `e` collides with operation `f` (`[A, D]` committed).
fn producer(e: usize, f: usize) -> String {
    format!(
        "op{}: DB_COMMIT commits [A, D]; its outbox row has op{}'s id: the insert does nothing, no row",
        e + 1,
        f + 1
    )
}

/// The consumer label when operation `e`'s copy collides with operation `f`'s record.
fn consumer(e: usize, f: usize) -> String {
    format!(
        "op{}: CONSUME: its id is op{}'s, already recorded: taken for a duplicate, ACK (no effect)",
        e + 1,
        f + 1
    )
}

fn is_producer(label: &str) -> bool {
    label.contains("DB_COMMIT commits [") && label.contains("'s id: the insert does nothing")
}

fn is_consumer(label: &str) -> bool {
    label.contains("CONSUME: its id is ") && label.contains("taken for a duplicate")
}

fn proto(id: &str) -> Protocol {
    catalog::get(id).unwrap_or_else(|| panic!("no protocol {id}"))
}

/// Two operations that both fit in stock, every hypothesis asserted: both commit, so
/// their ids can collide.
fn both_fit() -> Problem {
    let mut p = db_first_problem();
    p.name = "Two orders that both fit in stock".into();
    p.domain.quantities = vec![30, 30];
    p
}

fn without_it(mut p: Problem) -> Problem {
    p.assumes.remove(&H);
    p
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
fn the_hypothesis_is_named_and_modeled() {
    assert_eq!(H.key(), "message_ids_unique");
    assert_eq!(Hypothesis::parse("message_ids_unique"), Some(H));
    assert!(Hypothesis::ALL.contains(&H));
    assert_eq!(Hypothesis::ALL.len(), 34);
    assert!(H.modeled());
    assert_eq!(H.affects(), &[PropId::Inv03, PropId::Liv01, PropId::Liv03]);
    let back: Hypothesis = serde_json::from_value(serde_json::to_value(H).unwrap()).unwrap();
    assert_eq!(back, H);
    // Two operations and an outbox commit, or an atomic dedup consumer.
    let p = both_fit();
    assert!(H.applies(&p, &proto("outbox")));
    assert!(H.applies(&p, &proto("outbox-no-dedup")));
    assert!(H.applies(&p, &proto("cdc-reconstruction")));
    // No outbox commit and no dedup: nothing records an id.
    let mut d = proto("cdc-reconstruction");
    d.dedup = Dedup::None;
    assert!(!H.applies(&p, &d));
}

/// Every hypothesis but `message_ids_unique`, an outbox design, two operations that both
/// commit: the second commit's row has the first's id, the insert does nothing, and the
/// committed decision has nothing durable to publish from.
#[test]
fn a_colliding_outbox_row_is_dropped() {
    let p = without_it(both_fit());
    let d = proto("outbox");
    let r = verify(&p, &d);
    let inv03 = prop(&r, PropId::Inv03);
    assert_eq!(inv03.verdict, Verdict::Rejected, "{}", inv03.detail);
    let trace = actions(inv03);
    assert!(
        trace
            .iter()
            .any(|a| *a == producer(0, 1) || *a == producer(1, 0)),
        "{trace:#?}"
    );

    // On the whole graph: the collision happens only while the other operation's row is in
    // the outbox (not once cleanup deleted it), commits A and D, and leaves the operation's
    // own row as it was.
    let g = explore(&p, &d, p.limits.max_states);
    assert!(g.complete);
    let mut seen = 0;
    for (a, es) in g.states.iter().zip(&g.edges) {
        for &(l, t) in es {
            let label = g.labels[l as usize].as_str();
            let b = &g.states[t as usize];
            if !is_producer(label) {
                continue;
            }
            assert!(!g.fair[l as usize], "{label}");
            let (e, f) = if label == producer(0, 1) {
                (0, 1)
            } else {
                assert_eq!(label, producer(1, 0));
                (1, 0)
            };
            assert_ne!(a.durable[f].outbox, Row::Absent, "{}", a.describe());
            assert!(b.durable[e].authorized && b.durable[e].db_effect);
            assert!(b.durable[e].db_txn);
            assert_eq!(b.durable[e].outbox, a.durable[e].outbox, "{}", b.describe());
            assert_eq!(b.durable[f], a.durable[f]);
            seen += 1;
        }
    }
    assert!(seen > 0, "no collision on the producer");
}

/// Every hypothesis but `message_ids_unique`, an atomic dedup consumer behind a design
/// without an outbox: the second copy's id is the first's, already recorded, so it is
/// acknowledged without its effect.
#[test]
fn a_colliding_copy_is_taken_for_a_duplicate() {
    let p = without_it(both_fit());
    let d = proto("cdc-reconstruction");
    assert!(p.requirements.eventual_consumer_effect);
    let r = verify(&p, &d);
    let liv03 = prop(&r, PropId::Liv03);
    assert_eq!(liv03.verdict, Verdict::Rejected, "{}", liv03.detail);
    let trace = actions(liv03);
    assert!(
        trace
            .iter()
            .any(|a| *a == consumer(0, 1) || *a == consumer(1, 0)),
        "{trace:#?}"
    );
    // Nothing else is lost: no producer collision in this design.
    assert!(trace.iter().all(|a| !is_producer(a)), "{trace:#?}");

    let g = explore(&p, &d, p.limits.max_states);
    assert!(g.complete);
    let mut seen = 0;
    for (a, es) in g.states.iter().zip(&g.edges) {
        for &(l, t) in es {
            let label = g.labels[l as usize].as_str();
            assert!(!is_producer(label), "{label}");
            if !is_consumer(label) {
                continue;
            }
            assert!(!g.fair[l as usize], "{label}");
            let (e, f) = if label == consumer(0, 1) {
                (0, 1)
            } else {
                assert_eq!(label, consumer(1, 0));
                (1, 0)
            };
            let b = &g.states[t as usize];
            assert!(a.durable[f].dedup, "{}", a.describe());
            assert!(!a.durable[e].dedup, "{}", a.describe());
            assert!(a.durable[e].published > a.durable[e].consumed);
            // Only the copy is acknowledged: no effect, no record of its own id.
            let mut expect = a.durable[e];
            expect.consumed = (expect.consumed + 1).min(keel::model::SATURATION);
            assert_eq!(b.durable[e], expect, "{}", b.describe());
            assert_eq!(b.durable[f], a.durable[f]);
            seen += 1;
        }
    }
    assert!(seen > 0, "no collision on the consumer");
}

/// A consumer without dedup applies every copy: there is no record to collide with.
#[test]
fn a_consumer_without_dedup_has_no_record_to_collide_with() {
    let p = without_it(both_fit());
    let d = proto("outbox-no-dedup");
    let g = explore(&p, &d, p.limits.max_states);
    assert!(g.complete);
    assert!(g.labels.iter().any(|l| is_producer(l)));
    assert!(g.labels.iter().all(|l| !is_consumer(l)));
}

/// With the hypothesis asserted, the same designs keep their verdicts, and the properties
/// it affects list it among what they depend on.
#[test]
fn with_the_hypothesis_nothing_changes() {
    for p in [both_fit(), db_first_problem()] {
        for id in ["outbox", "cdc-reconstruction"] {
            let d = proto(id);
            let g = explore(&p, &d, p.limits.max_states);
            assert!(
                g.labels.iter().all(|l| !is_producer(l) && !is_consumer(l)),
                "{id}"
            );
            let r = verify(&p, &d);
            assert_eq!(r.verdict, Verdict::Verified, "{id} {:?}", r.reasons);
        }
    }
    let r = verify(&both_fit(), &proto("outbox"));
    for id in [PropId::Inv03, PropId::Liv01, PropId::Liv03] {
        assert!(
            prop(&r, id)
                .depends_on
                .iter()
                .any(|x| x == "assumes.message_ids_unique"),
            "{} {:?}",
            id.code(),
            prop(&r, id).depends_on
        );
    }
}

/// Review focus 4: one operation has nothing to collide with. The hypothesis does not
/// apply, the ablation lists it as not applicable, and withdrawing it adds no trace.
#[test]
fn one_operation_has_nothing_to_collide_with() {
    let mut p = db_first_problem();
    p.domain.quantities = vec![30];
    for id in ["outbox", "cdc-reconstruction"] {
        let d = proto(id);
        assert!(!H.applies(&p, &d), "{id}");
        let q = without_it(p.clone());
        let g = explore(&q, &d, q.limits.max_states);
        assert!(g.complete);
        assert!(
            g.labels.iter().all(|l| !is_producer(l) && !is_consumer(l)),
            "{id}"
        );
    }
    let a = ablate(&p, &proto("outbox"), false);
    assert!(a.not_applicable.contains(&H), "{:?}", a.not_applicable);
    assert!(!a.hypotheses.contains(&H));
}

/// A collision crosses aggregates, so operations on two aggregates are not explored apart
/// while the hypothesis is withdrawn: the collision is still found.
#[test]
fn a_collision_crosses_aggregates() {
    let mut p = without_it(both_fit());
    p.domain.keys = vec![0, 1];
    let r = verify(&p, &proto("outbox"));
    let inv03 = prop(&r, PropId::Inv03);
    assert_eq!(inv03.verdict, Verdict::Rejected, "{}", inv03.detail);
    assert!(
        actions(inv03).iter().any(|a| is_producer(a)),
        "{:#?}",
        actions(inv03)
    );
    let mut q = both_fit();
    q.domain.keys = vec![0, 1];
    assert_eq!(verify(&q, &proto("outbox")).verdict, Verdict::Verified);
}
