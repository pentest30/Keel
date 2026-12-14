//! An honest semantics: every exclusion the primitives make is a named hypothesis
//! (`assumes`). Without it Keel takes the worst case, or answers UNKNOWN when it cannot
//! model the worst case; every VERIFIED property lists the hypotheses it depends on.

use keel::catalog::{self, db_first_problem};
use keel::hypotheses::{Hypothesis, OutsideModel};
use keel::protocol::Protocol;
use keel::spec::Problem;
use keel::verify::{CandidateReport, PropId, Verdict, verify};

fn proto(id: &str) -> Protocol {
    catalog::get(id).unwrap_or_else(|| panic!("no protocol {id}"))
}

fn prop(r: &CandidateReport, id: PropId) -> Verdict {
    r.properties
        .iter()
        .find(|p| p.id == id)
        .unwrap_or_else(|| panic!("{} not checked", id.code()))
        .verdict
}

/// The db-first problem asserting every hypothesis but `without`.
fn all_but(without: &[Hypothesis]) -> Problem {
    let mut p = db_first_problem();
    for h in without {
        p.assumes.remove(h);
    }
    p
}

/// A problem that asserts nothing: the worst case everywhere.
fn worst_case() -> Problem {
    let mut p = db_first_problem();
    p.assumes.clear();
    p
}

#[test]
fn the_catalog_states_every_hypothesis_and_keeps_its_verdict() {
    let r = verify(&db_first_problem(), &proto("outbox"));
    assert_eq!(r.verdict, Verdict::Verified, "{:?}", r.reasons);
    let inv04 = r.properties.iter().find(|p| p.id == PropId::Inv04).unwrap();
    for h in ["assumes.consumer_dedup_kept", "assumes.single_consumer"] {
        assert!(
            inv04.depends_on.iter().any(|d| d == h),
            "{:?}",
            inv04.depends_on
        );
    }
    assert!(r.depends_on.last().unwrap().starts_with("bounds:"));
}

#[test]
fn without_any_hypothesis_nothing_in_the_catalog_is_verified() {
    let p = worst_case();
    for d in catalog::all() {
        let r = verify(&p, &d);
        assert_ne!(
            r.verdict,
            Verdict::Verified,
            "{} verified in the worst case",
            d.id
        );
        for x in &r.properties {
            if x.verdict == Verdict::Verified {
                assert!(
                    x.depends_on.iter().all(|d| !d.starts_with("assumes.")),
                    "{} {} depends on an unasserted hypothesis",
                    d.id,
                    x.id.code()
                );
            }
        }
    }
}

#[test]
fn a_verified_property_never_rests_on_an_unasserted_unmodeled_hypothesis() {
    for h in Hypothesis::ALL.into_iter().filter(|h| !h.modeled()) {
        let p = all_but(&[h]);
        for d in catalog::all() {
            if !h.applies(&p, &d) {
                continue;
            }
            let r = verify(&p, &d);
            for id in h.affects() {
                if let Some(x) = r.properties.iter().find(|x| x.id == *id) {
                    assert_ne!(
                        x.verdict,
                        Verdict::Verified,
                        "{} {} verified without {}",
                        d.id,
                        id.code(),
                        h.key()
                    );
                }
            }
        }
    }
}

/// A debit whose commit is not keyed by operation id. The commit succeeds, the handler
/// sees a failure, the client retries, and the account is debited twice. Benchmark 2's
/// case 4.3, as encoded during the run, is in `tests/benchmark2.rs`.
#[test]
fn a_replayed_commit_debits_twice() {
    let mut p = all_but(&[
        Hypothesis::CommitReplayIsNoop,
        Hypothesis::CommitOutcomeKnown,
    ]);
    p.failures.max_crashes = 0;
    // Enough stock for the replayed debit to pass the in-transaction check.
    p.domain.quantities = vec![30, 30];
    let r = verify(&p, &proto("outbox"));
    assert_eq!(prop(&r, PropId::Inv13), Verdict::Rejected);
    assert_eq!(r.verdict, Verdict::Rejected);
    // The same design with the hypothesis asserted: verified, and INV-13 says so.
    let r = verify(&db_first_problem(), &proto("outbox"));
    let inv13 = r.properties.iter().find(|x| x.id == PropId::Inv13).unwrap();
    assert_eq!(inv13.verdict, Verdict::Verified);
    assert!(
        inv13
            .depends_on
            .iter()
            .any(|d| d == "assumes.commit_replay_is_noop")
    );
}

/// When the replayed debit no longer fits, the check rejects it and the client is told
/// "rejected" for a debit already recorded.
#[test]
fn a_replayed_commit_that_no_longer_fits_reports_a_false_rejection() {
    let p = all_but(&[
        Hypothesis::CommitReplayIsNoop,
        Hypothesis::CommitOutcomeKnown,
    ]);
    let r = verify(&p, &proto("outbox"));
    assert_eq!(prop(&r, PropId::Inv12), Verdict::Rejected);
}

/// A crash after the commit and before the next step is enough, even when the outcome
/// is always known. A handler whose only step is the commit has nothing left to crash in.
#[test]
fn a_crash_then_a_retry_replays_the_commit() {
    let mut p = all_but(&[Hypothesis::CommitReplayIsNoop]);
    p.domain.quantities = vec![30, 30];
    let r = verify(&p, &proto("dual-write-db-first"));
    assert_eq!(prop(&r, PropId::Inv13), Verdict::Rejected);
    let r = verify(&p, &proto("outbox"));
    assert_eq!(prop(&r, PropId::Inv13), Verdict::Verified);
}

