//! Benchmark 2's ten cases, as the Keel arm encoded their current design during the run
//! (`validation/benchmark/architecture-2/runs/s3-c/work/c3*.*` and
//! `runs/s4-c/work/c4*.*`). The files in `tests/benchmark-2/` are copied byte for byte:
//! nothing is adjusted. This is a regression check, not a benchmark. Under the old semantics, 3.1 came out VERIFIED and 4.3 hid its
//! double debit behind "a retried commit is a no-op".
//!
//! Each case is checked twice: as encoded (the worst case, since the encodings assert no
//! hypothesis), and with every hypothesis asserted except the one the case contradicts,
//! to show that the flaw itself is found, not only another worst-case trace.

use keel::ablation::{Cause, Premise, Support, judge};
use keel::evidence::Evidence;
use keel::hypotheses::{Component, Hypothesis};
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

/// The double debit shows as such (INV-13) only when the balance covers both debits.
/// With the initial balance ranging over both regimes, one run finds the false refusal
/// (INV-12, balance below twice the amount) and another the double debit.
#[test]
fn case_4_3_covers_both_balance_regimes() {
    let (mut p, d) = c43();
    p.domain.stock_max = Some(120);
    let p = all_but(
        &p,
        &[
            Hypothesis::CommitReplayIsNoop,
            Hypothesis::CommitOutcomeKnown,
        ],
    );
    let r = verify(&p, &d);
    let inv12 = prop(&r, PropId::Inv12);
    assert_eq!(inv12.verdict, Verdict::Rejected);
    assert!(
        inv12.detail.starts_with("with stock 100:"),
        "{}",
        inv12.detail
    );
    let inv13 = prop(&r, PropId::Inv13);
    assert_eq!(inv13.verdict, Verdict::Rejected);
    assert!(
        inv13.detail.starts_with("with stock 120:"),
        "{}",
        inv13.detail
    );
}

/// Ablation: withdrawing the hypotheses one at a time misses the replayed debit, which
/// needs two withdrawn together; the pairs find it.
#[test]
fn ablation_finds_the_replayed_debit_as_a_pair() {
    use keel::ablation::{Need, ablate};
    let (p, d) = c43();
    let r = ablate(&p, &d, true);
    let inv12 = r.rows.iter().find(|x| x.property == PropId::Inv12).unwrap();
    assert!(inv12.cells.iter().all(|c| c.need != Need::Needed));
    let pair = [
        Hypothesis::CommitReplayIsNoop,
        Hypothesis::CommitOutcomeKnown,
    ];
    let j = r
        .joint
        .iter()
        .find(|j| j.property == PropId::Inv12)
        .expect("INV-12 needs the pair");
    assert_eq!(j.hypotheses, pair);
    assert!(j.counterexample.is_some());
    // Without pairs, nothing is reported for it.
    assert!(ablate(&p, &d, false).joint.is_empty());
}

/// Ablation on case 3.1: INV-03 needs `relay_marks_only_sent_rows`, with the range
/// update in the counterexample.
#[test]
fn ablation_shows_what_case_3_1_rests_on() {
    use keel::ablation::{Need, ablate};
    let (p, d) = c31();
    let r = ablate(&p, &d, false);
    let inv03 = r.rows.iter().find(|x| x.property == PropId::Inv03).unwrap();
    assert_eq!(inv03.baseline, Some(Verdict::Verified));
    let cell = inv03
        .cells
        .iter()
        .find(|c| c.hypothesis == Hypothesis::RelayMarksOnlySentRows)
        .unwrap();
    assert_eq!(cell.need, Need::Needed);
    match &cell.counterexample {
        Some(Counterexample::Safety { trace, .. }) => {
            assert!(trace.iter().any(|s| s.action.contains("never sent")))
        }
        other => panic!("{other:?}"),
    }
    // An unmodeled hypothesis is never reported as needed or not needed.
    for row in &r.rows {
        for c in &row.cells {
            if !c.hypothesis.modeled() && c.verdict == Some(Verdict::Unknown) {
                assert_eq!(c.need, Need::Unmodeled);
            }
        }
    }
}

