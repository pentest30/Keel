//! Synthesis from a sketch of primitives: no relay, no deduplicating consumer named.
//! The searches below are the experiment's results, kept as regression tests.

use keel::sketch::{
    BIZ, COp, Config, Design, EFF, HOp, Prop, REC, SEEN, SOp, SPECIFIED, STRICT, Scan,
    SearchReport, Table, UNIQ, check, compare_with, search, space,
};

fn cfg(messages: usize, props: &[Prop], business_row: bool, guided: bool) -> Config {
    Config {
        messages,
        business_row,
        props: props.to_vec(),
        guided,
        ..Config::default()
    }
}

fn designs(r: &SearchReport) -> Vec<String> {
    r.solutions.iter().map(|s| s.design.clone()).collect()
}

const OUTBOX_INBOX: &str =
    "handler: tx(B+O) | scan: scan(O){send; mark} | consumer: check(I); tx(E+I); ack";

fn outbox_inbox() -> Design {
    Design {
        handler: vec![HOp::Tx(BIZ | REC)],
        scan: Some(Scan {
            table: Table::Record,
            body: vec![SOp::Send, SOp::Mark],
        }),
        consumer: vec![COp::Check, COp::Tx(EFF | SEEN), COp::Ack],
    }
}

#[test]
fn the_sketch_has_every_program_of_the_primitives() {
    assert_eq!(space(false).len(), 18000);
    assert_eq!(space(true).len(), 32400);
    assert_eq!(outbox_inbox().code(), OUTBOX_INBOX);
    assert_eq!(outbox_inbox().size(), 9);
}

#[test]
fn with_the_two_added_properties_the_only_minimal_design_is_outbox_and_inbox() {
    for messages in [1, 2] {
        let r = search(&cfg(messages, &STRICT, false, true));
        assert_eq!(designs(&r), vec![OUTBOX_INBOX], "{messages} message(s)");
        let s = &r.solutions[0];
        assert_eq!(s.size, 9);
        assert_eq!(
            s.recognition.names,
            vec!["transactional outbox", "idempotent consumer (inbox)"]
        );
        // Each operation is needed: removing any one breaks a property.
        assert_eq!(s.needs.len(), 6);
        let broken: Vec<(&str, Prop)> = s
            .needs
            .iter()
            .map(|n| (n.without.as_str(), n.breaks))
            .collect();
        assert!(broken.contains(&("O from the handler's tx(B+O)", Prop::NoLoss)));
        assert!(broken.contains(&("the scan's mark", Prop::Quiescence)));
        assert!(broken.contains(&("the consumer's check(I)", Prop::AtMostOnce)));
        assert!(broken.contains(&("I from the consumer's tx(E+I)", Prop::AtMostOnce)));
        assert!(broken.contains(&("the consumer's ack", Prop::Quiescence)));
    }
}

#[test]
fn the_three_specified_properties_admit_designs_that_never_ack() {
    let r = search(&cfg(2, &SPECIFIED, false, true));
    assert_eq!(
        designs(&r),
        vec![
            "handler: send; tx(B) | scan: none | consumer: check(I); tx(E+I)",
            "handler: tx(O); tx(B) | scan: scan(O){send} | consumer: check(I); tx(E+I)",
            "handler: tx(B+O) | scan: scan(O){send} | consumer: check(I); tx(E+I)",
        ]
    );
    // None acknowledges, none marks: the outbox and the inbox are not minimal, since
    // each contains one of these.
    for s in &r.solutions {
        assert!(
            s.recognition.consumer.contains("never acknowledges"),
            "{}",
            s.design
        );
    }
    assert!(
        r.solutions[0]
            .recognition
            .names
            .contains(&"send before commit".to_string())
    );
    assert!(!designs(&r).contains(&OUTBOX_INBOX.to_string()));
    // Under the three properties the outbox and inbox is valid, but not minimal.
    assert!(check(&outbox_inbox(), &cfg(2, &SPECIFIED, false, true), false).valid());
}

#[test]
fn no_ghost_and_quiescence_bring_down_the_three_first_solutions() {
    let c = cfg(2, &STRICT, false, true);
    let mut r = search(&c);
    compare_with(&mut r, &c, &cfg(2, &SPECIFIED, false, true), "first round");
    let fallen: Vec<(&str, Prop)> = r
        .fallen
        .iter()
        .map(|f| (f.design.as_str(), f.breaks.expect("breaks a property")))
        .collect();
    assert_eq!(
        fallen,
        vec![
            (
                "handler: send; tx(B) | scan: none | consumer: check(I); tx(E+I)",
                Prop::NoGhost
            ),
            (
                "handler: tx(O); tx(B) | scan: scan(O){send} | consumer: check(I); tx(E+I)",
                Prop::NoGhost
            ),
            (
                "handler: tx(B+O) | scan: scan(O){send} | consumer: check(I); tx(E+I)",
                Prop::Quiescence
            ),
        ]
    );
    // "In every state": the effect can come before the commit, no crash needed.
    for f in &r.fallen[..2] {
        assert!(
            f.trace.iter().all(|t| !t.contains("CRASH")),
            "{:?}",
            f.trace
        );
        assert!(f.trace.last().unwrap().contains("commits tx(E+I)"));
    }
}

