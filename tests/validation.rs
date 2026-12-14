//! Keel's verdicts against behaviour documented by real implementations
//! (`validation/cases.json`). Every case is re-verified: Keel must reach the verdict and
//! the violated properties recorded for it, and the recorded agreement must follow from
//! comparing Keel's verdict with the one the vendor's documentation implies.

use keel::catalog::{self, scenario};
use keel::protocol::Protocol;
use keel::spec::Problem;
use keel::verify::{Verdict, verify};
use serde_json::Value;

fn cases() -> Vec<Value> {
    let text = include_str!("../validation/cases.json");
    let doc: Value = serde_json::from_str(text).expect("cases.json parses");
    doc["cases"].as_array().unwrap().clone()
}

fn problem(case: &Value) -> Problem {
    let base = scenario(case["scenario"].as_str().unwrap()).expect("known scenario");
    let mut json = serde_json::to_value(&base).unwrap();
    for section in ["failures", "requirements", "domain", "limits"] {
        if let Some(f) = case.get(section).and_then(Value::as_object) {
            for (k, v) in f {
                json[section][k] = v.clone();
            }
        }
    }
    let p: Problem = serde_json::from_value(json).expect("problem overrides are valid");
    p.validate().expect("valid problem");
    p
}

fn protocol(case: &Value) -> Protocol {
    match &case["protocol"] {
        Value::String(id) => catalog::get(id).unwrap_or_else(|| panic!("no catalog entry {id}")),
        inline => {
            let p: Protocol = serde_json::from_value(inline.clone()).expect("inline protocol");
            p.validate().expect("valid inline protocol");
            p
        }
    }
}

