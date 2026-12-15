//! Synthesis from a sketch of primitives: no relay, no deduplicating consumer named.
//! The searches below are the experiment's results, kept as regression tests.

use keel::sketch::{
    BIZ, COp, Config, Design, EFF, HOp, OnError, Prop, REC, Requeue, SEEN, SOp, SPECIFIED, STRICT,
    Scan, SearchReport, Table, UNIQ, VER, check, compare_with, mermaid, render_mermaid, search,
    space,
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
        on_error: None,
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

/// `--db-errors`: a transient error on a consumer transaction, and the unique violation
/// is an exception too.
fn db_errors(consumers: usize) -> Config {
    Config {
        messages: 1,
        consumers,
        db_errors: true,
        ..cfg(1, &STRICT, false, true)
    }
}

fn unique_consumer(on_error: OnError) -> Design {
    Design {
        consumer: vec![COp::Tx(EFF | SEEN | UNIQ), COp::Ack],
        on_error: Some(on_error),
        ..outbox_inbox()
    }
}

#[test]
fn with_database_errors_only_acking_on_the_unique_violation_holds() {
    let c = db_errors(2);
    // Ack on any error: a transient error acknowledges a message whose effect never
    // committed, and it is lost.
    let r = check(&unique_consumer(OnError::Always), &c, false);
    let fails: Vec<Prop> = r
        .verdicts
        .iter()
        .filter(|v| !v.holds)
        .map(|v| v.property)
        .collect();
    assert_eq!(fails, [Prop::NoLoss, Prop::AckAfterPersist]);
    let v = r
        .verdicts
        .iter()
        .find(|v| v.property == Prop::NoLoss)
        .unwrap();
    assert!(
        v.trace
            .iter()
            .any(|t| t.contains("TRANSIENT DB ERROR, caught: ack"))
    );
    // No handler: the duplicate's unique violation propagates, and the broker redelivers
    // it forever.
    let r = check(&unique_consumer(OnError::Never), &c, false);
    let fails: Vec<Prop> = r
        .verdicts
        .iter()
        .filter(|v| !v.holds)
        .map(|v| v.property)
        .collect();
    assert_eq!(fails, [Prop::Quiescence]);
    // Ack on the unique violation only.
    let r = check(&unique_consumer(OnError::OnUnique), &c, false);
    assert!(r.verdicts.iter().all(|v| v.holds));
}

#[test]
fn with_database_errors_the_minimal_consumers_use_the_duplicate_to_ack() {
    let c = db_errors(2);
    let mut r = search(&c);
    compare_with(
        &mut r,
        &c,
        &Config {
            db_errors: false,
            ..c.clone()
        },
        "no errors",
    );
    let mut found: Vec<(usize, String)> = r
        .solutions
        .iter()
        .map(|s| (s.size, s.design.clone()))
        .collect();
    found.sort();
    assert_eq!(
        found,
        [
            (
                9,
                "handler: tx(B+O) | scan: scan(O){send; mark} | consumer: tx(E+I!) \
                 | on error: ack on a unique violation only"
                    .to_string()
            ),
            (
                10,
                "handler: tx(B+O) | scan: scan(O){send; mark} | consumer: check(I); tx(E+I!); ack"
                    .to_string()
            ),
        ]
    );
    // The minimal design without errors falls: its unique violation now propagates.
    assert_eq!(r.fallen.len(), 1);
    assert_eq!(r.fallen[0].breaks, Some(Prop::Quiescence));
}

/// `--state-effect`: two changes to one row, and the effect sets the consumer's value.
fn state(consumers: usize, requeue: Requeue, versioned: bool, fix_producer: bool) -> Config {
    Config {
        messages: 2,
        business_row: true,
        updates: true,
        state_effect: true,
        versioned,
        consumers,
        requeue,
        fix_producer,
        props: vec![
            Prop::EveryChange,
            Prop::AckAfterPersist,
            Prop::NoGhost,
            Prop::Quiescence,
            Prop::RowsSettle,
            Prop::Converges,
        ],
        ..Config::default()
    }
}

const OUTBOX_PLAIN: &str = "handler: tx(B+O) | scan: scan(O){send; mark} | consumer: tx(E); ack";
const OUTBOX_VERSIONED: &str =
    "handler: tx(B+O) | scan: scan(O){send; mark} | consumer: tx(E>v); ack";

#[test]
fn a_value_needs_no_deduplication_with_one_consumer_and_redelivery_at_the_head() {
    let r = search(&state(1, Requeue::Head, true, true));
    assert_eq!(designs(&r), [OUTBOX_PLAIN]);
    assert_eq!(r.solutions[0].size, 7);
}

#[test]
fn a_value_needs_the_versioned_write_once_order_can_break() {
    for (consumers, requeue) in [(1, Requeue::Tail), (2, Requeue::Head), (2, Requeue::Tail)] {
        // Deduplication is not enough: no consumer without the versioned write holds.
        let r = search(&state(consumers, requeue, false, true));
        assert!(
            r.solutions.is_empty(),
            "{consumers} {requeue:?}: {:?}",
            designs(&r)
        );
        let r = search(&state(consumers, requeue, true, true));
        assert_eq!(designs(&r), [OUTBOX_VERSIONED], "{consumers} {requeue:?}");
        let s = &r.solutions[0];
        assert_eq!(s.size, 8);
        let n = s
            .needs
            .iter()
            .find(|n| n.without.starts_with("the version condition"))
            .expect("the version condition is needed");
        assert_eq!(n.breaks, Prop::Converges);
    }
    // The inbox of run 1 does not help: an older message applied last still wins.
    let inbox = Design {
        consumer: vec![COp::Check, COp::Tx(EFF | SEEN), COp::Ack],
        ..outbox_inbox()
    };
    let r = check(&inbox, &state(1, Requeue::Tail, false, false), false);
    let v = r
        .verdicts
        .iter()
        .find(|v| v.property == Prop::Converges)
        .unwrap();
    assert!(!v.holds);
    assert!(
        v.trace
            .iter()
            .any(|t| t.starts_with("CRASH of the consumer"))
    );
}

#[test]
fn the_polling_publisher_cannot_carry_a_value() {
    // The scan reads change 1, change 2 commits, and the mark covers both: change 2 is
    // never sent, whatever the consumer.
    let polling = Design {
        handler: vec![HOp::Tx(BIZ)],
        scan: Some(Scan {
            table: Table::Business,
            body: vec![SOp::Send, SOp::Mark],
        }),
        consumer: vec![COp::Tx(EFF | VER), COp::Ack],
        on_error: None,
    };
    for requeue in [Requeue::Head, Requeue::Tail] {
        let r = check(&polling, &state(1, requeue, true, false), false);
        let fails: Vec<Prop> = r
            .verdicts
            .iter()
            .filter(|v| !v.holds)
            .map(|v| v.property)
            .collect();
        assert_eq!(fails, [Prop::EveryChange, Prop::Converges]);
        assert!(!r.verdicts[0].trace.iter().any(|t| t.contains("CRASH")));
    }
}

/// What a Mermaid sequence diagram needs to parse: every actor declared before use,
/// arrows and notes of the known forms, and every `rect` and `loop` closed.
fn assert_mermaid(d: &str) {
    let mut lines = d.lines();
    assert_eq!(lines.next(), Some("sequenceDiagram"), "{d}");
    let mut declared: Vec<String> = Vec::new();
    let mut open = 0usize;
    for l in lines {
        let t = l.trim();
        if let Some(rest) = t.strip_prefix("participant ") {
            let (id, label) = rest.split_once(" as ").expect("participant X as label");
            assert!(!label.is_empty());
            declared.push(id.to_string());
        } else if t.starts_with("rect rgb(") || t.starts_with("loop ") {
            open += 1;
        } else if t == "end" {
            assert!(open > 0, "an end with nothing open:\n{d}");
            open -= 1;
        } else if let Some(rest) = t.strip_prefix("Note over ") {
            let (who, text) = rest.split_once(": ").expect("Note over X: text");
            assert!(!text.is_empty());
            for w in who.split(',') {
                assert!(declared.iter().any(|x| x == w), "{w} undeclared:\n{d}");
            }
        } else {
            let (arrow, text) = t.split_once(": ").expect("an arrow with a text");
            let bare = text.replace("#59;", "").replace("#35;", "");
            assert!(
                !text.is_empty() && !bare.contains(';') && !bare.contains('#'),
                "{t}"
            );
            let (from, to) = arrow
                .split_once("->>")
                .or_else(|| arrow.split_once("-x"))
                .unwrap_or_else(|| panic!("unknown line {t:?}:\n{d}"));
            for w in [from, to] {
                assert!(declared.iter().any(|x| x == w), "{w} undeclared:\n{d}");
            }
        }
    }
    assert_eq!(open, 0, "a rect or loop left open:\n{d}");
}

#[test]
fn a_counterexample_draws_as_a_sequence_diagram() {
    // No-ghost without a crash: the message leaves before the business write commits.
    let ghost = Design {
        handler: vec![HOp::Send, HOp::Tx(BIZ)],
        scan: None,
        consumer: vec![COp::Check, COp::Tx(EFF | SEEN)],
        on_error: None,
    };
    let c = check(&ghost, &cfg(1, &STRICT, false, false), false);
    let f = c
        .verdicts
        .iter()
        .find(|v| v.property == Prop::NoGhost)
        .expect("no-ghost is checked");
    assert!(!f.holds);
    let d = mermaid(&f.steps, &f.loop_steps, f.property);
    assert_mermaid(&d);
    assert!(d.contains("R1->>Broker: message 1"), "{d}");
    assert!(
        d.contains("Note over R1,C1: no-ghost is broken here"),
        "{d}"
    );
    assert!(!d.contains("CRASH"), "no fault is needed:\n{d}");

    // A fair cycle: the inbox without its ack redelivers forever, in a loop.
    let mut no_ack = outbox_inbox();
    no_ack.consumer.pop();
    let c = check(&no_ack, &cfg(1, &STRICT, false, false), false);
    let q = c
        .verdicts
        .iter()
        .find(|v| v.property == Prop::Quiescence)
        .expect("quiescence is checked");
    assert!(!q.holds && !q.loop_steps.is_empty());
    let d = mermaid(&q.steps, &q.loop_steps, q.property);
    assert_mermaid(&d);
    assert!(d.contains("loop forever: quiescence never holds"), "{d}");
}

#[test]
fn the_mermaid_report_draws_every_counterexample_of_the_search() {
    let mut r = search(&cfg(1, &STRICT, false, true));
    compare_with(
        &mut r,
        &cfg(1, &STRICT, false, true),
        &cfg(1, &SPECIFIED, false, true),
        "x",
    );
    let md = render_mermaid(&r);
    let needs: usize = r.solutions.iter().map(|s| s.needs.len()).sum();
    let fallen = r.fallen.iter().filter(|f| f.breaks.is_some()).count();
    assert_eq!(md.matches("```mermaid").count(), needs + fallen, "{md}");
    for block in md.split("```mermaid\n").skip(1) {
        assert_mermaid(block.split("```").next().expect("a closed block"));
    }
}