#[test]
fn with_a_business_row_quiescence_lets_a_scan_of_business_rows_never_mark() {
    // Quiescence asks O rows to end marked; a scan of business rows uses no O row.
    let r = search(&cfg(2, &STRICT, true, true));
    assert_eq!(
        designs(&r),
        vec![
            "handler: tx(B) | scan: scan(B){send} | consumer: check(I); tx(E+I); ack",
            OUTBOX_INBOX,
        ]
    );
    assert_eq!(r.solutions[0].size, 7);
    // Asking the same of the business rows a scan reads: the polling publisher, size 8.
    let mut props = STRICT.to_vec();
    props.push(Prop::RowsSettle);
    let r = search(&cfg(2, &props, true, true));
    assert_eq!(
        designs(&r),
        vec![
            "handler: tx(B) | scan: scan(B){send; mark} | consumer: check(I); tx(E+I); ack",
            OUTBOX_INBOX,
        ]
    );
    assert_eq!(
        r.solutions[0].recognition.names,
        vec![
            "polling publisher on the business rows",
            "idempotent consumer (inbox)"
        ]
    );
}

#[test]
fn the_counterexample_guided_search_finds_what_the_exhaustive_one_finds() {
    let mut settle = STRICT.to_vec();
    settle.push(Prop::RowsSettle);
    for (props, business_row) in [
        (&SPECIFIED[..], false),
        (&STRICT[..], false),
        (&SPECIFIED[..], true),
        (&STRICT[..], true),
        (&settle[..], true),
    ] {
        let guided = search(&cfg(1, props, business_row, true));
        let full = search(&cfg(1, props, business_row, false));
        assert_eq!(designs(&guided), designs(&full));
        assert!(guided.pruned > 0);
    }
    let guided = search(&cfg(2, &STRICT, false, true));
    let full = search(&cfg(2, &STRICT, false, false));
    assert_eq!(designs(&guided), designs(&full));
    assert!(guided.states < full.states);
}

fn first_failure(d: &Design) -> Prop {
    let r = check(d, &cfg(2, &STRICT, false, true), true);
    r.first_failure().expect("the design fails").property
}

#[test]
fn near_misses_fail_for_the_expected_reason() {
    let base = outbox_inbox();
    // Send after the commit, no scan: a crash in between loses the message.
    let after = Design {
        handler: vec![HOp::Tx(BIZ), HOp::Send],
        scan: None,
        ..base.clone()
    };
    assert_eq!(first_failure(&after), Prop::NoLoss);
    // The scan marks before sending: a crash in between loses it.
    let mark_first = Design {
        scan: Some(Scan {
            table: Table::Record,
            body: vec![SOp::Mark, SOp::Send],
        }),
        ..base.clone()
    };
    assert_eq!(first_failure(&mark_first), Prop::NoLoss);
    // The O row in its own transaction before the business write: a crash in
    // between sends a message for a request that never commits.
    let record_first = Design {
        handler: vec![HOp::Tx(REC), HOp::Tx(BIZ)],
        ..base.clone()
    };
    assert_eq!(first_failure(&record_first), Prop::NoGhost);
    // The id in its own transaction after the effect: a crash in between applies it twice.
    let id_after = Design {
        consumer: vec![COp::Check, COp::Tx(EFF), COp::Tx(SEEN), COp::Ack],
        ..base.clone()
    };
    assert_eq!(first_failure(&id_after), Prop::AtMostOnce);
    // The id before the effect: after a crash in between, the redelivered message is
    // skipped and acknowledged although its effect never committed (and never will).
    let id_before = Design {
        consumer: vec![COp::Check, COp::Tx(SEEN), COp::Tx(EFF), COp::Ack],
        ..base.clone()
    };
    assert_eq!(first_failure(&id_before), Prop::AckAfterPersist);
    let r = check(&id_before, &cfg(2, &STRICT, false, true), false);
    assert!(
        r.verdicts
            .iter()
            .any(|v| v.property == Prop::NoLoss && !v.holds)
    );
    // Ack before the effect.
    let ack_first = Design {
        consumer: vec![COp::Check, COp::Ack, COp::Tx(EFF | SEEN)],
        ..base
    };
    assert_eq!(first_failure(&ack_first), Prop::AckAfterPersist);
}

