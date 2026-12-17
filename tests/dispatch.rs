//! `dispatch`: the handler sends its own outbox row right after the commit, outside any
//! batch (CAP's immediate publish, Brighter's `ClearOutbox`), and leaves the rest to the
//! relay.
//!
//! - It acts on the operation's own row while it is pending: the broker confirms and the
//!   row is marked sent; the broker is unavailable and the row stays pending; the ACK is
//!   lost and the row stays pending though the message went out.
//! - It is an ordinary last step of the handler: a failed dispatch still answers success,
//!   and a crash during it leaves the client without an answer, so the usual crash and
//!   retry rules apply.
//! - A stopped or stalled batch of the relay does not stop it: it reads its row by id.
//! - The relay may send the row that `dispatch` is sending: the message goes out twice.

use keel::catalog::{self, db_first_problem};
use keel::explore::{Graph, explore};
use keel::hypotheses::{Component, Hypothesis};
use keel::model::{HandlerStatus, Row, State};
use keel::protocol::{Protocol, Step};
use keel::repair::{Edit, edits};
use keel::spec::{Authority, Problem};
use keel::synthesis::{enumerate, step_code, step_vocabulary};
use keel::verify::{CandidateReport, Counterexample, PropId, PropertyResult, Verdict, verify};
use serde_json::json;
use std::collections::VecDeque;

const SENT: &str = "DISPATCH own outbox row -> broker, ACK received [P]";
const FAILS: &str = "DISPATCH fails: broker unavailable (row stays pending)";
const ACK_LOST: &str = "DISPATCH own outbox row -> broker, ACK lost (row stays pending)";
const CRASH_SENT: &str =
    "DISPATCH own outbox row -> broker, then crash before marking (row stays pending)";
const STOP: &str = "BATCH: a record that fails at every pass enters the outbox relay's batch; the pass stops at it, and no record of the batch advances";

