//! An honest semantics: every exclusion the primitives make is a named hypothesis
//! (`assumes`). Without it Keel takes the worst case, or answers UNKNOWN when it cannot
//! model the worst case; every VERIFIED property lists the hypotheses it depends on.

use keel::ablation::{Cause, Need, Support, judge};
use keel::catalog::{self, db_first_problem};
use keel::evidence::Evidence;
use keel::explore::explore;
use keel::hypotheses::{Component, Hypothesis, OutsideModel};
use keel::protocol::{Dedup, Protocol, Step, Worker};
use keel::spec::Problem;
use keel::verify::{CandidateReport, Counterexample, PropId, Verdict, verify};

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
    for h in [
        "assumes.consumer_dedup_kept",
        "assumes.single_instance(consumer)",
    ] {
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
    let p = all_but(&[Hypothesis::SingleInstance(Component::Consumer)]);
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

fn cite(source: &str, quote: &str) -> Vec<keel::evidence::Evidence> {
    vec![keel::evidence::Evidence {
        source: source.into(),
        line: Some(1),
        end_line: None,
        quote: Some(quote.into()),
        note: None,
    }]
}

/// The main verdict comes from the ablation: VERIFIED only when each hypothesis a property
/// may need has a source, CONDITIONAL while one has none, REJECTED when one it needs is
/// contradicted. The worst case is shown beside it.
#[test]
fn the_main_verdict_rests_on_sourced_hypotheses() {
    let d = proto("outbox");
    let mut p = db_first_problem();
    let j = judge(&p, &d);
    assert_eq!(j.verdict, Verdict::Conditional, "{:?}", j.reasons);
    let inv04 = j
        .properties
        .iter()
        .find(|x| x.property == PropId::Inv04)
        .unwrap();
    assert_eq!(inv04.verdict, Verdict::Conditional);
    assert!(
        inv04
            .premises
            .iter()
            .any(|m| m.hypotheses == [Hypothesis::ConsumerDedupKept]
                && m.need == Need::Needed
                && m.support == Support::Unsourced)
    );
    assert_eq!(j.worst_case.verdict, Verdict::Rejected);

    // A source for every hypothesis: VERIFIED, and each property lists what it rests on.
    for h in Hypothesis::ALL {
        p.evidence.insert(
            format!("assumes.{}", h.key()),
            cite("design-notes.md", "stated"),
        );
    }
    let j = judge(&p, &d);
    assert_eq!(j.verdict, Verdict::Verified, "{:?}", j.reasons);
    let inv04 = j
        .properties
        .iter()
        .find(|x| x.property == PropId::Inv04)
        .unwrap();
    assert!(
        inv04
            .depends_on
            .contains(&"assumes.consumer_dedup_kept".to_string()),
        "{:?}",
        inv04.depends_on
    );
    assert!(j.depends_on.last().unwrap().starts_with("bounds:"));

    // The sources contradict a needed hypothesis: REJECTED, with the trace it excluded.
    p.evidence.remove("assumes.consumer_dedup_kept");
    p.assumes.remove(&Hypothesis::ConsumerDedupKept);
    p.contradicted_by.insert(
        Hypothesis::ConsumerDedupKept,
        cite("retention.md", "dedup ids are purged after 7 days"),
    );
    assert!(p.validate().is_ok());
    let j = judge(&p, &d);
    assert_eq!(j.verdict, Verdict::Rejected);
    let inv04 = j
        .properties
        .iter()
        .find(|x| x.property == PropId::Inv04)
        .unwrap();
    assert_eq!(inv04.verdict, Verdict::Rejected);
    assert!(inv04.detail.contains("retention.md"), "{}", inv04.detail);
    assert!(inv04.counterexample.is_some());

    // A contradicted hypothesis cannot be asserted, nor sourced.
    p.assumes.insert(Hypothesis::ConsumerDedupKept);
    let errors = p.validate().unwrap_err();
    assert!(
        errors.iter().any(|e| e.contains("also asserted")),
        "{errors:?}"
    );
}

/// `single_instance(<component>)` names any component, and parses back.
#[test]
fn single_instance_is_one_hypothesis_per_component() {
    for c in Component::ALL {
        let h = Hypothesis::SingleInstance(c);
        assert_eq!(Hypothesis::parse(&h.key()), Some(h));
    }
    assert_eq!(
        Hypothesis::parse("single_instance( projector )"),
        Some(Hypothesis::SingleInstance(Component::Projector))
    );
    assert_eq!(Hypothesis::parse("single_instance(sweeper)"), None);
    let with = |name: &str| {
        let mut v = serde_json::to_value(db_first_problem()).unwrap();
        v["assumes"] = serde_json::json!([name]);
        serde_json::from_value::<Problem>(v)
    };
    let p = with("single_instance(outbox_relay)").unwrap();
    assert!(p.assumes(Hypothesis::SingleInstance(Component::OutboxRelay)));
    let e = with("single_instance(sweeper)").unwrap_err().to_string();
    assert!(e.contains("single_instance(<component>)"), "{e}");

    // Several relay instances: what they could break is UNKNOWN, never VERIFIED.
    let r = verify(
        &all_but(&[Hypothesis::SingleInstance(Component::OutboxRelay)]),
        &proto("outbox"),
    );
    assert_eq!(prop(&r, PropId::Inv04), Verdict::Unknown);
    assert_eq!(prop(&r, PropId::Inv01), Verdict::Verified);
}

/// A contradicted premise that Keel does not model gives UNKNOWN, with its own cause and
/// citation, apart from the ordinary UNKNOWN of a mechanism outside the model.
#[test]
fn a_contradicted_unmodeled_premise_is_unknown_with_its_citation() {
    let d = proto("outbox");
    let mut p = db_first_problem();
    let h = Hypothesis::SingleInstance(Component::Consumer);
    p.assumes.remove(&h);
    p.contradicted_by
        .insert(h, cite("deploy.yaml", "replicas: 3 # competing consumers"));
    let j = judge(&p, &d);
    let inv04 = j
        .properties
        .iter()
        .find(|x| x.property == PropId::Inv04)
        .unwrap();
    assert_eq!(inv04.verdict, Verdict::Unknown);
    assert_eq!(inv04.cause, Cause::ContradictedPremise);
    assert!(
        inv04.detail.starts_with("contradicted premise:"),
        "{}",
        inv04.detail
    );
    assert!(inv04.detail.contains("deploy.yaml:1"), "{}", inv04.detail);
    assert!(
        j.reasons
            .iter()
            .any(|r| r.starts_with("INV-04") && r.contains("(contradicted premise)")),
        "{:?}",
        j.reasons
    );

    // An ordinary UNKNOWN: a mechanism outside the model.
    let mut d = proto("outbox");
    d.outside_model.push(OutsideModel {
        mechanism: "a lease that can expire mid-send".into(),
        affects: vec![PropId::Inv04],
    });
    let j = judge(&db_first_problem(), &d);
    let inv04 = j
        .properties
        .iter()
        .find(|x| x.property == PropId::Inv04)
        .unwrap();
    assert_eq!(inv04.verdict, Verdict::Unknown);
    assert_eq!(inv04.cause, Cause::EveryHypothesis);
}

/// INV-14 (added after Brighter): a confirmed message stays held by the broker until a
/// consumer takes it. Checked only when required. Keel has no trace of a broker dropping a
/// confirmed message, so the property is decided by broker_keeps_accepted alone: VERIFIED
/// with it, UNKNOWN without it, never VERIFIED by default.
#[test]
fn a_held_message_rests_on_the_broker_premise_alone() {
    let mut p = db_first_problem();
    assert!(
        !verify(&p, &proto("outbox"))
            .properties
            .iter()
            .any(|x| x.id == PropId::Inv14)
    );
    p.requirements.broker_holds_confirmed = true;
    assert_eq!(
        prop(&verify(&p, &proto("outbox")), PropId::Inv14),
        Verdict::Verified
    );
    p.assumes.remove(&Hypothesis::BrokerKeepsAccepted);
    let r = verify(&p, &proto("outbox"));
    assert_eq!(prop(&r, PropId::Inv14), Verdict::Unknown);
    assert_eq!(prop(&r, PropId::Inv01), Verdict::Verified);
}

/// The weaker variants of a design: the ones the hypotheses about the relay, the commit,
/// the consumer and the batches speak of.
fn variants(d: &Protocol) -> Vec<Protocol> {
    let mut out = vec![d.clone()];
    let mut add = |name: &str, change: &dyn Fn(&mut Protocol)| {
        let mut v = d.clone();
        change(&mut v);
        if v != *d {
            v.id = format!("{} ({name})", d.id);
            out.push(v);
        }
    };
    add("the commit swallows errors", &|v| {
        for s in &mut v.steps {
            if let Step::DbCommit {
                swallows_errors, ..
            } = s
            {
                *swallows_errors = true;
            }
        }
    });
    add("the relay is unconfirmed", &|v| {
        for w in &mut v.workers {
            if let Worker::OutboxRelay { unconfirmed, .. } = w {
                *unconfirmed = true;
            }
        }
    });
    add("the relay gives up", &|v| {
        for w in &mut v.workers {
            if let Worker::OutboxRelay { gives_up, .. } = w {
                *gives_up = true;
            }
        }
    });
    add("no dedup", &|v| v.dedup = Dedup::None);
    add("in batches", &|v| {
        v.batched = v.workers.iter().map(Component::of).collect();
    });
    add("the commit only checks", &|v| {
        for s in &mut v.steps {
            if let Step::DbCommit {
                effect,
                outbox,
                history,
                ..
            } = s
            {
                (*effect, *outbox, *history) = (false, false, false);
            }
        }
    });
    out
}

/// A modeled hypothesis that does not apply to a design is never withdrawn from it, so
/// the main verdict would not see the traces it hides: there must be none.
///
/// It compares the first 400 states of each graph, breadth first. Run once with 60,000
/// (2026-12-23), it found nothing more.
#[test]
fn a_hypothesis_that_does_not_apply_hides_no_trace() {
    let found: Vec<String> = std::thread::scope(|s| {
        let runs: Vec<_> = catalog::SCENARIOS
            .iter()
            .map(|name| {
                s.spawn(move || {
                    let p = catalog::scenario(name).unwrap();
                    let mut found = Vec::new();
                    for d in catalog::all().iter().flat_map(variants) {
                        let all = explore(&p, &d, 400);
                        for h in Hypothesis::ALL.into_iter().filter(|h| h.modeled()) {
                            if h.applies(&p, &d) {
                                continue;
                            }
                            let mut q = p.clone();
                            q.assumes.remove(&h);
                            let without = explore(&q, &d, 400);
                            if without.states != all.states || without.labels != all.labels {
                                found.push(format!("{name}: {} without {}", d.id, h.key()));
                            }
                        }
                    }
                    found
                })
            })
            .collect();
        runs.into_iter().flat_map(|r| r.join().unwrap()).collect()
    });
    assert!(
        found.is_empty(),
        "{} cases:\n{}",
        found.len(),
        found.join("\n")
    );
}

/// Sources for every hypothesis but `without`.
fn sourced_but(p: &Problem, without: Hypothesis) -> Problem {
    let mut p = p.clone();
    p.assumes.remove(&without);
    for h in p.assumes.clone() {
        p.evidence
            .insert(format!("assumes.{}", h.key()), cited("docs/design.md"));
    }
    p
}

fn cited(source: &str) -> Vec<Evidence> {
    vec![serde_json::from_value(serde_json::json!({ "source": source })).unwrap()]
}

/// A handler that ignores the failure of its only write goes on to the next step: with
/// `commit-gated`, it releases an event whose effect was never made.
#[test]
fn a_commit_with_one_write_rests_on_its_error_being_propagated() {
    const H: Hypothesis = Hypothesis::CommitErrorsPropagate;
    let mut p = sourced_but(&db_first_problem(), H);
    let d = proto("commit-gated");
    let j = judge(&p, &d);
    assert_eq!(
        j.verdict,
        Verdict::Conditional,
        "nothing is known: {:?}",
        j.reasons
    );

    p.contradicted_by.insert(H, cited("src/handler.cs"));
    assert!(p.validate().is_ok(), "{:?}", p.validate());
    let j = judge(&p, &d);
    assert_eq!(
        j.verdict,
        Verdict::Rejected,
        "contradicted: {:?}",
        j.reasons
    );
    for id in [PropId::Inv05, PropId::Inv06, PropId::Liv02] {
        let x = j.properties.iter().find(|x| x.property == id).unwrap();
        assert_eq!(x.verdict, Verdict::Rejected, "{}", id.code());
    }

    // A commit that writes nothing has no write that can fail.
    let checks_only = variants(&d).pop().unwrap();
    assert!(checks_only.id.ends_with("(the commit only checks)"));
    assert!(!H.applies(&p, &checks_only));
}

/// `STAGE -> DB_COMMIT -> RELEASE` with nothing to resolve a staged event, on a system
/// where nothing fails and both operations fit in the stock.
fn staged_without_resolver() -> (Problem, Protocol) {
    let mut p = db_first_problem();
    p.domain.quantities = vec![40, 40];
    p.failures.max_crashes = 0;
    p.failures.client_retries = false;
    p.failures.lost_acks = false;
    p.failures.db_rollback = false;
    p.failures.broker_unavailable = false;
    let mut d = proto("commit-gated");
    d.id = "stage-commit-release".into();
    d.workers.clear();
    (p, d)
}

fn labels(g: &keel::explore::Graph) -> Vec<&str> {
    g.labels.iter().map(String::as_str).collect()
}

/// The broker accepts a STAGE and the handler sees a failure: without a resolver, nothing
/// ever releases or discards the event.
#[test]
fn a_stage_whose_response_is_lost_stays_staged_without_a_resolver() {
    const H: Hypothesis = Hypothesis::SendOutcomeKnown;
    let (p, d) = staged_without_resolver();
    let r = verify(&p, &d);
    assert_eq!(r.verdict, Verdict::Verified, "{:?}", r.reasons);

    assert!(H.applies(&p, &d));
    assert!(H.affects().contains(&PropId::Liv05));
    let mut q = sourced_but(&p, H);
    q.contradicted_by.insert(H, cited("src/handler.cs"));
    let j = judge(&q, &d);
    let x = j
        .properties
        .iter()
        .find(|x| x.property == PropId::Liv05)
        .unwrap();
    assert_eq!(x.verdict, Verdict::Rejected, "{}", x.detail);
    let Some(Counterexample::Liveness { op, prefix, .. }) = &x.counterexample else {
        panic!("{:?}", x.counterexample);
    };
    let actions: Vec<&str> = prefix.iter().map(|s| s.action.as_str()).collect();
    let lost = format!("{op}: STAGE accepted, but the handler sees a failure (response lost)");
    assert!(actions.contains(&lost.as_str()), "{actions:?}");
}

/// With a resolver, the event is discarded: the hypothesis is not needed for LIV-05.
#[test]
fn a_resolver_resolves_a_stage_whose_response_is_lost() {
    let mut p = db_first_problem();
    let d = proto("commit-gated");
    assert_eq!(verify(&p, &d).verdict, Verdict::Verified);
    p.assumes.remove(&Hypothesis::SendOutcomeKnown);
    let g = explore(&p, &d, 500_000);
    assert!(g.complete);
    assert!(labels(&g).iter().any(|l| l.contains("STAGE accepted, but")));
    let r = verify(&p, &d);
    assert_eq!(prop(&r, PropId::Liv05), Verdict::Verified);
}

/// The response of a RELEASE can be lost once the broker released the event, and only
/// then: a refused release, or one with nothing to release, was not accepted.
#[test]
fn a_release_whose_response_is_lost_published_the_event() {
    let (mut p, d) = staged_without_resolver();
    p.assumes.remove(&Hypothesis::SendOutcomeKnown);
    let g = explore(&p, &d, 500_000);
    const LOST: &str = "RELEASE accepted [P], but the handler sees a failure (response lost)";
    let mut seen = 0;
    for (from, edges) in g.edges.iter().enumerate() {
        for &(label, to) in edges {
            if g.labels[label as usize].ends_with(LOST) {
                assert!(!g.fair[label as usize]);
                let e = usize::from(g.labels[label as usize].starts_with("op2"));
                let (a, b) = (
                    &g.states[from].durable[e],
                    &g.states[to as usize].durable[e],
                );
                assert!(a.staged && a.a() && !b.staged && b.p());
                seen += 1;
            }
        }
    }
    assert!(seen > 0);
}

fn rejected(r: &CandidateReport, id: PropId) -> bool {
    r.properties
        .iter()
        .any(|x| x.id == id && x.verdict == Verdict::Rejected)
}

/// `affects` is a list written by hand: every property whose verdict changes when a
/// modeled hypothesis alone is withdrawn must be in it.
#[test]
fn a_modeled_hypothesis_affects_every_property_it_changes() {
    let found: Vec<String> = std::thread::scope(|s| {
        // On the nine scenarios it takes over a minute. LIV-04 is only required by the
        // last one, whose graphs are the largest: one design is enough there.
        let runs: Vec<_> = [
            ("db-first", None),
            ("journal", None),
            ("converging-idempotent", Some("outbox-ordered")),
        ]
        .into_iter()
        .map(|(name, only)| {
            s.spawn(move || {
                let p = catalog::scenario(name).unwrap();
                let mut found = Vec::new();
                let designs = catalog::all().into_iter();
                for d in designs.filter(|d| only.is_none_or(|o| d.id == o)) {
                    let all = verify(&p, &d);
                    for h in Hypothesis::ALL.into_iter().filter(|h| h.modeled()) {
                        if !h.applies(&p, &d) {
                            continue;
                        }
                        let mut q = p.clone();
                        q.assumes.remove(&h);
                        for x in verify(&q, &d).properties {
                            if x.verdict == Verdict::Rejected
                                && !rejected(&all, x.id)
                                && !h.affects().contains(&x.id)
                            {
                                let id = x.id.code();
                                found.push(format!("{} {id} ({name}, {})", h.key(), d.id));
                            }
                        }
                    }
                }
                found
            })
        })
        .collect();
        runs.into_iter().flat_map(|r| r.join().unwrap()).collect()
    });
    assert!(
        found.is_empty(),
        "{} cases:\n{}",
        found.len(),
        found.join("\n")
    );
}

/// A consumer keeps a record of what it consumed: in a design that sends nothing, no
/// hypothesis is about it.
#[test]
fn the_consumers_record_matters_only_when_something_is_sent() {
    use keel::hypotheses::Hypothesis::ConsumerDedupKept;
    let p = keel::catalog::scenario("db-first").unwrap();
    let mut d = keel::catalog::get("outbox").unwrap();
    assert!(ConsumerDedupKept.applies(&p, &d));
    d.workers.clear();
    assert!(!ConsumerDedupKept.applies(&p, &d));
}
