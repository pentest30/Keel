//! Brighter 10.8.2's transactional outbox (BrighterCommand/Brighter tag 10.8.2, commit d79d5cd7),
//! PostgreSQL outbox, RabbitMQ async transport and TimedOutboxSweeper, modeled from the code in
//! `validation/library/brighter/` with Keel's vocabulary frozen: nothing in `src/` was changed
//! for the model. Each asserted hypothesis cites the library or a bench test;
//! batch_read_isolated and single_instance(outbox_relay) are contradicted by the code and by
//! bench tests (`validation/library/brighter/bench`); fair_progress has no source. No
//! documented loss on this path, so no exception.
//!
//! After the study, out of the freeze: INV-14 (a confirmed message stays held by the broker
//! until a consumer takes it), added because of Brighter's transient default, and checked here
//! with broker_keeps_accepted contradicted by that default. This keeps the verdict that
//! `validation/library/brighter/REPORT.md` reports.
//!
//! Re-run with the vocabulary of 2026-12 (REPORT.md, last section): ClearOutboxAsync is a
//! `dispatch` step after the commit, so a stopped batch no longer stops first sends;
//! batch_process_isolated is contradicted at 10.8.2 by the producer lookup outside the send's
//! pipeline (#4823), beside the contradicted read; message_ids_unique is asserted without a source (the id is the
//! application's); PR #4725 is a relay that `skips_aged`, `relay_skips_aged` excepted.

use keel::ablation::{Cause, JudgedProperty, Judgement, Need, Support, judge};
use keel::explore::explore;
use keel::hypotheses::{Component, Hypothesis};
use keel::model::Row;
use keel::protocol::{Protocol, Step};
use keel::spec::Problem;
use keel::verify::{Counterexample, PropId, Verdict};
use serde_json::Value;

const PIN: &str = "BrighterCommand/Brighter@d79d5cd70fe830d061f382ad5c416056c055d304:";
/// An upstream issue: cited by its URL, not pinned (it is not code).
const ISSUE: &str = "https://github.com/BrighterCommand/Brighter/issues/";
/// PR #4725 (open, not merged) as read for the study: its branch at 908de745 (2026-12-14).
const PR4725: &str = "BrighterCommand/Brighter@908de745902ea678cae1d2200740906717e4bf8d:";
const STOP: &str = "BATCH: a record that fails at every pass enters the outbox relay's batch; the pass stops at it, and no record of the batch advances";
const DISPATCH_ACK: &str = "DISPATCH own outbox row -> broker, ACK received [P]";
const DISPATCH_FAILS: &str = "DISPATCH fails: broker unavailable (row stays pending)";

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
    // ClearOutboxAsync: the handler sends its own row after the commit.
    assert_eq!(d.steps.last(), Some(&Step::Dispatch));
    for h in &p.assumes {
        let key = format!("assumes.{}", h.key());
        let sourced = p.evidence.get(&key).is_some_and(|s| !s.is_empty());
        if *h == Hypothesis::MessageIdsUnique {
            // The id is request.Id, chosen by the application: asserted without a source.
            assert!(
                !sourced,
                "message_ids_unique is the application's, not Brighter's"
            );
        } else {
            assert!(sourced, "{} is asserted without a source", h.key());
        }
    }
    assert!(p.assumes(Hypothesis::MessageIdsUnique));
    // The model is pinned to 10.8.2, where the producer lookup is outside the send's pipeline.
    assert!(!p.assumes(Hypothesis::BatchProcessIsolated));
    assert!(
        p.contradicted_by
            .contains_key(&Hypothesis::BatchProcessIsolated)
    );
    let all = p
        .evidence
        .iter()
        .chain(d.evidence.iter())
        .flat_map(|(k, v)| v.iter().map(move |e| (k.as_str(), e)))
        .chain(
            p.contradicted_by
                .values()
                .flatten()
                .map(|e| ("contradicted_by", e)),
        );
    for (key, e) in all {
        if e.source.contains("Brighter/") {
            assert!(
                e.source.starts_with(PIN) || e.source.starts_with(ISSUE),
                "{key}: {}",
                e.source
            );
        }
    }
}