// ---------------------------------------------------------------------------
// Variants: each behind its own flag, the runs above unchanged.

/// `--updates`: two changes to one business row, every-change in place of no-loss.
fn updates(deletes: bool) -> Config {
    Config {
        messages: 2,
        business_row: true,
        updates: true,
        deletes,
        props: vec![
            Prop::EveryChange,
            Prop::AtMostOnce,
            Prop::AckAfterPersist,
            Prop::NoGhost,
            Prop::Quiescence,
            Prop::RowsSettle,
        ],
        ..Config::default()
    }
}

fn polling_publisher() -> Design {
    Design {
        handler: vec![HOp::Tx(BIZ)],
        scan: Some(Scan {
            table: Table::Business,
            body: vec![SOp::Send, SOp::Mark],
        }),
        ..outbox_inbox()
    }
}

#[test]
fn two_changes_between_two_scans_bring_down_the_polling_publisher_not_the_outbox() {
    for deletes in [false, true] {
        let c = updates(deletes);
        let r = check(&polling_publisher(), &c, true);
        let f = r.first_failure().expect("the polling publisher fails");
        assert_eq!(f.property, Prop::EveryChange, "deletes: {deletes}");
        // No crash: both changes commit before the scan reads the row.
        assert!(
            !f.trace.iter().any(|t| t.contains("CRASH")),
            "{:?}",
            f.trace
        );
        assert!(f.trace[1].contains("request 2: handler commits tx(B)"));
        let o = check(&outbox_inbox(), &c, false);
        assert!(o.verdicts.iter().all(|v| v.holds), "deletes: {deletes}");
    }
    // With one change per row, the polling publisher holds.
    let one = Config {
        updates: false,
        ..updates(false)
    };
    let r = check(&polling_publisher(), &one, false);
    assert!(r.verdicts.iter().all(|v| v.holds));
}

#[test]
fn two_concurrent_consumers_need_the_id_under_a_unique_constraint() {
    let c = Config {
        messages: 1,
        consumers: 2,
        ..cfg(1, &STRICT, false, true)
    };
    let mut r = search(&c);
    compare_with(
        &mut r,
        &c,
        &Config {
            consumers: 1,
            ..c.clone()
        },
        "one consumer",
    );
    assert_eq!(
        designs(&r),
        ["handler: tx(B+O) | scan: scan(O){send; mark} | consumer: tx(E+I!); ack"]
    );
    let s = &r.solutions[0];
    assert_eq!(s.size, 9);
    let needs: Vec<(&str, Prop)> = s
        .needs
        .iter()
        .map(|n| (n.without.as_str(), n.breaks))
        .collect();
    assert!(needs.contains(&(
        "the unique constraint of the consumer's tx(E+I!)",
        Prop::AtMostOnce
    )));
    // The inbox with a separate check falls: both consumers check before either records.
    assert_eq!(r.fallen.len(), 1);
    let f = &r.fallen[0];
    assert_eq!(f.design, OUTBOX_INBOX);
    assert_eq!(f.breaks, Some(Prop::AtMostOnce));
    assert!(
        f.trace
            .iter()
            .any(|t| t.starts_with("second consumer, message 1: check(I)"))
    );
    // And the unique constraint with the check in front is valid but not minimal.
    let checked = Design {
        consumer: vec![COp::Check, COp::Tx(EFF | SEEN | UNIQ), COp::Ack],
        ..outbox_inbox()
    };
    assert!(check(&checked, &c, false).verdicts.iter().all(|v| v.holds));
}

#[test]
fn an_effect_keyed_by_the_message_needs_neither_the_id_nor_the_check() {
    let c = Config {
        keyed_effect: true,
        ..cfg(1, &STRICT, false, true)
    };
    let mut r = search(&c);
    compare_with(
        &mut r,
        &c,
        &Config {
            keyed_effect: false,
            ..c.clone()
        },
        "not keyed",
    );
    assert_eq!(
        designs(&r),
        ["handler: tx(B+O) | scan: scan(O){send; mark} | consumer: tx(E); ack"]
    );
    assert_eq!(r.solutions[0].size, 7);
    assert_eq!(r.fallen.len(), 1);
    assert_eq!(r.fallen[0].design, OUTBOX_INBOX);
    assert_eq!(r.fallen[0].breaks, None);
    assert_eq!(
        r.fallen[0].contains.as_deref(),
        Some("handler: tx(B+O) | scan: scan(O){send; mark} | consumer: tx(E); ack")
    );
}
