//! Benchmark 2, cases 3.1 and 4.3, as the Keel arm encoded them during the run
//! (`validation/benchmark/architecture-2/runs/s3-c/work/c31.*` and
//! `runs/s4-c/work/c43.*`). The files in `tests/benchmark-2/` are copied byte for byte:
//! nothing is adjusted. Under the old semantics, 3.1 came out VERIFIED and 4.3 hid its
//! double debit behind "a retried commit is a no-op".
//!
//! Each case is checked twice: as encoded (the worst case, since the encodings assert no
//! hypothesis), and with every hypothesis asserted except the one the case contradicts,
//! to show that the flaw itself is found, not only another worst-case trace.

use keel::hypotheses::Hypothesis;
use keel::protocol::Protocol;
use keel::spec::Problem;
use keel::verify::{CandidateReport, Counterexample, PropId, PropertyResult, Verdict, verify};
use serde_json::{Value, json};

fn problem(text: &str) -> Problem {
    serde_json::from_str(text).expect("valid problem")
}

/// Reads a design as `keel_verify` does: `id`, `name` and `description` may be omitted.
fn design(text: &str) -> Protocol {
    let mut v: Value = serde_json::from_str(text).unwrap();
    let o = v.as_object_mut().unwrap();
    let id = o.entry("id").or_insert_with(|| json!("custom")).clone();
    o.entry("name").or_insert(id);
    o.entry("description").or_insert_with(|| json!(""));
    serde_json::from_value(v).expect("valid design")
}

fn c31() -> (Problem, Protocol) {
    (
        problem(include_str!("benchmark-2/c31.problem.json")),
        design(include_str!("benchmark-2/c31.design.json")),
    )
}

fn c43() -> (Problem, Protocol) {
    (
        problem(include_str!("benchmark-2/c43.problem.json")),
        design(include_str!("benchmark-2/c43.design.json")),
    )
}

fn prop(r: &CandidateReport, id: PropId) -> &PropertyResult {
    r.properties
        .iter()
        .find(|p| p.id == id)
        .unwrap_or_else(|| panic!("{} not checked", id.code()))
}

fn trace(p: &PropertyResult) -> String {
    match &p.counterexample {
        Some(Counterexample::Safety { trace, .. }) => trace
            .iter()
            .map(|s| s.action.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        other => panic!("{}: no safety counterexample: {other:?}", p.id.code()),
    }
}

fn all_but(p: &Problem, without: &[Hypothesis]) -> Problem {
    let mut p = p.clone();
    p.assumes = Hypothesis::ALL
        .into_iter()
        .filter(|h| !without.contains(h))
        .collect();
    p
}

/// As encoded, case 3.1 is no longer VERIFIED: the encoding asserts no hypothesis.
#[test]
fn case_3_1_as_encoded_is_rejected() {
    let (p, d) = c31();
    assert!(p.assumes.is_empty() && d.outside_model.is_empty());
    let r = verify(&p, &d);
    assert_eq!(r.verdict, Verdict::Rejected, "{:?}", r.reasons);
    assert_eq!(prop(&r, PropId::Inv03).verdict, Verdict::Rejected);
}

/// The loss itself: the relay's range update marks a row it never sent. Only
/// `relay_marks_only_sent_rows` hides it, and the case contradicts it.
#[test]
fn case_3_1_loses_a_row_to_the_range_update() {
    let (p, d) = c31();
    let r = verify(&all_but(&p, &[Hypothesis::RelayMarksOnlySentRows]), &d);
    let inv03 = prop(&r, PropId::Inv03);
    assert_eq!(inv03.verdict, Verdict::Rejected);
    assert!(trace(inv03).contains("never sent"), "{}", trace(inv03));
    assert_eq!(r.verdict, Verdict::Rejected);
    // The old verdict comes back only under that hypothesis, and says so.
    let r = verify(&all_but(&p, &[]), &d);
    let inv03 = prop(&r, PropId::Inv03);
    assert_eq!(inv03.verdict, Verdict::Verified);
    assert!(
        inv03
            .depends_on
            .iter()
            .any(|h| h == "assumes.relay_marks_only_sent_rows"),
        "{:?}",
        inv03.depends_on
    );
}

/// As encoded, case 4.3 is rejected, and "at most once in the database" (INV-13) is not
/// verified.
#[test]
fn case_4_3_as_encoded_is_rejected() {
    let (p, d) = c43();
    assert!(p.assumes.is_empty() && d.outside_model.is_empty());
    let r = verify(&p, &d);
    assert_eq!(r.verdict, Verdict::Rejected, "{:?}", r.reasons);
    assert_ne!(prop(&r, PropId::Inv13).verdict, Verdict::Verified);
}

/// The debit is not keyed by the transfer id: a retry commits it again. With this
/// encoding's amounts (two debits of 60 from 100) the replayed debit fails the balance
/// check, so the client is told "refused" for a debit already recorded (INV-12).
#[test]
fn case_4_3_replays_the_debit() {
    let (p, d) = c43();
    let r = verify(
        &all_but(
            &p,
            &[
                Hypothesis::CommitReplayIsNoop,
                Hypothesis::CommitOutcomeKnown,
            ],
        ),
        &d,
    );
    let inv12 = prop(&r, PropId::Inv12);
    assert_eq!(inv12.verdict, Verdict::Rejected);
    assert!(
        trace(inv12).contains("DB_COMMIT replayed"),
        "{}",
        trace(inv12)
    );
    assert_eq!(r.verdict, Verdict::Rejected);
    // With room for both debits, the replay debits twice.
    let mut room = all_but(
        &p,
        &[
            Hypothesis::CommitReplayIsNoop,
            Hypothesis::CommitOutcomeKnown,
        ],
    );
    room.domain.quantities = vec![30, 30];
    let r = verify(&room, &d);
    let inv13 = prop(&r, PropId::Inv13);
    assert_eq!(inv13.verdict, Verdict::Rejected);
    assert!(
        trace(inv13).contains("DB_COMMIT replayed"),
        "{}",
        trace(inv13)
    );
    // The flaw stays hidden only under the hypothesis, which the VERIFIED names (INV-12
    // is not even checked then: nothing can contradict the client's answer).
    let r = verify(&all_but(&p, &[]), &d);
    assert!(r.properties.iter().all(|x| x.id != PropId::Inv12));
    let inv13 = prop(&r, PropId::Inv13);
    assert_eq!(inv13.verdict, Verdict::Verified);
    assert!(
        inv13
            .depends_on
            .iter()
            .any(|h| h == "assumes.commit_replay_is_noop"),
        "{:?}",
        inv13.depends_on
    );
}