/// Keel's own finding, with the vocabulary frozen: without batch_read_isolated a record that
/// fails at every pass stops the batch. The citations of the read loop contradict it, so
/// LIV-01 is REJECTED with that trace. Nothing documented ends it: no `until`.
///
/// Re-run with the vocabulary of 2026-12: the stopped batch holds only what the dispatch did
/// not send. The counterexample commits, loses its own send (a crash before ClearOutbox), then
/// the batch stops.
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
    let actions = trace(liv01.counterexample.as_ref());
    assert_eq!(
        actions.get(1).map(String::as_str),
        Some("op1: DB_COMMIT commits [A, D, outbox row]"),
        "{actions:#?}"
    );
    let stop = actions
        .iter()
        .position(|a| a == STOP)
        .unwrap_or_else(|| panic!("{actions:#?}"));
    // The row is still pending when the batch stops: its own send was lost before it.
    assert!(
        actions[..stop]
            .iter()
            .any(|a| a.starts_with("CRASH") || a.contains("DISPATCH fails")),
        "{actions:#?}"
    );
    assert!(
        !actions.iter().any(|a| a.ends_with(DISPATCH_ACK)),
        "{actions:#?}"
    );
    match &liv01.counterexample {
        Some(Counterexample::Liveness { until, .. }) => assert!(until.is_empty(), "{until:?}"),
        other => panic!("{other:?}"),
    }
    // The processing of the batch is not isolated either at 10.8.2: the producer lookup
    // (#4823). Needed by LIV-01, and contradicted.
    let premise = liv01
        .premises
        .iter()
        .find(|y| y.hypotheses == [Hypothesis::BatchProcessIsolated])
        .unwrap_or_else(|| panic!("{:?}", liv01.premises));
    assert_eq!(premise.need, Need::Needed);
    assert_eq!(premise.support, Support::Contradicted);
    assert!(
        premise
            .evidence
            .iter()
            .any(|e| e.source.starts_with(PIN) && e.line == Some(1321)),
        "{:?}",
        premise.evidence
    );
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

/// The first send no longer waits on the sweeper: with the relay's batch stopped, the
/// handler's dispatch still sends its own row and the broker confirms it; it may also fail
/// (broker unavailable), and the row is then left to the stopped batch.
#[test]
fn a_stopped_batch_does_not_stop_first_sends() {
    let (p, d) = brighter();
    let g = explore(&p, &d, p.limits.max_states);
    assert!(g.complete);
    let relay = Component::OutboxRelay;
    let (mut acked, mut failed) = (false, false);
    for (a, es) in g.states.iter().zip(&g.edges) {
        if !a.is_blocked(relay) {
            continue;
        }
        for &(l, t) in es {
            let label = g.labels[l as usize].as_str();
            let b = &g.states[t as usize];
            for e in 0..a.durable.len() {
                let op = format!("op{}: ", e + 1);
                if label == format!("{op}{DISPATCH_ACK}") {
                    assert_eq!(a.durable[e].outbox, Row::Pending);
                    assert_eq!(b.durable[e].outbox, Row::Sent);
                    assert!(b.is_blocked(relay));
                    acked = true;
                }
                if label == format!("{op}{DISPATCH_FAILS}") {
                    assert_eq!(b.durable[e].outbox, Row::Pending);
                    assert!(b.is_blocked(relay));
                    failed = true;
                }
            }
        }
    }
    assert!(acked, "no dispatch confirmed while the batch is stopped");
    assert!(failed, "no failed dispatch while the batch is stopped");
}

/// Brighter drops a second message with an id already in the outbox (`ON CONFLICT DO
/// NOTHING`, bench `duplicate-id`) and the id is the application's: message_ids_unique is
/// asserted without a source, and named as an unsourced premise of INV-03 and LIV-01.
#[test]
fn message_ids_unique_is_an_unsourced_premise_of_publication() {
    let (p, d) = brighter();
    let j = judge(&p, &d);
    for id in [PropId::Inv03, PropId::Liv01] {
        let x = property(&j, id);
        let premise = x
            .premises
            .iter()
            .find(|y| y.hypotheses == [Hypothesis::MessageIdsUnique])
            .unwrap_or_else(|| panic!("{}: {:?}", id.code(), x.premises));
        assert_eq!(premise.need, Need::Needed, "{}", id.code());
        assert_eq!(premise.support, Support::Unsourced, "{}", id.code());
        assert!(
            trace(premise.counterexample.as_ref())
                .iter()
                .any(|a| a.contains("its outbox row has op")),
            "{}: {:?}",
            id.code(),
            premise.counterexample
        );
    }
}