/// The ten cases as the Keel arm encoded their current design (3.3 has two flows), with
/// the verdict and the rejected properties Keel gave them before hypotheses were named.
const CASES: [(&str, &str, &str, Verdict, &[&str]); 11] = [
    (
        "3.1",
        include_str!("benchmark-2/c31.problem.json"),
        include_str!("benchmark-2/c31.design.json"),
        Verdict::Verified,
        &[],
    ),
    (
        "3.2",
        include_str!("benchmark-2/c32.problem.json"),
        include_str!("benchmark-2/c32.design.json"),
        Verdict::Rejected,
        &["LIV-03"],
    ),
    (
        "3.3 OrderPlaced",
        include_str!("benchmark-2/c33.problem.json"),
        include_str!("benchmark-2/c33.design.json"),
        Verdict::Verified,
        &[],
    ),
    (
        "3.3 OrderBilled",
        include_str!("benchmark-2/c33b.problem.json"),
        include_str!("benchmark-2/c33b.design.json"),
        Verdict::Rejected,
        &["INV-03", "INV-04", "LIV-01", "LIV-03"],
    ),
    (
        "3.4",
        include_str!("benchmark-2/c34.problem.json"),
        include_str!("benchmark-2/c34.design.json"),
        Verdict::Rejected,
        &["INV-03", "LIV-01", "LIV-03"],
    ),
    (
        "3.5",
        include_str!("benchmark-2/c35.problem.json"),
        include_str!("benchmark-2/c35.design.json"),
        Verdict::Rejected,
        &["INV-09"],
    ),
    (
        "4.1",
        include_str!("benchmark-2/c41.problem.json"),
        include_str!("benchmark-2/c41.design.json"),
        Verdict::Rejected,
        &["INV-03", "LIV-01", "LIV-03"],
    ),
    (
        "4.2",
        include_str!("benchmark-2/c42.problem.json"),
        include_str!("benchmark-2/c42.design.json"),
        Verdict::Rejected,
        &["INV-04"],
    ),
    (
        "4.3",
        include_str!("benchmark-2/c43.problem.json"),
        include_str!("benchmark-2/c43.design.json"),
        Verdict::Verified,
        &[],
    ),
    (
        "4.4",
        include_str!("benchmark-2/c44.problem.json"),
        include_str!("benchmark-2/c44.design.json"),
        Verdict::Conditional,
        &[],
    ),
    (
        "4.5",
        include_str!("benchmark-2/c45.problem.json"),
        include_str!("benchmark-2/c45.design.json"),
        Verdict::Rejected,
        &["INV-03", "INV-04", "INV-08", "LIV-01", "LIV-03"],
    ),
];

/// With every hypothesis asserted, each case keeps the verdict and the rejections it had
/// before hypotheses were named, and INV-13 holds: nothing else moved.
#[test]
fn every_case_keeps_its_verdict_under_every_hypothesis() {
    for (name, p, d, verdict, rejected) in CASES {
        let p = all_but(&problem(p), &[]);
        let r = verify(&p, &design(d));
        assert_eq!(r.verdict, verdict, "{name}: {:?}", r.reasons);
        let got: Vec<&str> = r
            .properties
            .iter()
            .filter(|x| x.verdict == Verdict::Rejected)
            .map(|x| x.id.code())
            .collect();
        assert_eq!(got, rejected, "{name}");
        assert_eq!(prop(&r, PropId::Inv13).verdict, Verdict::Verified, "{name}");
    }
}

/// As encoded, without a hypothesis, no case is VERIFIED or CONDITIONAL.
#[test]
fn no_case_is_verified_as_encoded() {
    for (name, p, d, _, _) in CASES {
        let r = verify(&problem(p), &design(d));
        assert!(
            matches!(r.verdict, Verdict::Rejected | Verdict::Unknown),
            "{name}: {}",
            r.verdict.label()
        );
    }
}

/// The same trap as in 4.3: with one unit for two decisions, the replayed decision is
/// refused and the double effect stays hidden; it shows once both fit. In 4.5 the stock
/// of one is also what makes the second instance's run a violation (INV-08), so a range
/// covers both.
#[test]
fn a_stock_of_one_hides_the_double_effect_in_4_5() {
    let (_, p, d, _, _) = CASES[10];
    let (mut p, d) = (problem(p), design(d));
    assert_eq!(p.domain.stock, 1);
    let one = verify(&p, &d);
    assert_ne!(prop(&one, PropId::Inv13).verdict, Verdict::Rejected);
    p.domain.stock_max = Some(2);
    let both = verify(&p, &d);
    let inv13 = prop(&both, PropId::Inv13);
    assert_eq!(inv13.verdict, Verdict::Rejected);
    assert!(
        inv13.detail.starts_with("with stock 2:"),
        "{}",
        inv13.detail
    );
    let all = all_but(&p, &[]);
    let inv08 = prop(&verify(&all, &d), PropId::Inv08).clone();
    assert_eq!(inv08.verdict, Verdict::Rejected);
    assert!(
        inv08.detail.starts_with("with stock 1:"),
        "{}",
        inv08.detail
    );
}

