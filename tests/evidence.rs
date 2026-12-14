//! Evidence: what supports each fact of a model, never used to decide a verdict.

use keel::catalog::{self, db_first_problem};
use keel::evidence::Evidence;
use keel::protocol::Protocol;
use keel::report::{TextOptions, render_run};
use keel::spec::{Capability, Problem, Tri};
use serde_json::json;

fn cite(source: &str, line: Option<u32>, end_line: Option<u32>) -> Vec<Evidence> {
    vec![Evidence {
        source: source.into(),
        line,
        end_line,
        quote: None,
        note: None,
    }]
}

/// The catalog's outbox (one commit step, a relay and an expiry worker, atomic dedup)
/// as modeled from code, citing the commit step and the relay.
fn modeled_outbox() -> Protocol {
    let mut p = catalog::get("outbox").unwrap();
    p.evidence.insert(
        "design.steps[0]".into(),
        vec![Evidence {
            source: "src/orders/place_order.rs".into(),
            line: Some(42),
            end_line: Some(57),
            quote: Some("insert_order(&tx, &order)?;\n    insert_outbox(&tx, &event)?;".into()),
            note: Some("one transaction".into()),
        }],
    );
    p.evidence.insert(
        "design.workers[0]".into(),
        cite("src/outbox/relay.rs", Some(18), None),
    );
    p
}

fn facts(list: &[keel::evidence::FactEvidence]) -> Vec<&str> {
    list.iter().map(|f| f.fact.as_str()).collect()
}

#[test]
fn evidence_never_changes_a_verdict() {
    let mut problem = db_first_problem();
    problem.evidence.insert(
        "capability.atomic_local_transaction".into(),
        cite("docs/database.md", None, None),
    );
    let plain = keel::run(&db_first_problem(), &[catalog::get("outbox").unwrap()]);
    let cited = keel::run(&problem, &[modeled_outbox()]);
    let (a, b) = (&plain.candidates[0], &cited.candidates[0]);
    assert_eq!(a.verdict, b.verdict);
    assert_eq!(a.properties, b.properties);
    assert_eq!(a.reasons, b.reasons);
    assert_eq!(a.signature, b.signature);
    assert!(a.evidence.is_none());
    assert!(b.evidence.is_some());
}

#[test]
fn a_design_that_cites_evidence_claims_each_of_its_facts() {
    let run = keel::run(&db_first_problem(), &[modeled_outbox()]);
    let e = run.candidates[0].evidence.as_ref().unwrap();
    assert_eq!(
        facts(&e.supported),
        ["design.steps[0]", "design.workers[0]"]
    );
    assert_eq!(e.supported[0].value, "DB_COMMIT[check+effect+outbox]");
    assert_eq!(
        facts(&e.unsupported),
        [
            "design.authority",
            "design.workers[1]",
            "design.dedup",
            "design.acks_failures"
        ]
    );
    assert_eq!(e.unsupported[2].value, "atomic");
    assert_eq!(e.unsupported[3].value, "false");
    // The problem cites nothing, so its declarations are not listed.
    assert!(e.unsupported.iter().all(|f| f.fact.starts_with("design.")));
}

#[test]
fn a_problem_claims_declared_capabilities_and_faults_turned_off() {
    let mut problem = db_first_problem();
    problem.evidence.insert(
        "capability.atomic_local_transaction".into(),
        cite("docs/database.md", None, None),
    );
    problem
        .capabilities
        .insert(Capability::DurableStaging, Tri::Unknown);
    problem.failures.lost_acks = false;
    problem.failures.max_crashes = 0;
    problem.failures.dedup_expiry = true;
    // A catalog design is a proposal, not a description: it claims nothing. Durable
    // staging (declared unknown) and the durable journal (not declared) claim nothing.
    let run = keel::run(&problem, &[catalog::get("outbox").unwrap()]);
    let e = run.candidates[0].evidence.as_ref().unwrap();
    assert_eq!(facts(&e.supported), ["capability.atomic_local_transaction"]);
    // Every hypothesis the catalog problem asserts is a claim too.
    let mut expected: Vec<String> = [
        "capability.durable_broker_log",
        "capability.conditional_append",
        "capability.committed_change_history",
        "capability.atomic_deduplication",
        "failures.max_crashes",
        "failures.lost_acks",
    ]
    .map(String::from)
    .to_vec();
    expected.extend(
        keel::hypotheses::Hypothesis::ALL
            .iter()
            .map(|h| format!("assumes.{}", h.key())),
    );
    assert_eq!(facts(&e.unsupported), expected);
    assert_eq!(e.unsupported[4].value, "0");
    assert_eq!(e.unsupported[5].value, "false");
}

