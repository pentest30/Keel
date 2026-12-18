//! MassTransit v8.5.13's bus outbox (MassTransit/MassTransit tag v8.5.13, commit 42e28676),
//! EF Core with PostgreSQL and RabbitMQ, modeled from the code in
//! `validation/library/masstransit/`. Each asserted hypothesis cites the library or its
//! documentation; the batch hypotheses are contradicted by the code (and the processing one by
//! a bench test, `validation/library/masstransit/bench`); fair_progress has no source. No
//! documented loss, so no exception. This keeps the verdict that
//! `validation/library/masstransit/REPORT.md` reports.
//!
//! Re-run with the vocabulary of 2026-12 (REPORT.md, last section): no `dispatch`, since every
//! send goes through the delivery service; batch_process_isolated stays contradicted by the
//! oldest-outbox lock and the bench; batch_read_isolated is contradicted by the delivery loop,
//! which deserializes each message outside its per-message catch (read, not run);
//! message_ids_unique is sourced by the keys the library and the database make.

use keel::ablation::{Cause, JudgedProperty, Judgement, Need, Premise, Support, judge};
use keel::hypotheses::{Component, Hypothesis};
use keel::protocol::{Protocol, Step, Worker};
use keel::spec::Problem;
use keel::verify::{Counterexample, PropId, Verdict};
use serde_json::Value;

const PIN: &str = "MassTransit/MassTransit@42e28676e3037acdf496b36b35b959bfe6318802:";
const READ_STOP: &str = "BATCH: a record that fails at every pass enters the outbox relay's batch; the pass stops at it, and no record of the batch advances";
const STALL: &str = "BATCH: a record that fails at every processing enters the outbox relay's batch; the records the pass reaches after it do not advance";

fn masstransit() -> (Problem, Protocol) {
    let p: Problem = serde_json::from_str(include_str!(
        "../validation/library/masstransit/masstransit.problem.json"
    ))
    .expect("valid problem");
    let d: Value = serde_json::from_str(include_str!(
        "../validation/library/masstransit/masstransit.design.json"
    ))
    .unwrap();
    (p, serde_json::from_value(d).expect("valid design"))
}

fn property(j: &Judgement, id: PropId) -> &JudgedProperty {
    j.properties
        .iter()
        .find(|x| x.property == id)
        .unwrap_or_else(|| panic!("{} not judged", id.code()))
}

fn premise(x: &JudgedProperty, h: Hypothesis) -> &Premise {
    x.premises
        .iter()
        .find(|y| y.hypotheses == [h])
        .unwrap_or_else(|| panic!("{}: {:?}", x.property.code(), x.premises))
}

fn trace(cx: Option<&Counterexample>) -> Vec<String> {
    match cx {
        Some(Counterexample::Liveness { prefix, cycle, .. }) => prefix
            .iter()
            .chain(cycle.iter())
            .map(|s| s.action.clone())
            .collect(),
        Some(Counterexample::Safety { trace, .. }) => {
            trace.iter().map(|s| s.action.clone()).collect()
        }
        None => Vec::new(),
    }
}

/// `source:line-end_line` of each item, to match a citation by its file and range.
fn ranges<'a>(items: impl IntoIterator<Item = &'a keel::evidence::Evidence>) -> Vec<String> {
    items
        .into_iter()
        .map(|e| {
            format!(
                "{}:{}-{}",
                e.source,
                e.line.unwrap_or(0),
                e.end_line.unwrap_or(0)
            )
        })
        .collect()
}

fn has(cited: &[String], want: &str) {
    assert!(
        cited.iter().any(|c| c.ends_with(want)),
        "{want}: {cited:#?}"
    );
}

#[test]
fn the_model_is_valid_pinned_and_every_asserted_hypothesis_has_a_source() {
    let (p, d) = masstransit();
    assert!(p.validate().is_ok(), "{:?}", p.validate());
    assert!(p.exceptions.is_empty(), "no documented loss on this path");
    assert_eq!(d.batched, vec![Component::OutboxRelay]);
    for h in &p.assumes {
        let key = format!("assumes.{}", h.key());
        let sources = p.evidence.get(&key);
        assert!(
            sources.is_some_and(|s| !s.is_empty()),
            "{} is asserted without a source",
            h.key()
        );
    }
    // No dispatch: after the commit the scope only wakes the delivery service, which sends
    // every message. The commit is the only request-path step.
    assert!(!d.steps.contains(&Step::Dispatch), "{:?}", d.steps);
    assert_eq!(d.steps.len(), 1);
    has(
        &ranges(&d.evidence["design.steps[0]"]),
        "EntityFrameworkCoreIntegration/EntityFrameworkScopedBusContext.cs:51-57",
    );
    // The relay confirms, never gives up, and reads every outbox whatever its age.
    match d.workers[..] {
        [
            Worker::OutboxRelay {
                unconfirmed: false,
                gives_up: false,
                skips_aged: false,
                ..
            },
        ] => {}
        ref w => panic!("{w:?}"),
    }
    // The pinned code contradicts both batch hypotheses: neither is asserted.
    for h in [
        Hypothesis::BatchReadIsolated,
        Hypothesis::BatchProcessIsolated,
    ] {
        assert!(!p.assumes(h), "{}", h.key());
        assert!(
            p.contradicted_by.get(&h).is_some_and(|c| !c.is_empty()),
            "{}",
            h.key()
        );
    }
    // Every citation of the library is pinned to the tag's commit.
    let all = p
        .evidence
        .values()
        .chain(d.evidence.values())
        .chain(p.contradicted_by.values())
        .flatten();
    for e in all {
        if e.source.contains("MassTransit/") {
            assert!(e.source.starts_with(PIN), "{}", e.source);
        }
    }
}

