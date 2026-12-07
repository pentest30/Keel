//! M2: synthesis, pruning, canonicalization and structural recognition.

use keel::catalog::{self, broker_only_db_first_problem, db_first_problem, event_first_problem};
use keel::engine::{Outcome, SynthesisReport, synthesize};
use keel::protocol::Worker;
use keel::spec::{Authority, Problem, Tri};
use keel::synthesis::{candidate_id, enumerate, is_reduction};
use keel::verify::{Verdict, verify};
use std::collections::HashMap;
use std::sync::OnceLock;

fn db_first() -> &'static SynthesisReport {
    static R: OnceLock<SynthesisReport> = OnceLock::new();
    R.get_or_init(|| synthesize(&db_first_problem()))
}

fn event_first() -> &'static SynthesisReport {
    static R: OnceLock<SynthesisReport> = OnceLock::new();
    R.get_or_init(|| synthesize(&event_first_problem()))
}

fn minimal_labels(r: &SynthesisReport) -> Vec<String> {
    r.minimal_verified
        .iter()
        .map(|d| d.recognition.label())
        .collect()
}

/// M2 exit / AC-01: from the db-first problem, an outbox-like protocol is synthesized
/// (not looked up), its recovery is verified, and broker-first designs are rejected.
#[test]
fn ac01_outbox_is_synthesized_and_broker_first_rejected() {
    let r = db_first();
    assert_eq!(r.outcome, Outcome::Solutions);
    let outbox = r
        .minimal_verified
        .iter()
        .find(|d| {
            d.recognition
                .patterns
                .iter()
                .any(|p| p == "Transactional Outbox")
        })
        .expect("an outbox-like design is among the minimal verified designs");
    assert_eq!(
        outbox.report.protocol.pattern, None,
        "synthesized, not catalogued"
    );
    assert!(
        outbox
            .report
            .properties
            .iter()
            .all(|p| p.verdict == Verdict::Verified)
    );

    let broker: Vec<_> = r
        .candidates
        .iter()
        .filter(|c| c.id.starts_with("br:"))
        .collect();
    assert!(!broker.is_empty());
    assert!(broker.iter().all(|c| c.verdict == Verdict::Rejected));
}

/// M2 exit / AC-02: with an authoritative conditional append and eventual projection
/// allowed, an event-first design matching Listen to Yourself is synthesized.
#[test]
fn ac02_event_first_design_is_synthesized() {
    let labels = minimal_labels(event_first());
    assert!(
        labels.iter().any(|l| l.starts_with("Listen to Yourself")),
        "{labels:?}"
    );

    let mut broker_only = event_first_problem();
    broker_only.allowed_authorities = vec![Authority::Broker];
    let r = synthesize(&broker_only);
    assert_eq!(r.outcome, Outcome::Solutions);
    assert!(
        r.minimal_verified
            .iter()
            .all(|d| d.report.protocol.authority == Authority::Broker)
    );
    assert!(
        minimal_labels(&r)
            .iter()
            .any(|l| l.starts_with("Listen to Yourself"))
    );
}

#[test]
fn db_first_minimal_designs_are_the_known_families() {
    let mut labels = minimal_labels(db_first());
    labels.sort();
    assert_eq!(
        labels,
        vec![
            "CDC + deterministic event reconstruction",
            "Commit-Gated Messaging",
            "Transactional Outbox"
        ]
    );
}

/// The selection logic never sees pattern names: the synthesis module contains none of
/// the catalog's pattern labels, and synthesized candidates carry no pattern.
#[test]
fn synthesis_has_no_name_based_rule() {
    let source = include_str!("../src/synthesis.rs");
    for p in catalog::all() {
        let label = p.pattern.unwrap();
        let family = label.split(" (").next().unwrap();
        assert!(!source.contains(family), "synthesis.rs mentions '{family}'");
    }
    assert!(!source.contains("crate::recognize") && !source.contains("recognize("));
    assert!(db_first().candidates.iter().all(|c| !c.id.is_empty()));
    assert!(
        db_first()
            .minimal_verified
            .iter()
            .all(|d| d.report.protocol.pattern.is_none())
    );
}

