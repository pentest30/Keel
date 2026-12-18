//! `skips_aged`: an outbox relay whose read leaves out the rows older than an age
//! (Brighter's `MaxAge`, PR #4725), and the documented behavior `relay_skips_aged`.
//!
//! - Keel does not model time, so a pending row may age out at any moment: it stays in the
//!   outbox (INV-03 holds) and the relay never reads it again (LIV-01 fails).
//! - Aging is fair: a row that stays pending eventually ages. So does the record that
//!   stopped the relay's batch, which ends the stop.
//! - With `relay_skips_aged` excepted on LIV-01, Keel checks LIV-01 without aging: a stopped
//!   batch is back, and its counterexample's `until` names the age-out.
//! - An aged row does not hold the later rows of its aggregate on an ordered relay.
//! - Synthesis never proposes the flag; repair may remove it.

use keel::catalog::{self, db_first_problem, ordered_db_first_problem};
use keel::evidence::Evidence;
use keel::exceptions::{Behavior, PropertyException};
use keel::explore::explore;
use keel::hypotheses::{Component, Hypothesis};
use keel::liveness::find_fair_lasso;
use keel::model::Row;
use keel::protocol::{Protocol, Step, Worker};
use keel::repair::{RepairOutcome, repair};
use keel::spec::{Authority, Problem};
use keel::synthesis::{enumerate, worker_code};
use keel::verify::{CandidateReport, Counterexample, PropId, PropertyResult, Verdict, verify};
use serde_json::json;

const AGED_ROW: &str = "its outbox row ages out: the relay leaves it out of its read (row kept, the relay never sends it)";
const AGED_STOP: &str =
    "BATCH: the failing record in the outbox relay's batch ages out; the pass reads past it";
const AGED_STALL: &str =
    "BATCH: the failing record in the outbox relay's batch ages out; the pass goes on past it";
const DISPATCH_ACK: &str = "DISPATCH own outbox row -> broker, ACK received [P]";
const STOP: &str = "BATCH: a record that fails at every pass enters the outbox relay's batch; the pass stops at it, and no record of the batch advances";
const STALL: &str = "BATCH: a record that fails at every processing enters the outbox relay's batch; the records the pass reaches after it do not advance";

/// A catalog design whose outbox relay leaves aged rows out of its read.
fn aging(id: &str) -> Protocol {
    let mut d = catalog::get(id).unwrap_or_else(|| panic!("no protocol {id}"));
    for w in &mut d.workers {
        if let Worker::OutboxRelay { skips_aged, .. } = w {
            *skips_aged = true;
        }
    }
    d.id = format!("{id}+aged");
    d
}

fn doc() -> Vec<Evidence> {
    vec![Evidence {
        source: "src/Paramore.Brighter/OutboxProducerMediator.cs".into(),
        line: Some(42),
        end_line: None,
        quote: Some("MaxAge".into()),
        note: None,
    }]
}