/// Case 4.4: two processor instances can own a partition during a rebalance, and a paused
/// one can resume. Keel models one projector instance, so without
/// `single_instance(projector)` what it can affect is UNKNOWN, never VERIFIED.
#[test]
fn case_4_4_needs_a_single_projector_instance_to_be_verified() {
    let (_, p, d, _, _) = CASES[9];
    let (p, d) = (problem(p), design(d));
    let h = Hypothesis::SingleInstance(Component::Projector);
    assert!(h.applies(&p, &d));
    let r = verify(&all_but(&p, &[h]), &d);
    for id in [PropId::Inv06, PropId::Inv13, PropId::Liv02] {
        let x = prop(&r, id);
        assert_eq!(x.verdict, Verdict::Unknown, "{}", id.code());
        assert!(
            x.detail.contains("single_instance(projector)"),
            "{}",
            x.detail
        );
    }
    let r = verify(&all_but(&p, &[]), &d);
    assert!(
        prop(&r, PropId::Inv13)
            .depends_on
            .iter()
            .any(|h| h == "assumes.single_instance(projector)")
    );
}

fn cite(line: u32, quote: &str) -> Vec<Evidence> {
    cite_in("series-3.md", line, quote)
}

fn cite_in(file: &str, line: u32, quote: &str) -> Vec<Evidence> {
    vec![Evidence {
        source: format!("validation/benchmark/architecture-2/cases/{file}"),
        line: Some(line),
        end_line: None,
        quote: Some(quote.into()),
        note: None,
    }]
}

/// Main verdict, case 3.1 as encoded: no hypothesis has a source, so nothing is VERIFIED;
/// the relay's range marking shows only once the case text is cited against it.
#[test]
fn case_3_1_main_verdict_follows_the_case_text() {
    let (mut p, d) = c31();
    let j = judge(&p, &d);
    assert_eq!(j.verdict, Verdict::Conditional, "{:?}", j.reasons);
    assert_eq!(j.worst_case.verdict, Verdict::Rejected);
    let inv03 = j
        .properties
        .iter()
        .find(|x| x.property == PropId::Inv03)
        .unwrap();
    assert!(
        inv03
            .premises
            .iter()
            .any(|m| m.hypotheses == [Hypothesis::RelayMarksOnlySentRows]
                && m.support == Support::Unsourced),
        "{:?}",
        inv03.premises
    );

    // What the case says, cited: the range UPDATE contradicts the relay hypothesis.
    p.contradicted_by.insert(
        Hypothesis::RelayMarksOnlySentRows,
        cite(
            39,
            "UPDATE outbox SET sent = true WHERE sent = false AND id <= <largest id in the batch>",
        ),
    );
    p.evidence.insert(
        "assumes.single_instance(outbox_relay)".into(),
        cite(34, "A single relay process loops"),
    );
    p.evidence.insert(
        "assumes.consumer_dedup_kept".into(),
        cite(42, "keeps the ids forever"),
    );
    assert!(p.validate().is_ok(), "{:?}", p.validate());
    let j = judge(&p, &d);
    assert_eq!(j.verdict, Verdict::Rejected);
    let inv03 = j
        .properties
        .iter()
        .find(|x| x.property == PropId::Inv03)
        .unwrap();
    assert_eq!(inv03.verdict, Verdict::Rejected);
    assert!(inv03.detail.contains("series-3.md:39"), "{}", inv03.detail);
    let Some(Counterexample::Safety { trace, .. }) = &inv03.counterexample else {
        panic!("no safety counterexample: {:?}", inv03.counterexample);
    };
    assert!(
        trace
            .iter()
            .any(|s| s.action.contains("the range it marks sent also covers")),
        "{trace:?}"
    );
}

/// Main verdict, case 4.3 as encoded: the replayed commit is a premise of INV-12 (either
/// hypothesis of the pair excludes it), without a source: CONDITIONAL, not VERIFIED.
#[test]
fn case_4_3_main_verdict_names_the_replay_pair() {
    let (p, d) = c43();
    let j = judge(&p, &d);
    assert_eq!(j.verdict, Verdict::Conditional, "{:?}", j.reasons);
    assert_eq!(j.worst_case.verdict, Verdict::Rejected);
    let inv12 = j
        .properties
        .iter()
        .find(|x| x.property == PropId::Inv12)
        .unwrap();
    assert_eq!(inv12.verdict, Verdict::Conditional);
    assert!(
        inv12.premises.iter().any(|m| m.hypotheses
            == [
                Hypothesis::CommitReplayIsNoop,
                Hypothesis::CommitOutcomeKnown
            ]
            && m.support == Support::Unsourced),
        "{:?}",
        inv12.premises
    );
}