fn name(v: Verdict) -> String {
    serde_json::to_value(v)
        .unwrap()
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn every_case_reproduces_its_recorded_verdict() {
    for case in cases() {
        let id = case["id"].as_str().unwrap();
        let report = verify(&problem(&case), &protocol(&case));
        assert_eq!(
            name(report.verdict),
            case["keel"]["verdict"].as_str().unwrap(),
            "{id}"
        );
        let mut rejected: Vec<String> = report
            .properties
            .iter()
            .filter(|x| x.verdict == Verdict::Rejected)
            .map(|x| {
                serde_json::to_value(x.id)
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect();
        rejected.sort();
        for want in case["keel"]["violates"].as_array().unwrap() {
            assert!(
                rejected.iter().any(|r| r == want.as_str().unwrap()),
                "{id}: expected {want} among {rejected:?}"
            );
        }
    }
}

#[test]
fn agreement_labels_follow_from_the_verdicts() {
    for case in cases() {
        let id = case["id"].as_str().unwrap();
        let documented = case["documented"]["verdict"].as_str().unwrap();
        let keel = case["keel"]["verdict"].as_str().unwrap();
        let agreement = case["agreement"].as_str().unwrap();
        match agreement {
            "agrees" | "agrees after a model extension" => {
                assert_eq!(documented, keel, "{id} is labelled as agreeing")
            }
            "differs" | "gap" => assert_ne!(documented, keel, "{id} is labelled {agreement}"),
            other => panic!("{id}: unknown agreement label {other}"),
        }
        for field in ["quote", "encoding"] {
            assert!(!case[field].as_str().unwrap().is_empty(), "{id}: {field}");
        }
        assert!(
            case["source"]["url"]
                .as_str()
                .unwrap()
                .starts_with("https://"),
            "{id}"
        );
        if agreement != "agrees" {
            assert!(
                !case["notes"].as_str().unwrap().is_empty(),
                "{id}: a disagreement must be explained"
            );
        }
    }
}

/// The report states the retention and append-deduplication assumptions that the
/// NServiceBus and KurrentDB cases showed were implicit.
#[test]
fn reports_state_the_assumptions_validation_exposed() {
    let p = scenario("db-first").unwrap();
    let r = verify(&p, &catalog::get("outbox").unwrap());
    assert!(r.assumptions.iter().any(|a| a.starts_with(
        "Assumed (assumes.consumer_dedup_kept): Consumer dedup records are never removed"
    )));
    let j = scenario("journal").unwrap();
    let r = verify(&j, &catalog::get("event-sourcing-journal").unwrap());
    assert!(
        r.assumptions
            .iter()
            .any(|a| a.contains("no deduplication window"))
    );
}

/// Blind predictions (`validation/blind/predictions.json`): Keel must still reach every
/// recorded verdict. A protocol given as "<id> (as X)" reuses prediction X's protocol.
#[test]
fn blind_predictions_reproduce() {
    let text = include_str!("../validation/blind/predictions.json");
    let doc: Value = serde_json::from_str(text).expect("predictions.json parses");
    let preds = doc["predictions"].as_array().unwrap();
    for case in preds {
        let id = case["id"].as_str().unwrap();
        let mut case = case.clone();
        if let Some(r) = case["protocol"].as_str() {
            let from = r.split("(as ").nth(1).unwrap().trim_end_matches(')');
            let src = preds.iter().find(|x| x["id"] == from).unwrap();
            case["protocol"] = src["protocol"].clone();
        }
        let report = verify(&problem(&case), &protocol(&case));
        assert_eq!(
            name(report.verdict),
            case["keel"]["verdict"].as_str().unwrap(),
            "{id}"
        );
        for want in case["keel"]["violates"].as_array().unwrap() {
            assert!(
                report
                    .properties
                    .iter()
                    .any(|x| x.verdict == Verdict::Rejected
                        && serde_json::to_value(x.id).unwrap() == *want),
                "{id}: expected {want}"
            );
        }
        assert!(!case["prediction"].as_str().unwrap().is_empty(), "{id}");
    }
}

/// Each id is scored once, in order, with an allowed score; confirmations cite evidence.
fn check_scores(ids: &[&str], scores: &Value) {
    let scored: Vec<&str> = scores["scores"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, scored.as_slice());
    for s in scores["scores"].as_array().unwrap() {
        let score = s["score"].as_str().unwrap();
        assert!(
            ["confirmed", "refuted", "no evidence found", "not refuted"].contains(&score),
            "{score}"
        );
        if score == "confirmed" || score == "refuted" {
            assert!(!s["evidence"].as_array().unwrap().is_empty());
        }
    }
}

/// Every blind prediction is scored once, with an allowed score; confirmations cite evidence.
#[test]
fn blind_scores_cover_every_prediction() {
    let preds: Value =
        serde_json::from_str(include_str!("../validation/blind/predictions.json")).unwrap();
    let scores: Value =
        serde_json::from_str(include_str!("../validation/blind/scores.json")).unwrap();
    let ids: Vec<&str> = preds["predictions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    check_scores(&ids, &scores);
}

/// CAP's blind predictions (`validation/blind/cap/`): Keel still finds INV-03 for the two
/// designs whose relay does not wait for the broker, and not for v8.3.2's, which waits.
/// The predictions were registered when every hypothesis was implicit: they are
/// reproduced with every hypothesis asserted.
#[test]
fn blind_cap_predictions_reproduce() {
    let worst: Problem =
        serde_json::from_str(include_str!("../validation/blind/cap/cap.problem.json")).unwrap();
    let mut problem = worst.clone();
    problem.assumes = keel::hypotheses::Hypothesis::ALL.into_iter().collect();
    // In the worst case, v8.3.2 loses events too: nothing in the model establishes that
    // a failing write fails CAP's whole transaction (`commit_errors_propagate`).
    let v832: Protocol = serde_json::from_str(include_str!(
        "../validation/blind/cap/cap-8.3.2-publish-confirms.design.json"
    ))
    .unwrap();
    let r = verify(&worst, &v832);
    assert!(
        r.properties
            .iter()
            .any(|p| p.verdict == Verdict::Rejected
                && serde_json::to_value(p.id).unwrap() == "INV-03")
    );
    for (name, design, loses) in [
        (
            "cap-default",
            include_str!("../validation/blind/cap/cap-default.design.json"),
            true,
        ),
        (
            "cap-publish-confirms",
            include_str!("../validation/blind/cap/cap-publish-confirms.design.json"),
            true,
        ),
        (
            "cap-8.3.2-publish-confirms",
            include_str!("../validation/blind/cap/cap-8.3.2-publish-confirms.design.json"),
            false,
        ),
    ] {
        let design: Protocol = serde_json::from_str(design).unwrap();
        let report = verify(&problem, &design);
        let inv03 = report.properties.iter().any(|p| {
            p.verdict == Verdict::Rejected && serde_json::to_value(p.id).unwrap() == "INV-03"
        });
        assert_eq!(inv03, loses, "{name}");
        if loses {
            assert_eq!(report.verdict, Verdict::Rejected, "{name}");
        }
    }
}

/// CAP's predictions and the observation made outside the model are each scored once.
#[test]
fn blind_cap_scores_cover_every_prediction() {
    let preds: Value =
        serde_json::from_str(include_str!("../validation/blind/cap/predictions.json")).unwrap();
    let scores: Value =
        serde_json::from_str(include_str!("../validation/blind/cap/scores.json")).unwrap();
    let ids: Vec<&str> = preds["predictions"]
        .as_array()
        .unwrap()
        .iter()
        .chain(preds["observations_outside_the_model"].as_array().unwrap())
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    check_scores(&ids, &scores);
}