/// The outbox rows the relay reads are keyed by an OutboxId the library makes with
/// NewId.NextGuid() and by a SequenceNumber the database assigns; the application's MessageId
/// keys no row. So no commit can lose its outbox row to another's id: message_ids_unique is
/// needed by INV-03 and LIV-01, and sourced.
#[test]
fn message_ids_unique_is_sourced_by_keys_the_library_and_the_database_make() {
    let (p, d) = masstransit();
    assert!(p.assumes(Hypothesis::MessageIdsUnique));
    let sources = ranges(&p.evidence["assumes.message_ids_unique"]);
    for want in [
        "EntityFrameworkCoreIntegration/EntityFrameworkScopedBusContext.cs:64-77",
        "Configuration/EntityFrameworkOutboxConfigurationExtensions.cs:288-289",
        "Configuration/EntityFrameworkOutboxConfigurationExtensions.cs:324-327",
        "EntityFrameworkCoreIntegration/EntityFrameworkOutboxExtensions.cs:24-61",
    ] {
        has(&sources, want);
    }
    let j = judge(&p, &d);
    for id in [PropId::Inv03, PropId::Liv01] {
        let x = premise(property(&j, id), Hypothesis::MessageIdsUnique);
        assert_eq!(x.need, Need::Needed, "{}", id.code());
        assert_eq!(x.support, Support::Sourced, "{}", id.code());
        assert!(
            trace(x.counterexample.as_ref())
                .iter()
                .any(|a| a.contains("its outbox row has op")),
            "{}: {:?}",
            id.code(),
            x.counterexample
        );
    }
}

/// The read: the delivery loop deserializes each message's headers before its per-message
/// catch, so a message it cannot deserialize throws out of the pass, which rolls back the
/// outbox's transaction and starts again from the same oldest outbox. With those citations
/// LIV-01 is REJECTED on batch_read_isolated, with the trace. Nothing documented ends it: no
/// give-up, no expiry, so no `until`.
#[test]
fn keel_rejects_eventual_publication_on_a_message_the_delivery_cannot_read() {
    let (p, d) = masstransit();
    let cited = ranges(&p.contradicted_by[&Hypothesis::BatchReadIsolated]);
    for want in [
        "EntityFrameworkCoreIntegration/BusOutboxDeliveryService.cs:230-253",
        "EntityFrameworkCoreIntegration/BusOutboxDeliveryService.cs:161-165",
        "src/MassTransit/Retry.cs:133-137",
        "EntityFrameworkCoreIntegration/PostgresLockStatementFormatter.cs:29-29",
        "src/MassTransit/Serialization/SystemTextJsonMessageSerializer.cs:127-128",
    ] {
        has(&cited, want);
    }
    let j = judge(&p, &d);
    assert_eq!(j.verdict, Verdict::Rejected, "{:?}", j.reasons);
    let liv01 = property(&j, PropId::Liv01);
    assert_eq!(liv01.verdict, Verdict::Rejected, "{}", liv01.detail);
    assert_eq!(liv01.cause, Cause::ContradictedPremise);
    assert!(
        liv01.detail.contains("batch_read_isolated")
            && liv01.detail.contains("BusOutboxDeliveryService.cs:230-253"),
        "{}",
        liv01.detail
    );
    let t = trace(liv01.counterexample.as_ref());
    assert!(t.iter().any(|a| a == READ_STOP), "{t:#?}");
    assert!(liv01.exceptions.is_empty());
    match &liv01.counterexample {
        Some(Counterexample::Liveness { until, .. }) => assert!(until.is_empty(), "{until:?}"),
        other => panic!("{other:?}"),
    }
    let read = premise(liv01, Hypothesis::BatchReadIsolated);
    assert_eq!(read.need, Need::Needed);
    assert_eq!(read.support, Support::Contradicted);
    // The only property rejected.
    let rejected: Vec<&str> = j
        .properties
        .iter()
        .filter(|x| x.verdict == Verdict::Rejected)
        .map(|x| x.property.code())
        .collect();
    assert_eq!(rejected, ["LIV-01"]);
}