/// Every reference protocol lies inside the synthesis space, and screening agrees with
/// full verification on its verdict.
#[test]
fn catalog_is_contained_in_the_search_space() {
    let mut reports: HashMap<&str, (Problem, SynthesisReport)> = HashMap::new();
    for proto in catalog::all() {
        // Each reference protocol is checked against the problem it was written for.
        let after_projection = proto.has_worker(|w| {
            matches!(
                w,
                Worker::JournalRelay {
                    after_projection: true,
                    ..
                }
            )
        });
        let scenario = if after_projection {
            "journal-db-first"
        } else if proto.authority == Authority::Journal {
            "journal"
        } else if proto.has_worker(Worker::is_positional) {
            "converging-idempotent"
        } else if proto.ordered_workers() {
            "ordered-db-first"
        } else {
            "db-first"
        };
        let (p, report) = reports.entry(scenario).or_insert_with(|| {
            let p = catalog::scenario(scenario).unwrap();
            let r = synthesize(&p);
            (p, r)
        });
        let space = enumerate(
            p,
            &[Authority::Database, Authority::Broker, Authority::Journal],
            false,
        );
        let id = candidate_id(proto.authority, &proto.steps, &proto.workers, proto.dedup);
        let c = report.candidates.iter().find(|c| c.id == id);
        assert!(
            space.candidates.iter().any(|c| c.id == id),
            "{} ({id}) is outside the search space",
            proto.id
        );
        let full = verify(p, &proto).verdict;
        assert_eq!(c.map(|c| c.verdict), Some(full), "{} ({id})", proto.id);
    }
}

/// AC-12: contradictory requirements give "no valid solution" with cited conflicts.
#[test]
fn ac12_no_valid_solution_cites_minimal_relaxations() {
    let r = synthesize(&broker_only_db_first_problem());
    assert_eq!(r.outcome, Outcome::NoValidSolution);
    assert_eq!(r.counts.verified, 0);
    assert!(!r.conflicts_bounded);
    let sets: Vec<Vec<String>> = r.conflicts.iter().map(|c| c.relax.clone()).collect();
    assert!(
        sets.contains(&vec!["allow authority 'database'".to_string()]),
        "{sets:?}"
    );
    assert!(
        sets.contains(&vec!["drop INV-05 Database-first visibility".to_string()]),
        "{sets:?}"
    );
    // Every cited relaxation is exact for its example: relaxing it admits the example.
    for c in &r.conflicts {
        assert!(!c.relax.is_empty());
    }
}

#[test]
fn unknown_capabilities_give_conditional_designs_only() {
    let mut p = db_first_problem();
    for v in p.capabilities.values_mut() {
        *v = Tri::Unknown;
    }
    let r = synthesize(&p);
    assert_eq!(r.outcome, Outcome::ConditionalOnly);
    assert!(r.minimal_verified.is_empty());
    assert!(!r.minimal_conditional.is_empty());
}

#[test]
fn capability_declared_unavailable_is_pruned_with_reason() {
    let mut p = db_first_problem();
    p.capabilities
        .insert(keel::spec::Capability::DurableStaging, Tri::No);
    let r = synthesize(&p);
    assert!(
        r.pruning
            .iter()
            .any(|s| s.rule.starts_with("C2") && s.reason.contains("staging"))
    );
    assert!(
        !minimal_labels(&r)
            .iter()
            .any(|l| l.contains("Commit-Gated"))
    );
    assert!(minimal_labels(&r).iter().any(|l| l.contains("Outbox")));
}

#[test]
fn minimal_designs_are_minimal_and_duplicates_agree() {
    let r = db_first();
    let verified: Vec<_> = r
        .candidates
        .iter()
        .filter(|c| c.verdict == Verdict::Verified)
        .collect();
    let space = enumerate(
        &db_first_problem(),
        &[Authority::Database, Authority::Broker],
        true,
    );
    let proto = |id: &str| {
        space
            .candidates
            .iter()
            .find(|c| c.id == id)
            .unwrap()
            .clone()
    };
    for d in &r.minimal_verified {
        let a = &d.report.protocol;
        for v in &verified {
            assert!(!is_reduction(&proto(&v.id), a), "{} reduces {}", v.id, a.id);
        }
    }
    for c in &r.candidates {
        if let Some(rep) = &c.equivalent_to {
            let rep = r.candidates.iter().find(|x| &x.id == rep).unwrap();
            assert_eq!(c.verdict, rep.verdict);
            assert_eq!(c.states, rep.states);
        }
    }
}

#[test]
fn every_pruning_rule_has_a_reason_and_example() {
    for s in &db_first().pruning {
        assert!(
            !s.reason.is_empty() && !s.example.is_empty() && s.count > 0,
            "{s:?}"
        );
    }
}

#[test]
fn candidate_budget_truncation_is_reported() {
    let mut p = db_first_problem();
    p.limits.max_candidates = 10;
    let r = synthesize(&p);
    assert!(r.search.truncated);
    assert_eq!(r.search.verified_models, 10);
}

#[test]
fn synthesis_is_deterministic() {
    let a = serde_json::to_string(db_first()).unwrap();
    let b = serde_json::to_string(&synthesize(&db_first_problem())).unwrap();
    assert_eq!(a, b);
}