/// Without the contradiction, Keel names the premise itself: needed, unsourced, with the trace.
/// This is what pointed the bench at the read loop. LIV-01 stays REJECTED, now on the producer
/// lookup of the send loop, which the pinned code contradicts too.
#[test]
fn without_the_citations_the_stopped_batch_is_an_unsourced_premise() {
    let (mut p, d) = brighter();
    p.contradicted_by.remove(&Hypothesis::BatchReadIsolated);
    let j = judge(&p, &d);
    let liv01 = property(&j, PropId::Liv01);
    let premise = liv01
        .premises
        .iter()
        .find(|x| x.hypotheses == [Hypothesis::BatchReadIsolated])
        .unwrap_or_else(|| panic!("{:?}", liv01.premises));
    assert_eq!(premise.need, Need::Needed);
    assert_eq!(premise.support, Support::Unsourced);
    assert!(
        trace(premise.counterexample.as_ref())
            .iter()
            .any(|a| a == STOP)
    );
    // LIV-01 is still REJECTED, on the other contradicted part of the pass: the lookup.
    assert_eq!(liv01.verdict, Verdict::Rejected, "{}", liv01.detail);
    assert_eq!(liv01.cause, Cause::ContradictedPremise);
    assert!(
        liv01.detail.contains("OutboxProducerMediator.cs:1321"),
        "{}",
        liv01.detail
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

/// PR #4725 (open, not merged; BrighterCommand/Brighter@908de745) adds a MaxAge per
/// publication: a sweep leaves out, in SQL, an undispatched message older than it. That is a
/// relay that `skips_aged`, and the age-out is the documented behavior `relay_skips_aged`,
/// excepted on LIV-01 with the PR as its source. Keel then checks LIV-01 without the age-out:
/// the stopped batch is back, REJECTED on the contradicted read, and the counterexample's
/// `until` names the age-out as what ends it in the real system. An aged row stays in the
/// outbox: INV-03 is what it is without PR #4725, UNKNOWN on several senders, not REJECTED.
#[test]
fn a_max_age_would_bound_the_stopped_batch_as_a_documented_age_out() {
    let (p, d) = brighter();
    let mut d = serde_json::to_value(d).unwrap();
    d["workers"][0]["skips_aged"] = serde_json::json!(true);
    let mut p = serde_json::to_value(p).unwrap();
    p["exceptions"] = serde_json::json!([max_age("LIV-01", "relay_skips_aged")]);
    let p: Problem = serde_json::from_value(p).unwrap();
    let d: Protocol = serde_json::from_value(d).unwrap();
    assert!(p.validate().is_ok(), "{:?}", p.validate());
    let j = judge(&p, &d);
    let liv01 = property(&j, PropId::Liv01);
    assert_eq!(liv01.verdict, Verdict::Rejected, "{}", liv01.detail);
    assert_eq!(liv01.cause, Cause::ContradictedPremise);
    assert!(
        trace(liv01.counterexample.as_ref())
            .iter()
            .any(|a| a == STOP)
    );
    match &liv01.counterexample {
        Some(Counterexample::Liveness { until, .. }) => {
            assert!(
                until.iter().any(|u| u.starts_with("relay_skips_aged: ")),
                "{until:?}"
            )
        }
        other => panic!("{other:?}"),
    }
    let inv03 = property(&j, PropId::Inv03);
    assert_ne!(inv03.verdict, Verdict::Rejected, "{}", inv03.detail);
    assert_eq!(inv03.verdict, Verdict::Unknown, "{}", inv03.detail);
    assert_eq!(inv03.cause, Cause::ContradictedPremise);
}

/// The same variant with an archiver that deletes (`NullOutboxArchiveProvider`: "messages just
/// being deleted from the outbox and not stored"): an `outbox_cleanup` that does not wait for
/// the send, `expiry_before_done` excepted on both properties it touches, since it is one
/// documented, optional behavior. The cleanup removes an aged row from the outbox; LIV-01 stays
/// REJECTED on the stopped batch, with both behaviors in its `until`; INV-03 is UNKNOWN on
/// several senders. Excepted on LIV-01 alone, the deletion would reject INV-03.
#[test]
fn a_max_age_with_a_deleting_archiver_removes_the_aged_row() {
    let (p, d) = brighter();
    let mut d = serde_json::to_value(d).unwrap();
    d["workers"][0]["skips_aged"] = serde_json::json!(true);
    d["workers"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"worker": "outbox_cleanup", "require_sent": false}));
    let mut p = serde_json::to_value(p).unwrap();
    p["exceptions"] = serde_json::json!([
        max_age("LIV-01", "relay_skips_aged"),
        max_age("LIV-01", "expiry_before_done"),
        max_age("INV-03", "expiry_before_done"),
    ]);
    let p: Problem = serde_json::from_value(p).unwrap();
    let d: Protocol = serde_json::from_value(d).unwrap();
    assert!(p.validate().is_ok(), "{:?}", p.validate());

    // Every behavior on: some edge takes an aged row out of the outbox, by the cleanup. The
    // stall of the batch's processing (contradicted at 10.8.2) is left out of this graph only,
    // to keep it within the state budget: it has nothing to do with the cleanup.
    let mut q = p.clone();
    q.assumes.insert(Hypothesis::BatchProcessIsolated);
    let g = explore(&q, &d, q.limits.max_states);
    assert!(g.complete);
    let deleted = g.states.iter().zip(&g.edges).any(|(a, es)| {
        es.iter().any(|&(l, t)| {
            let b = &g.states[t as usize];
            (0..a.durable.len()).any(|e| {
                a.durable[e].outbox == Row::Aged
                    && b.durable[e].outbox == Row::Absent
                    && g.labels[l as usize] == format!("op{}: EXPIRE UNSENT outbox row", e + 1)
            })
        })
    });
    assert!(deleted, "no cleanup edge removes an aged row");

    let j = judge(&p, &d);
    let liv01 = property(&j, PropId::Liv01);
    assert_eq!(liv01.verdict, Verdict::Rejected, "{}", liv01.detail);
    assert_eq!(liv01.cause, Cause::ContradictedPremise);
    match &liv01.counterexample {
        Some(Counterexample::Liveness { until, .. }) => {
            for b in ["relay_skips_aged: ", "expiry_before_done: "] {
                assert!(until.iter().any(|u| u.starts_with(b)), "{b} {until:?}");
            }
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

    // Excepted on LIV-01 alone, the same deletion would reject INV-03: the loss it accepts.
    let mut p = p;
    p.exceptions.retain(|x| x.property == PropId::Liv01);
    assert_eq!(
        property(&judge(&p, &d), PropId::Inv03).verdict,
        Verdict::Rejected
    );
}

/// An exception for PR #4725's MaxAge, on one property: the sweep leaving an aged message out
/// (`relay_skips_aged`), or the archiver removing it (`expiry_before_done`).
fn max_age(property: &str, behavior: &str) -> Value {
    let publication = serde_json::json!({
        "source": format!("{PR4725}src/Paramore.Brighter/Publication.cs"),
        "line": 115, "end_line": 128,
        "quote": "The age after which a sweep leaves an undispatched message on this publication's"
    });
    let (description, source) = match behavior {
        "relay_skips_aged" => (
            "with PR #4725 (open), a sweep leaves out an undispatched message older than its publication's MaxAge",
            serde_json::json!({
                "source": format!("{PR4725}src/Paramore.Brighter.Outbox.PostgreSql/PostgreSqlQueries.cs"),
                "line": 41,
                "quote": "public string ExpiredMessageFragment",
                "note": "the filter is in the sweeper's query (OutstandingMessagesAsync, RelationDatabaseOutbox.cs:1011-1025 there); GetAsync, which ClearOutboxAsync uses, does not apply it"
            }),
        ),
        "expiry_before_done" => (
            "with PR #4725 (open), the archiver moves an undispatched message older than its publication's MaxAge out of the outbox",
            serde_json::json!({
                "source": format!("{PR4725}src/Paramore.Brighter/OutboxArchiver.cs"),
                "line": 430, "end_line": 470,
                "quote": "await outbox.DeleteAsync(",
                "note": "the expired messages go to the archive provider, then are deleted from the outbox; NullOutboxArchiveProvider (NullOutboxArchiveProvider.cs:35 there) stores nothing"
            }),
        ),
        other => panic!("{other}"),
    };
    serde_json::json!({
        "property": property,
        "behavior": behavior,
        "description": description,
        "sources": [publication, source]
    })
}