/// The processing: a send fault ends the outbox's delivery and the pass, and the next pass
/// locks the same oldest outbox (reproduced by the bench, oversized-message and full-queue).
/// LIV-01 needs batch_process_isolated, and the code contradicts it, with its own trace.
#[test]
fn the_oldest_outbox_lock_contradicts_batch_process_isolated() {
    let (p, d) = masstransit();
    let cited = ranges(&p.contradicted_by[&Hypothesis::BatchProcessIsolated]);
    for want in [
        "EntityFrameworkCoreIntegration/PostgresLockStatementFormatter.cs:29-29",
        "EntityFrameworkCoreIntegration/BusOutboxDeliveryService.cs:296-302",
        "validation/library/masstransit/bench/Program.cs:241-273",
        "validation/library/masstransit/bench/Program.cs:278-311",
    ] {
        has(&cited, want);
    }
    let j = judge(&p, &d);
    let x = premise(
        property(&j, PropId::Liv01),
        Hypothesis::BatchProcessIsolated,
    );
    assert_eq!(x.need, Need::Needed);
    assert_eq!(x.support, Support::Contradicted);
    assert!(
        trace(x.counterexample.as_ref()).iter().any(|a| a == STALL),
        "{:?}",
        x.counterexample
    );
}

/// Without the read's citations, the model is as it was before the re-run: LIV-01 is REJECTED
/// on the processing, citing the lock and the bench, and the read is a needed premise without
/// a source, with its own trace.
#[test]
fn without_the_read_citations_the_bench_block_still_rejects() {
    let (mut p, d) = masstransit();
    p.contradicted_by.remove(&Hypothesis::BatchReadIsolated);
    let j = judge(&p, &d);
    let liv01 = property(&j, PropId::Liv01);
    assert_eq!(liv01.verdict, Verdict::Rejected, "{}", liv01.detail);
    assert_eq!(liv01.cause, Cause::ContradictedPremise);
    assert!(
        liv01.detail.contains("batch_process_isolated")
            && liv01
                .detail
                .contains("PostgresLockStatementFormatter.cs:29")
            && liv01.detail.contains("Program.cs:241-273"),
        "{}",
        liv01.detail
    );
    let t = trace(liv01.counterexample.as_ref());
    assert!(t.iter().any(|a| a == STALL), "{t:#?}");
    let read = premise(liv01, Hypothesis::BatchReadIsolated);
    assert_eq!(read.need, Need::Needed);
    assert_eq!(read.support, Support::Unsourced);
    assert!(
        trace(read.counterexample.as_ref())
            .iter()
            .any(|a| a == READ_STOP)
    );
}

/// Without any contradiction, both batch premises show as needed and unsourced, each with its
/// trace: LIV-01 is CONDITIONAL.
#[test]
fn without_the_citations_the_stopped_batch_is_an_unsourced_premise() {
    let (mut p, d) = masstransit();
    p.contradicted_by.clear();
    let j = judge(&p, &d);
    let liv01 = property(&j, PropId::Liv01);
    assert_eq!(liv01.verdict, Verdict::Conditional, "{}", liv01.detail);
    for (h, stop) in [
        (Hypothesis::BatchReadIsolated, READ_STOP),
        (Hypothesis::BatchProcessIsolated, STALL),
    ] {
        let x = premise(liv01, h);
        assert_eq!(x.need, Need::Needed, "{}", h.key());
        assert_eq!(x.support, Support::Unsourced, "{}", h.key());
        assert!(
            trace(x.counterexample.as_ref()).iter().any(|a| a == stop),
            "{}: {:?}",
            h.key(),
            x.counterexample
        );
    }
}

/// The publication gap and database-first visibility rest only on cited premises: VERIFIED,
/// with what they depend on. The liveness of the database side waits on fair_progress.
#[test]
fn safety_is_verified_on_cited_code_and_fair_progress_stays_unsourced() {
    let (p, d) = masstransit();
    let j = judge(&p, &d);
    for id in [PropId::Inv03, PropId::Inv05, PropId::Inv06] {
        let x = property(&j, id);
        assert_eq!(x.verdict, Verdict::Verified, "{}: {}", id.code(), x.detail);
        assert!(
            x.depends_on
                .iter()
                .any(|d| d == "assumes.commit_errors_propagate"),
            "{}: {:?}",
            id.code(),
            x.depends_on
        );
    }
    assert!(
        property(&j, PropId::Inv03)
            .depends_on
            .iter()
            .any(|d| d == "assumes.single_instance(outbox_relay)")
    );
    for id in [PropId::Liv02, PropId::Liv05] {
        let x = property(&j, id);
        assert_eq!(
            x.verdict,
            Verdict::Conditional,
            "{}: {}",
            id.code(),
            x.detail
        );
        assert!(x.detail.contains("assumes.fair_progress"), "{}", x.detail);
    }
}
