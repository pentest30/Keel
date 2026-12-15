//! Documented exceptions (`problem.exceptions`): traces a property accepts. Keel checks the
//! property on the system without the behavior each one names, lists the exceptions it
//! applied, and counts one without a source as a premise without a source.

use keel::ablation::{Cause, Support, judge};
use keel::catalog::{self, db_first_problem};
use keel::evidence::Evidence;
use keel::exceptions::{Behavior, PropertyException};
use keel::protocol::{Protocol, Worker};
use keel::spec::Problem;
use keel::verify::{PropId, Verdict, verify};

/// The catalog's outbox, with a relay that gives up on a row once its retries fail.
fn giving_up() -> Protocol {
    let mut d = catalog::get("outbox").expect("outbox");
    for w in &mut d.workers {
        if let Worker::OutboxRelay { gives_up, .. } = w {
            *gives_up = true;
        }
    }
    d
}

fn doc() -> Vec<Evidence> {
    vec![Evidence {
        source: "docs/retries.md".into(),
        line: Some(12),
        end_line: None,
        quote: Some("After 50 attempts, the message is no longer retried.".into()),
        note: None,
    }]
}

fn except(p: &mut Problem, id: PropId, behavior: Behavior, sources: Vec<Evidence>) {
    p.exceptions.push(PropertyException {
        property: id,
        behavior: behavior.into(),
        description: None,
        sources,
    });
}

fn verdict(r: &keel::verify::CandidateReport, id: PropId) -> Verdict {
    r.properties.iter().find(|x| x.id == id).unwrap().verdict
}

#[test]
fn a_known_loss_rejects_the_property_without_an_exception() {
    let r = verify(&db_first_problem(), &giving_up());
    assert_eq!(verdict(&r, PropId::Liv01), Verdict::Rejected);
}

#[test]
fn a_sourced_exception_checks_the_property_without_the_behavior() {
    let mut p = db_first_problem();
    except(&mut p, PropId::Liv01, Behavior::RelayGivesUp, doc());
    let r = verify(&p, &giving_up());
    let liv01 = r.properties.iter().find(|x| x.id == PropId::Liv01).unwrap();
    assert_eq!(liv01.verdict, Verdict::Verified, "{}", liv01.detail);
    assert_eq!(liv01.exceptions, ["relay_gives_up"]);
    assert!(
        liv01
            .depends_on
            .iter()
            .any(|d| d == "exception.relay_gives_up"),
        "{:?}",
        liv01.depends_on
    );

    let j = judge(&p, &giving_up());
    let liv01 = j
        .properties
        .iter()
        .find(|x| x.property == PropId::Liv01)
        .unwrap();
    // The reference problem asserts its hypotheses without sources (CONDITIONAL); the
    // exception, sourced, is not among the premises left without one.
    assert_eq!(liv01.verdict, Verdict::Conditional, "{}", liv01.detail);
    assert_eq!(liv01.exceptions.len(), 1);
    assert_eq!(liv01.exceptions[0].support, Support::Sourced);
    assert!(
        liv01
            .detail
            .contains("without its exceptions: relay_gives_up")
    );
    assert!(!liv01.detail.contains("exception."), "{}", liv01.detail);
}

/// The exception is the property's own: the behavior stays for every other property.
#[test]
fn an_exception_applies_to_its_property_only() {
    let mut p = db_first_problem();
    except(&mut p, PropId::Liv01, Behavior::RelayGivesUp, doc());
    let without = verify(&db_first_problem(), &giving_up());
    let with = verify(&p, &giving_up());
    for x in &with.properties {
        if x.id == PropId::Liv01 {
            continue;
        }
        assert_eq!(x.verdict, verdict(&without, x.id), "{}", x.id.code());
        assert!(x.exceptions.is_empty());
    }
    // A property whose loss the give-up also causes keeps it.
    if let Some(x) = with.properties.iter().find(|x| x.id == PropId::Liv03) {
        assert_eq!(x.verdict, Verdict::Rejected, "{}", x.detail);
    }
}

#[test]
fn an_exception_without_a_source_is_a_premise_without_a_source() {
    let mut p = db_first_problem();
    except(&mut p, PropId::Liv01, Behavior::RelayGivesUp, Vec::new());
    let j = judge(&p, &giving_up());
    let liv01 = j
        .properties
        .iter()
        .find(|x| x.property == PropId::Liv01)
        .unwrap();
    assert_eq!(liv01.verdict, Verdict::Conditional, "{}", liv01.detail);
    assert_eq!(liv01.cause, Cause::UnsourcedPremise);
    assert!(
        liv01.detail.contains("exception.relay_gives_up"),
        "{}",
        liv01.detail
    );
    assert_eq!(liv01.exceptions[0].support, Support::Unsourced);
}

/// An exception for a behavior the design does not have is not applied.
#[test]
fn an_exception_the_design_cannot_use_is_not_applied() {
    let mut p = db_first_problem();
    except(&mut p, PropId::Liv01, Behavior::RelayGivesUp, Vec::new());
    let d = catalog::get("outbox").unwrap();
    let r = verify(&p, &d);
    let liv01 = r.properties.iter().find(|x| x.id == PropId::Liv01).unwrap();
    assert!(liv01.exceptions.is_empty());
    let j = judge(&p, &d);
    let liv01 = j
        .properties
        .iter()
        .find(|x| x.property == PropId::Liv01)
        .unwrap();
    assert!(liv01.exceptions.is_empty());
    assert!(!liv01.detail.contains("exception."), "{}", liv01.detail);
}

#[test]
fn exceptions_round_trip_and_are_validated() {
    let mut p = db_first_problem();
    except(&mut p, PropId::Liv01, Behavior::ExpiryBeforeDone, doc());
    let v = serde_json::to_value(&p).unwrap();
    assert_eq!(v["exceptions"][0]["property"], "LIV-01");
    assert_eq!(v["exceptions"][0]["behavior"], "expiry_before_done");
    let back: Problem = serde_json::from_value(v).unwrap();
    assert_eq!(back.exceptions, p.exceptions);
    assert!(back.validate().is_ok(), "{:?}", back.validate());

    except(
        &mut p,
        PropId::Liv01,
        Behavior::ExpiryBeforeDone,
        Vec::new(),
    );
    let errors = p.validate().unwrap_err();
    assert!(
        errors.iter().any(|e| e.contains("listed twice")),
        "{errors:?}"
    );
}

/// Only a behavior that loses work can be excepted. A recovery mechanism (a hypothesis, a
/// component, any other name) parses, and validation refuses it with the reason.
#[test]
fn an_exception_on_a_recovery_mechanism_is_refused() {
    for (name, why) in [
        ("consumer_redelivers_failures", "is a hypothesis"),
        ("single_instance", "is a hypothesis"),
        ("outbox_relay", "is a component"),
        ("relay_retries", "is not a behavior that loses work"),
    ] {
        let mut p = db_first_problem();
        let x: PropertyException = serde_json::from_value(serde_json::json!({
            "property": "LIV-01",
            "behavior": name,
            "sources": [{"source": "docs/retries.md"}]
        }))
        .unwrap();
        assert_eq!(x.behavior.loss(), None);
        p.exceptions.push(x);
        let errors = p.validate().unwrap_err();
        assert!(
            errors
                .iter()
                .any(|e| e.contains(why) && e.contains("recovery mechanism")),
            "{name}: {errors:?}"
        );
        // Never applied, whatever the design.
        let r = verify(&p, &giving_up());
        assert!(r.properties.iter().all(|x| x.exceptions.is_empty()));
    }
}