/// A relay that marks a range of rows sent. A row committed late falls inside the range
/// without having been sent: it is lost. Benchmark 2's case 3.1, as encoded during the
/// run, is in `tests/benchmark2.rs`.
#[test]
fn a_relay_that_marks_a_range_loses_a_row() {
    let mut p = all_but(&[Hypothesis::RelayMarksOnlySentRows]);
    // Two decisions that both fit, so both rows exist.
    p.domain.quantities = vec![30, 30];
    let r = verify(&p, &proto("outbox"));
    assert_eq!(prop(&r, PropId::Inv03), Verdict::Rejected);
    assert_eq!(r.verdict, Verdict::Rejected);
    // With one decision, no range can cover another row.
    p.domain.quantities = vec![30];
    let r = verify(&p, &proto("outbox"));
    assert_eq!(prop(&r, PropId::Inv03), Verdict::Verified);
}

/// Range marking crosses aggregates: the groups are not explored separately then.
#[test]
fn range_marking_crosses_aggregates() {
    let mut p = all_but(&[Hypothesis::RelayMarksOnlySentRows]);
    p.domain.keys = vec![0, 1];
    let r = verify(&p, &proto("outbox"));
    assert_eq!(r.exploration.groups, 1);
    assert_eq!(prop(&r, PropId::Inv03), Verdict::Rejected);
}

#[test]
fn an_unmodeled_hypothesis_makes_what_it_affects_unknown() {
    let p = all_but(&[Hypothesis::SingleConsumer]);
    let r = verify(&p, &proto("outbox"));
    assert_eq!(prop(&r, PropId::Inv04), Verdict::Unknown);
    assert_eq!(prop(&r, PropId::Inv01), Verdict::Verified);
    assert_eq!(r.verdict, Verdict::Unknown);
}

#[test]
fn a_mechanism_outside_the_vocabulary_gives_unknown() {
    let mut d = proto("outbox");
    d.outside_model.push(OutsideModel {
        mechanism: "the relay claims rows with a lease that can expire mid-send".into(),
        affects: vec![PropId::Inv04, PropId::Liv01],
    });
    let r = verify(&db_first_problem(), &d);
    assert_eq!(prop(&r, PropId::Inv04), Verdict::Unknown);
    assert_eq!(prop(&r, PropId::Liv01), Verdict::Unknown);
    assert_eq!(prop(&r, PropId::Inv03), Verdict::Verified);
    assert_eq!(r.verdict, Verdict::Unknown);
    // Without `affects`, every property it could make hold.
    d.outside_model[0].affects.clear();
    let r = verify(&db_first_problem(), &d);
    assert!(r.properties.iter().all(|x| x.verdict != Verdict::Verified));
}

#[test]
fn hypotheses_round_trip_through_json() {
    let mut p = worst_case();
    p.assumes.insert(Hypothesis::FairProgress);
    let json = serde_json::to_value(&p).unwrap();
    assert_eq!(json["assumes"], serde_json::json!(["fair_progress"]));
    let back: Problem = serde_json::from_value(json).unwrap();
    assert_eq!(back, p);
    let mut bad = serde_json::to_value(&p).unwrap();
    bad["assumes"] = serde_json::json!(["exactly_once"]);
    assert!(serde_json::from_value::<Problem>(bad).is_err());
}

/// A projector whose checkpoint is not atomic with its effect can skip the effect for
/// good: without the hypothesis, materialization is not verified.
#[test]
fn a_non_atomic_projector_checkpoint_leaves_materialization_unknown() {
    let p = all_but(&[Hypothesis::ProjectorCheckpointAtomic]);
    let d = catalog::all()
        .into_iter()
        .find(|d| Hypothesis::ProjectorCheckpointAtomic.applies(&p, d))
        .expect("a catalog design with a projector");
    let r = verify(&p, &d);
    for id in [PropId::Inv06, PropId::Liv02] {
        if let Some(x) = r.properties.iter().find(|x| x.id == id) {
            assert_ne!(x.verdict, Verdict::Verified, "{} {}", d.id, id.code());
        }
    }
}

/// A stock range is explored value by value: a property is violated in the range exactly
/// when it is violated at one of its stocks.
#[test]
fn a_stock_range_is_the_union_of_its_stocks() {
    let mut p = all_but(&[
        Hypothesis::CommitReplayIsNoop,
        Hypothesis::CommitOutcomeKnown,
    ]);
    p.failures.max_crashes = 0;
    p.domain.quantities = vec![30];
    // 30 at stock 30 to 59 (one debit fits), twice at 60 and above.
    p.domain.stock = 58;
    let low = verify(&p, &proto("outbox"));
    assert_eq!(prop(&low, PropId::Inv13), Verdict::Verified);
    p.domain.stock_max = Some(60);
    let range = verify(&p, &proto("outbox"));
    let inv13 = range
        .properties
        .iter()
        .find(|x| x.id == PropId::Inv13)
        .unwrap();
    assert_eq!(inv13.verdict, Verdict::Rejected);
    assert!(
        inv13.detail.starts_with("with stock 60:"),
        "{}",
        inv13.detail
    );
    assert_eq!(range.exploration.groups, 3);
    for (max, ok) in [(Some(57), false), (Some(89), true), (Some(90), false)] {
        p.domain.stock_max = max;
        assert_eq!(p.validate().is_ok(), ok, "{max:?}");
    }
}