fn except_liv01(p: &mut Problem) {
    p.exceptions.push(PropertyException {
        property: PropId::Liv01,
        behavior: Behavior::RelaySkipsAged.into(),
        description: None,
        sources: doc(),
    });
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

fn is_row_age_out(a: &str) -> bool {
    a.ends_with(&format!(": {AGED_ROW}"))
}

#[test]
fn skips_aged_is_a_flag_of_the_outbox_relay() {
    let w: Worker =
        serde_json::from_value(json!({"worker": "outbox_relay", "skips_aged": true})).unwrap();
    assert_eq!(
        w,
        Worker::OutboxRelay {
            ordered: false,
            positional: false,
            unconfirmed: false,
            gives_up: false,
            skips_aged: true,
        }
    );
    assert_eq!(w.describe(), "RELAY(outbox, skips aged rows)");
    assert_eq!(worker_code(&w), "orelay!a");
    let back: Worker = serde_json::from_value(serde_json::to_value(w).unwrap()).unwrap();
    assert_eq!(back, w);
    // Designs without it keep their JSON.
    for d in catalog::all() {
        let json = serde_json::to_string(&d).unwrap();
        assert!(!json.contains("skips_aged"), "{}", d.id);
    }

    let b = Behavior::RelaySkipsAged;
    assert_eq!(b.key(), "relay_skips_aged");
    assert_eq!(
        b.statement(),
        "the outbox relay leaves out of its read a row older than an age, and never sends it"
    );
    assert!(Behavior::ALL.contains(&b));
    assert!(b.in_design(&aging("outbox")));
    assert!(!b.in_design(&catalog::get("outbox").unwrap()));
}

/// Every hypothesis asserted, no failing record: the row still ages out, stays in the
/// outbox, and the relay never sends it (the design has no `dispatch`).
#[test]
fn an_aged_row_is_kept_but_never_sent() {
    let p = db_first_problem();
    let d = aging("outbox");
    let r = verify(&p, &d);

    let liv01 = prop(&r, PropId::Liv01);
    assert_eq!(liv01.verdict, Verdict::Rejected, "{}", liv01.detail);
    // The run ends with the age-out and stays there: the relay never sends the row.
    let trace = actions(liv01);
    assert!(
        trace.last().is_some_and(|a| is_row_age_out(a)),
        "{trace:#?}"
    );
    let inv03 = prop(&r, PropId::Inv03);
    assert_eq!(inv03.verdict, Verdict::Verified, "{}", inv03.detail);
    assert!(
        r.assumptions.iter().any(|a| a.contains("ages out")),
        "{:?}",
        r.assumptions
    );

    // On the whole graph: an aged row is never published again, and stays in the outbox.
    let g = explore(&p, &d, p.limits.max_states);
    assert!(g.complete);
    let mut ages = 0;
    for (a, es) in g.states.iter().zip(&g.edges) {
        for &(l, t) in es {
            let b = &g.states[t as usize];
            for e in 0..a.durable.len() {
                if a.durable[e].outbox == Row::Aged {
                    assert_eq!(
                        b.durable[e].published, a.durable[e].published,
                        "{}",
                        g.labels[l as usize]
                    );
                    assert_eq!(b.durable[e].outbox, Row::Aged);
                }
                if g.labels[l as usize] == format!("op{}: {AGED_ROW}", e + 1) {
                    assert_eq!(a.durable[e].outbox, Row::Pending);
                    assert_eq!(b.durable[e].outbox, Row::Aged);
                    ages += 1;
                }
            }
        }
    }
    assert!(ages > 0, "no row ages out");
}

#[test]
fn with_the_exception_the_row_is_sent() {
    let mut p = db_first_problem();
    except_liv01(&mut p);
    let r = verify(&p, &aging("outbox"));
    let liv01 = prop(&r, PropId::Liv01);
    assert_eq!(liv01.verdict, Verdict::Verified, "{}", liv01.detail);
    assert_eq!(liv01.exceptions, ["relay_skips_aged"]);
    // The behavior stays for the other properties: the consumer's effect is still lost.
    let liv03 = prop(&r, PropId::Liv03);
    assert_eq!(liv03.verdict, Verdict::Rejected, "{}", liv03.detail);
    assert!(liv03.exceptions.is_empty());
}

/// The Brighter #4725 shape, without `outbox_cleanup`: a record the relay cannot read
/// stops its batch, and only aging ends the stop.
#[test]
fn aging_ends_a_stopped_read() {
    let mut p = db_first_problem();
    p.assumes.remove(&Hypothesis::BatchReadIsolated);
    let mut d = aging("outbox");
    d.batched = vec![Component::OutboxRelay];

    // Aging is fair: no run stays stopped, LIV-01 fails through an age-out.
    let r = verify(&p, &d);
    let liv01 = prop(&r, PropId::Liv01);
    assert_eq!(liv01.verdict, Verdict::Rejected, "{}", liv01.detail);
    let trace = actions(liv01);
    assert!(
        trace
            .iter()
            .any(|a| is_row_age_out(a) || a == AGED_STOP || a == AGED_STALL),
        "{trace:#?}"
    );

    // Without aging, the stopped batch is back, and the age-out is what would end it.
    except_liv01(&mut p);
    let r = verify(&p, &d);
    let liv01 = prop(&r, PropId::Liv01);
    assert_eq!(liv01.verdict, Verdict::Rejected, "{}", liv01.detail);
    assert_eq!(liv01.exceptions, ["relay_skips_aged"]);
    let trace = actions(liv01);
    assert!(trace.iter().any(|a| a == STOP), "{trace:#?}");
    assert!(
        !trace
            .iter()
            .any(|a| is_row_age_out(a) || a == AGED_STOP || a == AGED_STALL),
        "{trace:#?}"
    );
    let Some(Counterexample::Liveness { until, .. }) = &liv01.counterexample else {
        panic!("no liveness counterexample: {}", liv01.detail);
    };
    assert!(!until.is_empty());
    assert!(
        until.iter().any(|u| u.starts_with("relay_skips_aged: ")
            && u.contains("OutboxProducerMediator.cs")),
        "{until:?}"
    );
}

/// The failing record ages out once: the stop or the stall ends, the relay goes on, and
/// neither comes back for the relay in the same run (one failing record of each kind per
/// component per run).
#[test]
fn an_aged_failing_record_ends_its_block_for_the_run() {
    let mut p = db_first_problem();
    p.assumes.remove(&Hypothesis::BatchReadIsolated);
    p.assumes.remove(&Hypothesis::BatchProcessIsolated);
    p.domain.quantities = vec![30, 30];
    let mut d = aging("outbox");
    d.batched = vec![Component::OutboxRelay];
    let relay = Component::OutboxRelay;
    let g = explore(&p, &d, p.limits.max_states);
    assert!(g.complete);

    let (mut unblocked, mut unstalled, mut sent_after) = (false, false, false);
    for (a, es) in g.states.iter().zip(&g.edges) {
        for &(l, t) in es {
            let label = g.labels[l as usize].as_str();
            let b = &g.states[t as usize];
            // Each age-out ends its own record's block, with its own label.
            if label == AGED_STOP {
                assert!(a.is_blocked(relay), "{}", a.describe());
                assert!(!b.is_blocked(relay) && b.block_aged_out(relay));
                assert_eq!(a.is_stalled(relay), b.is_stalled(relay));
                unblocked = true;
            }
            if label == AGED_STALL {
                assert!(a.is_stalled(relay), "{}", a.describe());
                assert!(!b.is_stalled(relay) && b.stall_aged_out(relay));
                assert_eq!(a.is_blocked(relay), b.is_blocked(relay));
                assert!(
                    (0..b.durable.len()).all(|e| !b.is_behind(relay, e)),
                    "{}",
                    b.describe()
                );
                unstalled = true;
            }
            if label == STOP {
                assert!(!a.block_aged_out(relay), "{}", a.describe());
            }
            if label == STALL || label.contains("sorts after the failing record") {
                assert!(!a.stall_aged_out(relay), "{}", a.describe());
            }
            // The relay sends again once the record that stopped it aged out.
            if a.block_aged_out(relay)
                && label.contains(": RELAY")
                && (0..a.durable.len()).any(|e| b.durable[e].published > a.durable[e].published)
            {
                sent_after = true;
            }
        }
    }
    assert!(unblocked, "no read block ages out");
    assert!(unstalled, "no stall ages out");
    assert!(sent_after, "no send after the stop aged out");
}

/// Aging is fair: a row that stays pending, or a record that stops or stalls the relay's
/// batch, eventually ages. No fair run stays stopped or stalled.
#[test]
fn aging_is_fair() {
    let mut p = db_first_problem();
    p.assumes.remove(&Hypothesis::BatchReadIsolated);
    p.assumes.remove(&Hypothesis::BatchProcessIsolated);
    p.domain.quantities = vec![30, 30];
    let mut d = aging("outbox");
    d.batched = vec![Component::OutboxRelay];
    let relay = Component::OutboxRelay;
    let g = explore(&p, &d, p.limits.max_states);
    assert!(g.complete);
    let mut seen = 0;
    for (l, label) in g.labels.iter().enumerate() {
        if is_row_age_out(label) || label == AGED_STOP || label == AGED_STALL {
            assert!(g.fair[l], "{label}");
            seen += 1;
        }
    }
    assert!(seen > 0);
    assert!(find_fair_lasso(&g, |s| s.is_blocked(relay)).is_none());
    assert!(find_fair_lasso(&g, |s| s.is_stalled(relay)).is_none());
}

/// The relay's read leaves an aged row out, but the handler's DISPATCH reads its own row
/// by id and still sends it; a failed send, a lost ACK or a crash after the send leaves it
/// aged.
#[test]
fn dispatch_still_sends_an_aged_row() {
    let p = db_first_problem();
    let mut d = aging("outbox");
    d.steps.push(Step::Dispatch);
    let g = explore(&p, &d, p.limits.max_states);
    assert!(g.complete);
    let mut acked = false;
    for (a, es) in g.states.iter().zip(&g.edges) {
        for &(l, t) in es {
            let label = g.labels[l as usize].as_str();
            let b = &g.states[t as usize];
            for e in (0..a.durable.len()).filter(|&e| a.durable[e].outbox == Row::Aged) {
                let op = format!("op{}", e + 1);
                if label == format!("{op}: {DISPATCH_ACK}") {
                    assert_eq!(b.durable[e].outbox, Row::Sent);
                    // One more copy (counters saturate at 2).
                    assert_eq!(b.durable[e].published, (a.durable[e].published + 1).min(2));
                    acked = true;
                } else if label.starts_with(&format!("{op}: DISPATCH"))
                    || label.starts_with(&format!("CRASH after {op}'s DISPATCH"))
                {
                    assert_eq!(b.durable[e].outbox, Row::Aged, "{label}");
                    assert!(label.ends_with("(row stays aged)"), "{label}");
                }
            }
        }
    }
    assert!(acked, "no DISPATCH ACK edge from an aged row to a sent one");
}

/// Review Focus 3: on an ordered relay, an aged earlier row of the aggregate does not hold
/// the later ones (head-of-line moves on, as for a row the relay gave up on).
#[test]
fn an_aged_row_does_not_hold_its_aggregate() {
    let p = ordered_db_first_problem();
    let d = aging("outbox-ordered");
    let g = explore(&p, &d, p.limits.max_states);
    assert!(g.complete);
    let found = g.states.iter().zip(&g.edges).any(|(a, es)| {
        es.iter().any(|&(l, t)| {
            let b = &g.states[t as usize];
            (0..2).any(|e| {
                let f = 1 - e;
                let (de, df) = (a.durable[e], a.durable[f]);
                de.outbox == Row::Aged
                    && !de.p()
                    && de.seq > 0
                    && df.seq > de.seq
                    && g.labels[l as usize].starts_with(&format!("op{}: RELAY", f + 1))
                    && b.durable[f].published > df.published
            })
        })
    });
    assert!(
        found,
        "no later row of the aggregate sent after an aged one"
    );
}

#[test]
fn synthesis_never_proposes_skips_aged() {
    let p = db_first_problem();
    let en = enumerate(&p, &Authority::ALL, false);
    assert!(!en.candidates.is_empty());
    assert!(en.candidates.iter().all(|c| {
        !c.workers.iter().any(|w| {
            matches!(
                w,
                Worker::OutboxRelay {
                    skips_aged: true,
                    ..
                }
            )
        })
    }));
}

/// Repair can drop the flag, as one change; it never adds it.
#[test]
fn the_repair_of_an_aging_relay_drops_the_flag() {
    let r = repair(&db_first_problem(), &aging("outbox"), 0);
    assert_eq!(r.current.verdict, Verdict::Rejected);
    assert_eq!(r.outcome, RepairOutcome::VerifiedRepair);
    let fixes: Vec<String> = r.verified.iter().map(|x| x.edits[0].describe()).collect();
    assert!(r.verified.iter().all(|x| x.distance == 1), "{fixes:?}");
    assert!(
        fixes.contains(&"background: RELAY(outbox, skips aged rows) -> RELAY(outbox)".to_string()),
        "{fixes:?}"
    );
}