/// A catalog design with `dispatch` appended after its commit.
fn with_dispatch(id: &str) -> Protocol {
    let mut d = catalog::get(id).unwrap_or_else(|| panic!("no protocol {id}"));
    d.steps.push(Step::Dispatch);
    d.id = format!("{id}+dispatch");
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

/// Whether a state satisfying `goal` is reachable from the initial state through edges
/// whose label passes `allowed`.
fn reachable(g: &Graph, allowed: impl Fn(&str) -> bool, goal: impl Fn(&State) -> bool) -> bool {
    let mut seen = vec![false; g.states.len()];
    let mut queue = VecDeque::from([0u32]);
    seen[0] = true;
    while let Some(i) = queue.pop_front() {
        if goal(&g.states[i as usize]) {
            return true;
        }
        for &(l, t) in &g.edges[i as usize] {
            if !seen[t as usize] && allowed(&g.labels[l as usize]) {
                seen[t as usize] = true;
                queue.push_back(t);
            }
        }
    }
    false
}

/// Some operation is authorized, and every authorized one is published. (Under
/// `db_first_problem` the stock admits one of the two decisions.)
fn all_published(s: &State) -> bool {
    s.durable.iter().any(|d| d.authorized)
        && s.durable.iter().all(|d| !d.authorized || d.published > 0)
}

/// An edge labelled `opN: <prefix>...` that publishes operation N's second copy.
fn second_copy_by(g: &Graph, prefix: &str) -> bool {
    g.states.iter().zip(&g.edges).any(|(a, es)| {
        es.iter().any(|&(l, t)| {
            let b = &g.states[t as usize];
            (0..a.durable.len()).any(|e| {
                g.labels[l as usize].starts_with(&format!("op{}: {prefix}", e + 1))
                    && a.durable[e].published == 1
                    && b.durable[e].published == 2
            })
        })
    })
}

#[test]
fn dispatch_is_a_step_of_the_vocabulary() {
    let s: Step = serde_json::from_value(json!({"primitive": "dispatch"})).unwrap();
    assert_eq!(s, Step::Dispatch);
    assert_eq!(
        serde_json::to_value(Step::Dispatch).unwrap(),
        json!({"primitive": "dispatch"})
    );
    assert_eq!(Step::Dispatch.describe(), "DISPATCH(own outbox row)");
    assert_eq!(step_code(&Step::Dispatch), "D");
    assert!(with_dispatch("outbox").validate().is_ok());
    assert!(
        with_dispatch("outbox")
            .required_capabilities()
            .values()
            .all(|why| !why.contains("DISPATCH"))
    );
}

#[test]
fn dispatch_publishes_without_the_relay() {
    let p = db_first_problem();
    let d = with_dispatch("outbox");
    let r = verify(&p, &d);
    let liv01 = prop(&r, PropId::Liv01);
    assert_ne!(liv01.verdict, Verdict::Rejected, "{}", liv01.detail);
    assert_eq!(
        r.verdict,
        verify(&p, &catalog::get("outbox").unwrap()).verdict
    );

    let g = explore(&p, &d, p.limits.max_states);
    assert!(g.complete);
    assert!(
        g.labels.iter().any(|l| l.ends_with(&format!(": {SENT}"))),
        "{:#?}",
        g.labels
    );
    // Every operation is published in a run where the relay never runs.
    assert!(reachable(&g, |l| !l.contains("RELAY"), all_published));
}

#[test]
fn a_stopped_read_does_not_stop_dispatch() {
    let mut p = db_first_problem();
    p.assumes.remove(&Hypothesis::BatchReadIsolated);
    let mut d = with_dispatch("outbox");
    d.batched = vec![Component::OutboxRelay];

    // In a run where the relay's pass is stopped and the relay never sends, every
    // authorized operation is still published.
    let g = explore(&p, &d, p.limits.max_states);
    assert!(g.complete);
    assert!(reachable(
        &g,
        |l| !l.contains("RELAY"),
        |s| s.is_blocked(Component::OutboxRelay) && all_published(s)
    ));

    // What stays unpublished is a row whose dispatch did not get through: the broker was
    // unavailable, or the application crashed at the dispatch. The relay, stopped, never
    // sends it.
    let r = verify(&p, &d);
    let liv01 = prop(&r, PropId::Liv01);
    assert_eq!(liv01.verdict, Verdict::Rejected, "{}", liv01.detail);
    let trace = actions(liv01);
    assert!(trace.iter().any(|a| a == STOP), "{trace:#?}");
    assert!(
        trace
            .iter()
            .any(|a| a.ends_with(&format!(": {FAILS}")) || a.starts_with("CRASH")),
        "{trace:#?}"
    );
    assert!(!trace.iter().any(|a| a.contains(SENT)), "{trace:#?}");

    // Without crashes, it is the broker outage.
    p.failures.max_crashes = 0;
    let liv01 = verify(&p, &d)
        .properties
        .into_iter()
        .find(|x| x.id == PropId::Liv01)
        .unwrap();
    assert_eq!(liv01.verdict, Verdict::Rejected, "{}", liv01.detail);
    let trace = actions(&liv01);
    assert!(trace.iter().any(|a| a == STOP), "{trace:#?}");
    assert!(
        trace.iter().any(|a| a.ends_with(&format!(": {FAILS}"))),
        "{trace:#?}"
    );
}

/// A record that fails at every processing holds the rows the relay's pass reaches after
/// it; the dispatch of such a row still goes through.
#[test]
fn a_stalled_batch_does_not_stop_dispatch() {
    let mut p = db_first_problem();
    p.assumes.remove(&Hypothesis::BatchProcessIsolated);
    let mut d = with_dispatch("outbox");
    d.batched = vec![Component::OutboxRelay];
    let relay = Component::OutboxRelay;
    let g = explore(&p, &d, p.limits.max_states);
    assert!(g.complete);
    let found = g.states.iter().zip(&g.edges).any(|(a, es)| {
        es.iter().any(|&(l, t)| {
            let b = &g.states[t as usize];
            (0..a.durable.len()).any(|e| {
                a.is_stalled(relay)
                    && a.is_behind(relay, e)
                    && g.labels[l as usize] == format!("op{}: {SENT}", e + 1)
                    && b.durable[e].published > a.durable[e].published
            })
        })
    });
    assert!(found, "no dispatch of a row behind the failing record");
}

/// With every failure on, the shortest INV-04 counterexample is a consumer redelivery,
/// which says nothing about dispatch; the graph shows both orders of the double send.
#[test]
fn dispatch_and_the_relay_can_both_send() {
    let p = db_first_problem();
    let d = with_dispatch("outbox-no-dedup");
    let r = verify(&p, &d);
    let inv04 = prop(&r, PropId::Inv04);
    assert_eq!(inv04.verdict, Verdict::Rejected, "{}", inv04.detail);

    let g = explore(&p, &d, p.limits.max_states);
    assert!(g.complete);
    // The dispatch sends a row the relay already sent (an ACK lost, or the relay's send in
    // flight), and the relay sends a row the dispatch already sent (its ACK lost).
    assert!(second_copy_by(&g, "DISPATCH"));
    assert!(second_copy_by(&g, "RELAY"));
}

/// No lost ACK, no crash: the relay picks the row while `dispatch` is still sending it,
/// and the message goes out twice.
#[test]
fn the_relay_can_send_the_row_dispatch_is_sending() {
    let mut p = db_first_problem();
    p.failures.lost_acks = false;
    p.failures.max_crashes = 0;
    let r = verify(&p, &with_dispatch("outbox-no-dedup"));
    let inv04 = prop(&r, PropId::Inv04);
    assert_eq!(inv04.verdict, Verdict::Rejected, "{}", inv04.detail);
    let trace = actions(inv04);
    assert!(trace.iter().any(|a| a.contains(": RELAY")), "{trace:#?}");
    assert!(trace.iter().any(|a| a.contains(": DISPATCH")), "{trace:#?}");
    assert!(!trace.iter().any(|a| a.contains(ACK_LOST)), "{trace:#?}");

    // Without dispatch, the same failures send each row once.
    let without = verify(&p, &catalog::get("outbox-no-dedup").unwrap());
    assert_eq!(prop(&without, PropId::Inv04).verdict, Verdict::Verified);
}

#[test]
fn a_crash_in_dispatch_lets_the_client_retry() {
    let mut p = db_first_problem();
    p.assumes.remove(&Hypothesis::CommitReplayIsNoop);
    // Both decisions fit the stock, so the replayed commit's check passes and the commit
    // applies again (with 60 + 60 over 100 the replay is refused: INV-12 instead).
    p.domain.quantities = vec![30, 30];
    assert!(p.failures.client_retries);
    let r = verify(&p, &with_dispatch("outbox"));
    let inv13 = prop(&r, PropId::Inv13);
    assert_eq!(inv13.verdict, Verdict::Rejected, "{}", inv13.detail);
    let Some(Counterexample::Safety { trace, .. }) = &inv13.counterexample else {
        panic!("no safety counterexample: {}", inv13.detail);
    };
    // The crash hits a handler that has committed and is at its dispatch (step 2), before
    // or after the dispatch's send.
    let crash = trace
        .iter()
        .position(|s| s.action.starts_with("CRASH") || s.action.ends_with(CRASH_SENT))
        .unwrap_or_else(|| panic!("{trace:#?}"));
    assert!(
        crash > 0 && trace[crash - 1].state.contains("running@2"),
        "{trace:#?}"
    );
    assert!(
        trace[crash..]
            .iter()
            .any(|s| s.action.contains("client retries")),
        "{trace:#?}"
    );
    assert!(
        trace[crash..]
            .iter()
            .any(|s| s.action.contains("DB_COMMIT replayed")),
        "{trace:#?}"
    );

    // Without dispatch the commit is the last step: no crash leaves it unanswered.
    let without = verify(&p, &catalog::get("outbox").unwrap());
    assert_ne!(prop(&without, PropId::Inv13).verdict, Verdict::Rejected);
}

/// The application crashes after the dispatch's send, before its mark: the message is
/// out, the row stays pending, and the handler is left crashed, so a client retry can
/// replay the commit.
#[test]
fn a_crash_after_the_dispatch_send_leaves_the_row_pending() {
    let p = db_first_problem();
    let d = with_dispatch("outbox");
    let g = explore(&p, &d, p.limits.max_states);
    assert!(g.complete);
    let found = g.states.iter().zip(&g.edges).any(|(a, es)| {
        es.iter().any(|&(l, t)| {
            let b = &g.states[t as usize];
            (0..a.durable.len()).any(|e| {
                g.labels[l as usize] == format!("op{}: {CRASH_SENT}", e + 1)
                    && a.volatile[e].status == HandlerStatus::Running
                    && a.durable[e].published == 0
                    && b.durable[e].published == 1
                    && b.durable[e].outbox == Row::Pending
                    && b.volatile[e].status == HandlerStatus::Crashed
                    && b.crashes == a.crashes + 1
                    // A client retry follows from that state.
                    && g.edges[t as usize].iter().any(|&(l2, _)| {
                        g.labels[l2 as usize]
                            == format!("op{}: client retries with the same operation id", e + 1)
                    })
            })
        })
    });
    assert!(found, "no crash between the dispatch's send and its mark");
}

#[test]
fn dispatch_needs_an_earlier_outbox_commit() {
    let mut before = catalog::get("outbox").unwrap();
    before.steps.insert(0, Step::Dispatch);
    let e = before.validate().unwrap_err();
    assert!(e.contains("dispatch"), "{e}");

    let mut no_outbox = catalog::get("outbox").unwrap();
    no_outbox.steps = vec![
        Step::DbCommit {
            check: true,
            effect: true,
            outbox: false,
            history: false,
            swallows_errors: false,
        },
        Step::Dispatch,
    ];
    no_outbox.workers.clear();
    let e = no_outbox.validate().unwrap_err();
    assert!(e.contains("dispatch"), "{e}");
}

#[test]
fn synthesis_never_proposes_dispatch() {
    assert!(!step_vocabulary().contains(&Step::Dispatch));
    let p: Problem = db_first_problem();
    let en = enumerate(&p, &Authority::ALL, false);
    assert!(!en.candidates.is_empty());
    assert!(
        en.candidates
            .iter()
            .all(|c| !c.steps.contains(&Step::Dispatch))
    );
}

/// Repair can remove a design's dispatch, as any step.
#[test]
fn repair_removes_dispatch_as_any_step() {
    let from = with_dispatch("outbox");
    let to = catalog::get("outbox").unwrap();
    assert_eq!(
        edits(&from, &to),
        vec![Edit::RemoveStep {
            position: 2,
            step: "DISPATCH(own outbox row)".into()
        }]
    );
}
