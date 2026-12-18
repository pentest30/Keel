//! M3: extended ordering and authority models: an independent journal as a third
//! authority, per-aggregate ordering (INV-09) and aggregate keys as the concurrency scope.

use keel::catalog::{self, scenario};
use keel::engine::{Outcome, SynthesisReport, synthesize};
use keel::protocol::Protocol;
use keel::sim::config::{Window, order_confirmation, outage_benchmark};
use keel::sim::engine::Plan;
use keel::sim::simulate_design;
use keel::spec::Problem;
use keel::synthesis::candidate_id;
use keel::verify::{Counterexample, PropId, Verdict, verify};
use std::sync::OnceLock;

fn report(name: &'static str) -> &'static SynthesisReport {
    static J: OnceLock<SynthesisReport> = OnceLock::new();
    static JD: OnceLock<SynthesisReport> = OnceLock::new();
    static O: OnceLock<SynthesisReport> = OnceLock::new();
    static T: OnceLock<SynthesisReport> = OnceLock::new();
    let cell = match name {
        "journal" => &J,
        "journal-db-first" => &JD,
        "ordered-db-first" => &O,
        "two-aggregates" => &T,
        _ => unreachable!(),
    };
    cell.get_or_init(|| synthesize(&scenario(name).unwrap()))
}

fn minimal_ids(r: &SynthesisReport) -> Vec<String> {
    let mut ids: Vec<String> = r
        .minimal_verified
        .iter()
        .map(|d| {
            let p = &d.report.protocol;
            candidate_id(p.authority, &p.steps, &p.workers, p.dedup)
        })
        .collect();
    ids.sort();
    ids
}

fn proto(id: &str) -> Protocol {
    catalog::get(id).unwrap_or_else(|| panic!("no catalog protocol {id}"))
}

fn rejected_by(p: &Problem, id: &str) -> Vec<PropId> {
    let r = verify(p, &proto(id));
    assert_eq!(r.verdict, Verdict::Rejected, "{id} should be rejected");
    r.properties
        .iter()
        .filter(|x| x.verdict == Verdict::Rejected)
        .map(|x| x.id)
        .collect()
}

/// With only the journal allowed to decide, the minimal designs are a guarded journal
/// append with a projector and a relay (either before or after projection).
#[test]
fn journal_authority_synthesizes_event_sourcing() {
    let r = report("journal");
    assert_eq!(r.outcome, Outcome::Solutions);
    assert_eq!(r.counts.inconclusive, 0);
    assert_eq!(
        minimal_ids(r),
        ["jr:Jg|jproj,jrelay.d|dedup", "jr:Jg|jproj,jrelay|dedup"]
    );
    for d in &r.minimal_verified {
        assert!(
            d.recognition
                .patterns
                .iter()
                .any(|p| p == "Event sourcing + projection/publication")
        );
    }
    let p = scenario("journal").unwrap();
    assert_eq!(
        verify(&p, &proto("event-sourcing-journal")).verdict,
        Verdict::Verified
    );
}

/// Database-first visibility on a journal: publication must wait for the projection.
#[test]
fn journal_db_first_requires_publication_after_projection() {
    let r = report("journal-db-first");
    assert_eq!(r.outcome, Outcome::Solutions);
    assert_eq!(minimal_ids(r), ["jr:Jg|jproj,jrelay.d|dedup"]);
    let p = scenario("journal-db-first").unwrap();
    assert!(rejected_by(&p, "event-sourcing-journal").contains(&PropId::Inv05));
    assert_eq!(
        verify(&p, &proto("event-sourcing-journal-db-first")).verdict,
        Verdict::Verified
    );
}

/// Unsafe journal variants are rejected for the reason they were written to show.
#[test]
fn unsafe_journal_variants_are_rejected() {
    let p = scenario("journal").unwrap();
    assert!(rejected_by(&p, "event-sourcing-journal-unguarded").contains(&PropId::Inv08));
    assert!(rejected_by(&p, "journal-unsafe-retention").contains(&PropId::Inv03));
}

/// A journal design is not admissible unless the journal authority and capability are.
#[test]
fn journal_designs_need_the_journal_authority_and_capability() {
    let db_first = scenario("db-first").unwrap();
    let r = verify(&db_first, &proto("event-sourcing-journal"));
    assert_ne!(r.verdict, Verdict::Verified);
    let db = report("journal");
    assert!(
        db.minimal_verified
            .iter()
            .all(|d| d.report.protocol.authority == keel::spec::Authority::Journal)
    );
}

/// INV-09: with per-aggregate order required, unordered relays and request-path
/// publication are rejected; ordered relays and an ordered resolver verify.
#[test]
fn per_aggregate_order_rejects_unordered_publication() {
    let p = scenario("ordered-db-first").unwrap();
    for id in [
        "outbox",
        "cdc-reconstruction",
        "commit-gated",
        "dual-write-db-first",
    ] {
        assert!(
            rejected_by(&p, id).contains(&PropId::Inv09),
            "{id} should violate INV-09"
        );
    }
    for id in ["outbox-ordered", "cdc-ordered", "commit-gated-ordered"] {
        assert_eq!(verify(&p, &proto(id)).verdict, Verdict::Verified, "{id}");
    }
    // Without the requirement, INV-09 is not checked and the plain outbox verifies.
    let plain = scenario("db-first").unwrap();
    assert_eq!(verify(&plain, &proto("outbox")).verdict, Verdict::Verified);
    assert!(
        verify(&plain, &proto("outbox"))
            .properties
            .iter()
            .all(|x| x.id != PropId::Inv09)
    );
}

#[test]
fn ordered_synthesis_finds_only_ordered_designs() {
    let r = report("ordered-db-first");
    assert_eq!(r.outcome, Outcome::Solutions);
    assert_eq!(
        minimal_ids(r),
        [
            "db:C.eh|hrelay#|dedup",
            "db:C.eo|orelay#|dedup",
            "db:S>C.e|res+#|dedup"
        ]
    );
    for d in &r.minimal_verified {
        assert!(
            d.recognition
                .tactics
                .iter()
                .any(|t| t == "per-aggregate ordered relay (head-of-line)"),
            "{:?}",
            d.recognition
        );
    }
}

/// Aggregate keys are the concurrency scope: operations on different aggregates never
/// contend, so designs without an expected-version guard respect capacity there.
#[test]
fn different_aggregates_do_not_contend() {
    let contended = scenario("event-first").unwrap();
    let separate = scenario("two-aggregates").unwrap();
    assert!(rejected_by(&contended, "listen-to-yourself-unchecked").contains(&PropId::Inv08));
    assert_eq!(
        verify(&separate, &proto("listen-to-yourself-unchecked")).verdict,
        Verdict::Verified
    );
    let r = report("two-aggregates");
    assert_eq!(r.counts.inconclusive, 0);
    assert!(minimal_ids(r).contains(&"br:A|proj|dedup".to_string()));
}

#[test]
fn keys_are_validated() {
    let mut p = scenario("two-aggregates").unwrap();
    p.domain.keys = vec![0];
    assert!(p.validate().is_err());
    p.domain.keys = vec![0, 3];
    assert!(p.validate().is_err());
}

/// The journal design simulates; a journal outage refuses requests instead of
/// building a backlog, and unsafe retention is not simulated.
#[test]
fn journal_designs_simulate() {
    let w = order_confirmation();
    let d = simulate_design(&proto("event-sourcing-journal"), &w).unwrap();
    let run = &d.runs[0];
    assert!(run.accepted > 0);
    assert_eq!(run.unfinished.unpublished, 0);
    assert_eq!(run.unfinished.unmaterialized, 0);

    let mut w = outage_benchmark();
    w.failures.broker_outages.clear();
    w.failures.journal_outages = vec![Window {
        start_s: 60.0,
        end_s: 70.0,
    }];
    let d = simulate_design(&proto("event-sourcing-journal"), &w).unwrap();
    let run = &d.runs[0];
    assert!(run.rejected.unavailable > 0);
    assert_eq!(run.recoveries[0].resource, "journal");
    assert!(d.analytic.is_none());

    assert!(Plan::from_protocol(&proto("journal-unsafe-retention")).is_err());
}

/// A broker outage behind a journal backs up the relay, like an outbox: the analytic
/// benchmark (lambda*d, backlog/(mu - lambda)) applies to the journal relay too.
#[test]
fn journal_relay_matches_the_analytical_benchmark() {
    let d = simulate_design(&proto("event-sourcing-journal"), &outage_benchmark()).unwrap();
    let a = d.analytic.as_ref().expect("analytic check");
    assert_eq!(a.resource, "broker");
    let run = &d.runs[0];
    assert_eq!(run.rejected.unavailable, 0);
    let rec = &run.recoveries[0];
    // A couple of operations are still in flight through the projector at the peak.
    assert!(
        (a.expected_backlog - rec.peak_backlog as f64).abs() <= 3.0,
        "{a:?} {rec:?}"
    );
    let (exp, got) = (a.expected_clearance_s.unwrap(), rec.recovery_s.unwrap());
    assert!((exp - got).abs() / exp < 0.02, "{exp} vs {got}");
}

/// An ordered relay retries at the head of its aggregate's queue: with lost acks it
/// delivers the same events but never lets a later event overtake an earlier one.
#[test]
fn ordered_relay_retries_head_of_line() {
    let mut w = order_confirmation();
    w.failures.relay_ack_loss_probability = 0.05;
    let plain = simulate_design(&proto("outbox"), &w).unwrap();
    let ordered = simulate_design(&proto("outbox-ordered"), &w).unwrap();
    assert!(plain.runs[0].retries > 0 && ordered.runs[0].retries > 0);
    assert_eq!(ordered.runs[0].unfinished.unpublished, 0);
    assert_eq!(ordered.runs[0].duplicate_effects, 0);
}

/// An ordered relay holds back only operations on the retried operation's aggregate, so
/// its ordering delay shrinks as operations spread over more aggregates. An unordered
/// relay does not depend on how many aggregates there are.
#[test]
fn ordering_delay_is_per_aggregate() {
    let lag = |id: &str, aggregates: u32| {
        let mut w = order_confirmation();
        w.failures.broker_outages.clear();
        w.repetitions = 2;
        w.aggregates = aggregates;
        let d = simulate_design(&proto(id), &w).unwrap();
        assert_eq!(d.runs[0].unfinished.unpublished, 0);
        d.runs[0].publication_lag_ms.p99.unwrap()
    };
    let (one, many) = (lag("outbox-ordered", 1), lag("outbox-ordered", 1000));
    assert!(
        one > 3.0 * many,
        "one aggregate {one} ms, 1000 aggregates {many} ms"
    );
    assert_eq!(lag("outbox", 1), lag("outbox", 1000));
}

#[test]
fn aggregates_are_validated() {
    let mut w = order_confirmation();
    w.aggregates = 0;
    assert!(w.validate().is_err());
    w.aggregates = 1;
    assert!(w.validate().is_ok());
    // One aggregate is the default and is left out of the serialized workload.
    let json = serde_json::to_value(&w).unwrap();
    assert!(json.get("aggregates").is_none());
}

/// Every M3 scenario is searched completely (no candidate cap reached).
#[test]
fn m3_searches_are_complete() {
    for name in [
        "journal",
        "journal-db-first",
        "ordered-db-first",
        "two-aggregates",
    ] {
        assert!(!report(name).search.truncated, "{name} truncated");
    }
}

/// INV-10: every physical copy, not just the first, must respect per-aggregate order.
/// An ordered relay keeps first publications in order, but a copy re-sent after a lost
/// ACK lands behind a later event; only consumer dedup discards it.
#[test]
fn resent_copies_must_not_overtake_later_events() {
    let p = scenario("ordered-idempotent").unwrap();
    assert!(!p.requirements.at_most_once_effect);
    let r = verify(&p, &proto("outbox-ordered-no-dedup"));
    assert_eq!(r.verdict, Verdict::Rejected);
    let inv10 = r.properties.iter().find(|x| x.id == PropId::Inv10).unwrap();
    assert_eq!(inv10.verdict, Verdict::Rejected);
    // First publications stay in order: INV-09 alone would have accepted this design.
    let inv09 = r.properties.iter().find(|x| x.id == PropId::Inv09).unwrap();
    assert_ne!(inv09.verdict, Verdict::Rejected);
    let Some(Counterexample::Safety { trace, .. }) = &inv10.counterexample else {
        panic!("INV-10 should have a safety counterexample");
    };
    assert!(
        trace.iter().any(|s| s.action.contains("ACK lost")),
        "the counterexample re-sends a copy after a lost ACK"
    );

    for id in ["outbox-ordered", "cdc-ordered", "commit-gated-ordered"] {
        assert_eq!(verify(&p, &proto(id)).verdict, Verdict::Verified, "{id}");
    }
    // Without the ordering requirement neither property is checked.
    let unordered = scenario("db-first").unwrap();
    let r = verify(&unordered, &proto("outbox-ordered-no-dedup"));
    assert!(r.properties.iter().all(|x| x.id != PropId::Inv10));
}

/// Synthesis under an order-sensitive consumer without at-most-once: the ordered outbox
/// and CDC need dedup to discard re-sent copies, while commit-gated release (one visible
/// copy per staged event) keeps delivery order without it. The report states the
/// release assumption this depends on.
#[test]
fn ordered_idempotent_synthesis() {
    let r = synthesize(&scenario("ordered-idempotent").unwrap());
    assert_eq!(
        minimal_ids(&r),
        [
            "db:C.eh|hrelay#|dedup",
            "db:C.eo|orelay#|dedup",
            "db:S>C.e|res+#|nodedup"
        ]
    );
    let gated = r
        .minimal_verified
        .iter()
        .find(|d| d.report.protocol.dedup == keel::protocol::Dedup::None)
        .unwrap();
    assert!(gated.report.assumptions.iter().any(|a| a.starts_with(
        "Assumed (assumes.release_exactly_once): RELEASE consumes the staged event atomically"
    )));
}

/// Convergence alone admits a positional relay without dedup; a single-record re-send
/// needs dedup, and an unordered relay never converges.
#[test]
fn converging_idempotent_synthesis() {
    let r = synthesize(&scenario("converging-idempotent").unwrap());
    assert_eq!(
        minimal_ids(&r),
        [
            "db:C.eh|hrelay#|dedup",
            "db:C.eh|hrelay@|nodedup",
            "db:C.eo|orelay#|dedup",
            "db:C.eo|orelay@|nodedup"
        ]
    );
}

/// LIV-04: a relay that replays from a recorded position converges without dedup (the
/// newer event follows the stale copy again); one that re-sends a single record does not.
/// The positional relay still fails INV-10, which forbids the transient regression.
#[test]
fn replay_from_position_converges_without_dedup() {
    let p = scenario("converging-idempotent").unwrap();
    assert!(p.requirements.per_key_convergence && !p.requirements.per_key_order);
    assert_eq!(
        verify(&p, &proto("outbox-positional-no-dedup")).verdict,
        Verdict::Verified
    );
    for id in ["outbox-ordered-no-dedup", "outbox-no-dedup", "outbox"] {
        let r = verify(&p, &proto(id));
        assert_eq!(r.verdict, Verdict::Rejected, "{id}");
        let liv04 = r.properties.iter().find(|x| x.id == PropId::Liv04).unwrap();
        assert_eq!(liv04.verdict, Verdict::Rejected, "{id}");
    }
    for id in ["outbox-ordered", "commit-gated-ordered"] {
        assert_eq!(verify(&p, &proto(id)).verdict, Verdict::Verified, "{id}");
    }
    let strict = scenario("ordered-idempotent").unwrap();
    assert!(rejected_by(&strict, "outbox-positional-no-dedup").contains(&PropId::Inv10));
}

#[test]
fn positional_relays_must_be_ordered() {
    let mut p = proto("outbox-positional-no-dedup");
    p.workers[0] = keel::protocol::Worker::OutboxRelay {
        ordered: false,
        positional: true,
        unconfirmed: false,
        gives_up: false,
        skips_aged: false,
    };
    assert!(p.validate().is_err());
}

/// Append deduplication window: a late client retry of an unguarded append writes a
/// second record (INV-11); with an expected version the store recognizes the event at
/// its position and the retry is idempotent.
#[test]
fn late_retries_outside_the_append_dedup_window() {
    let mut p = scenario("journal").unwrap();
    p.failures.append_dedup_window = true;
    assert_eq!(
        verify(&p, &proto("event-sourcing-journal")).verdict,
        Verdict::Verified
    );

    p.domain.keys = vec![0, 1];
    let mut any = proto("event-sourcing-journal");
    any.steps = vec![keel::protocol::Step::Journal { guard: false }];
    any.workers
        .retain(|w| !matches!(w, keel::protocol::Worker::JournalExpiry { .. }));
    let r = verify(&p, &any);
    assert_eq!(r.verdict, Verdict::Rejected);
    let inv11 = r.properties.iter().find(|x| x.id == PropId::Inv11).unwrap();
    assert_eq!(inv11.verdict, Verdict::Rejected);

    // Without the failure neither property is checked and existing results are unchanged.
    let plain = scenario("journal").unwrap();
    let r = verify(&plain, &proto("event-sourcing-journal"));
    assert!(
        r.properties
            .iter()
            .all(|x| x.id != PropId::Inv11 && x.id != PropId::Inv12)
    );
}