/// The series' fault list applies to case 4.3 (series-4.md:6), and step 1 records no
/// unique id (series-4.md:61-62): a retry after a lost response commits the debit again.
/// Both hypotheses of the pair are contradicted by the case text: REJECTED, as the
/// corrected ground truth says (scoring/decisions.md, item 1: R4 violated).
fn c43_with_the_case_text() -> Problem {
    let (mut p, _) = c43();
    p.contradicted_by.insert(
        Hypothesis::CommitOutcomeKnown,
        cite_in(
            "series-4.md",
            11,
            "a network message or acknowledgement can be lost or delayed;",
        ),
    );
    p.contradicted_by.insert(
        Hypothesis::CommitReplayIsNoop,
        [
            cite_in(
                "series-4.md",
                12,
                "clients retry a request with the same idempotency key or operation id when it times out,",
            ),
            cite_in(
                "series-4.md",
                61,
                "On shard 1, in one transaction: debit A (refused if the balance would go negative), and",
            ),
        ]
        .concat(),
    );
    p.evidence.insert(
        "assumes.stable_operation_ids".into(),
        cite_in(
            "series-4.md",
            12,
            "clients retry a request with the same idempotency key or operation id",
        ),
    );
    p
}

#[test]
fn case_4_3_is_rejected_on_the_case_text() {
    let (_, d) = c43();
    let mut p = c43_with_the_case_text();
    assert!(p.validate().is_ok(), "{:?}", p.validate());
    let j = judge(&p, &d);
    assert_eq!(j.verdict, Verdict::Rejected, "{:?}", j.reasons);
    let inv12 = j
        .properties
        .iter()
        .find(|x| x.property == PropId::Inv12)
        .unwrap();
    assert_eq!(inv12.verdict, Verdict::Rejected);
    assert_eq!(inv12.cause, Cause::ContradictedPremise);
    assert!(inv12.detail.contains("series-4.md:12"), "{}", inv12.detail);
    assert!(inv12.counterexample.is_some());

    // Above twice the amount, the replayed debit goes through: INV-13, the double debit.
    p.domain.stock_max = Some(120);
    let j = judge(&p, &d);
    let inv13 = j
        .properties
        .iter()
        .find(|x| x.property == PropId::Inv13)
        .unwrap();
    assert_eq!(inv13.verdict, Verdict::Rejected, "{}", inv13.detail);
    assert!(inv13.detail.contains("with stock 120"), "{}", inv13.detail);
}

/// One hypothesis of the pair contradicted, the other without a source: the trace is
/// excluded only by the one left, which becomes the premise, alone.
#[test]
fn a_joint_premise_with_one_side_contradicted_rests_on_the_other() {
    let (_, d) = c43();
    let mut p = c43_with_the_case_text();
    p.contradicted_by.remove(&Hypothesis::CommitOutcomeKnown);
    for h in Hypothesis::ALL {
        if !matches!(
            h,
            Hypothesis::CommitReplayIsNoop | Hypothesis::CommitOutcomeKnown
        ) && !p.evidence.contains_key(&format!("assumes.{}", h.key()))
        {
            p.evidence.insert(
                format!("assumes.{}", h.key()),
                cite_in("notes.md", 1, "stated"),
            );
        }
    }
    assert!(p.validate().is_ok(), "{:?}", p.validate());
    let j = judge(&p, &d);
    let inv12 = j
        .properties
        .iter()
        .find(|x| x.property == PropId::Inv12)
        .unwrap();
    assert_eq!(inv12.verdict, Verdict::Conditional, "{}", inv12.detail);
    assert_eq!(inv12.cause, Cause::UnsourcedPremise);
    let unsourced: Vec<&Premise> = inv12
        .premises
        .iter()
        .filter(|m| m.support == Support::Unsourced)
        .collect();
    assert_eq!(unsourced.len(), 1, "{:?}", inv12.premises);
    assert_eq!(unsourced[0].hypotheses, [Hypothesis::CommitOutcomeKnown]);
    assert_eq!(unsourced[0].contradicted, [Hypothesis::CommitReplayIsNoop]);
    assert!(
        inv12
            .detail
            .ends_with("without a source: assumes.commit_outcome_known"),
        "{}",
        inv12.detail
    );
}