#[test]
fn evidence_keys_name_facts_of_their_document() {
    let mut design = catalog::get("outbox").unwrap();
    design
        .evidence
        .insert("design.steps[1]".into(), cite("a.rs", None, None));
    let err = design.validate().unwrap_err();
    assert!(
        err.contains("'design.steps[1]' is not a fact of the design"),
        "{err}"
    );
    assert!(
        err.contains("design.steps[0]"),
        "the message lists the facts: {err}"
    );

    let mut design = catalog::get("outbox").unwrap();
    design.evidence.insert(
        "capability.atomic_deduplication".into(),
        cite("a.rs", None, None),
    );
    let err = design.validate().unwrap_err();
    assert!(
        err.contains("is a fact of the problem; cite it in the problem"),
        "{err}"
    );

    let mut problem = db_first_problem();
    problem
        .evidence
        .insert("design.dedup".into(), cite("a.rs", None, None));
    problem.evidence.insert(
        "capabilities.atomic_deduplication".into(),
        cite("a.rs", None, None),
    );
    let errors = problem.validate().unwrap_err();
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(errors.iter().any(|e| e.contains("cite it in the design")));
    assert!(
        errors
            .iter()
            .any(|e| e.contains("'capabilities.atomic_deduplication' is not a fact"))
    );
}

#[test]
fn evidence_items_are_checked() {
    let mut problem = db_first_problem();
    let e = &mut problem.evidence;
    e.insert("failures.lost_acks".into(), vec![]);
    e.insert("failures.db_rollback".into(), cite(" ", None, None));
    e.insert(
        "failures.client_retries".into(),
        cite("a.rs", Some(0), None),
    );
    e.insert("failures.max_crashes".into(), cite("a.rs", None, Some(3)));
    e.insert("allowed_authorities".into(), cite("a.rs", Some(9), Some(4)));
    e.insert(
        "requirements.per_key_order".into(),
        cite("a.rs", Some(4), Some(4)),
    );
    let errors = problem.validate().unwrap_err();
    let expected = [
        "'failures.lost_acks' lists no evidence",
        "failures.db_rollback[0].source is empty",
        "failures.client_retries[0].line counts from 1",
        "failures.max_crashes[0].end_line needs a line",
        "allowed_authorities[0].end_line (4) is before line (9)",
    ];
    assert_eq!(errors.len(), expected.len(), "{errors:?}");
    for x in expected {
        assert!(errors.iter().any(|e| e.contains(x)), "{x}: {errors:?}");
    }
}

#[test]
fn evidence_round_trips_and_is_left_out_when_empty() {
    let plain = serde_json::to_value(catalog::get("outbox").unwrap()).unwrap();
    assert!(plain.get("evidence").is_none());
    let plain = serde_json::to_value(db_first_problem()).unwrap();
    assert!(plain.get("evidence").is_none());

    let design = modeled_outbox();
    let text = serde_json::to_string(&design).unwrap();
    assert_eq!(serde_json::from_str::<Protocol>(&text).unwrap(), design);

    let mut problem = serde_json::to_value(db_first_problem()).unwrap();
    problem["evidence"] = json!({"failures.lost_acks": [{"file": "a.rs", "line": 3}]});
    let err = serde_json::from_value::<Problem>(problem).unwrap_err();
    assert!(err.to_string().contains("unknown field `file`"), "{err}");
}

#[test]
fn the_text_report_shows_sources_and_claims_without_evidence() {
    let run = keel::run(&db_first_problem(), &[modeled_outbox()]);
    let text = render_run(
        &run,
        &TextOptions {
            traces: false,
            assumptions: false,
        },
    );
    assert!(text.contains("  Evidence:\n"), "{text}");
    assert!(text.contains(
        "src/orders/place_order.rs:42-57 — \"insert_order(&tx, &order)?; insert_outbox(&tx, &event)?;\" (one transaction)"
    ));
    assert!(text.contains("      - src/outbox/relay.rs:18\n"), "{text}");
    let claims = text.split("Claims without evidence:\n").nth(1).unwrap();
    assert!(claims.contains("design.workers[1]"), "{text}");
    assert!(!claims.contains("design.steps[0]"), "{text}");
}

#[test]
fn a_design_without_workers_claims_there_is_none() {
    let mut design = catalog::get("dual-write-db-first").unwrap();
    design
        .evidence
        .insert("design.authority".into(), cite("a.rs", Some(3), None));
    let run = keel::run(&db_first_problem(), &[design.clone()]);
    let e = run.candidates[0].evidence.as_ref().unwrap();
    let none = e.unsupported.iter().find(|f| f.fact == "design.workers");
    assert_eq!(none.map(|f| f.value.as_str()), Some("none"), "{e:?}");

    design
        .evidence
        .insert("design.workers".into(), cite("jobs/README.md", None, None));
    let run = keel::run(&db_first_problem(), &[design]);
    let e = run.candidates[0].evidence.as_ref().unwrap();
    assert!(facts(&e.supported).contains(&"design.workers"), "{e:?}");

    // A design with workers names each one instead.
    let mut outbox = catalog::get("outbox").unwrap();
    outbox
        .evidence
        .insert("design.workers".into(), cite("a.rs", None, None));
    let err = outbox.validate().unwrap_err();
    assert!(
        err.contains("'design.workers' is not a fact of the design"),
        "{err}"
    );
}
