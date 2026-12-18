//! Migration: orders of the changes in which no intermediate design breaks what held
//! before it, and rejection of a given order at its first regressing step.

use keel::catalog::{self, db_first_problem};
use keel::migrate::{ALLOWED_AUTHORITY, MigrationOutcome, migrate};
use keel::protocol::{Dedup, Protocol, Step, Worker};
use keel::repair::Diff;
use keel::spec::Authority;
use keel::verify::Verdict;

fn proto(id: &str) -> Protocol {
    catalog::get(id).unwrap_or_else(|| panic!("no protocol {id}"))
}

/// Outbox to CDC: 1 switches the commit from outbox to history, 2 removes the outbox
/// relay, 3 the outbox cleanup, 4 adds the history relay, 5 the history expiry.
fn outbox_to_cdc(order: Option<&[usize]>) -> keel::migrate::MigrationReport {
    migrate(
        &db_first_problem(),
        &proto("outbox"),
        &proto("cdc-reconstruction"),
        "test",
        order,
    )
    .expect("valid migration")
}

#[test]
fn any_subset_of_the_changes_is_a_design_between_the_two() {
    let (from, to) = (proto("outbox"), proto("cdc-reconstruction"));
    let diff = Diff::between(&from, &to);
    assert_eq!(diff.len(), 5);
    assert_eq!(diff.apply(&[false; 5]), from);
    assert_eq!(diff.apply(&[true; 5]), to);
    // Only the history relay added: the old path is untouched and both relays coexist.
    let expanded = diff.apply(&[false, false, false, true, false]);
    assert_eq!(expanded.steps, from.steps);
    assert_eq!(expanded.workers.len(), 3);
    assert!(expanded.workers.contains(&Worker::HistoryRelay {
        ordered: false,
        positional: false
    }));
}

#[test]
fn identical_designs_have_nothing_to_migrate() {
    let r = migrate(
        &db_first_problem(),
        &proto("outbox"),
        &proto("outbox"),
        "test",
        None,
    )
    .expect("valid");
    assert_eq!(r.outcome, MigrationOutcome::NothingToMigrate);
    assert!(r.steps.is_empty() && r.changes.is_empty());
}

#[test]
fn outbox_to_cdc_expands_switches_then_contracts() {
    let r = outbox_to_cdc(None);
    assert_eq!(r.outcome, MigrationOutcome::SafeOrder);
    assert_eq!(r.regressions, 0);
    assert_eq!(r.designs_verified, 32);
    let order: Vec<usize> = r.steps.iter().map(|s| s.change).collect();
    assert_eq!(
        order,
        vec![4, 5, 1, 2, 3],
        "add the new path, switch, then remove the old one"
    );
    assert!(r.steps.iter().all(|s| s.state.verdict == Verdict::Verified));
    // Switching the commit or removing the old relay first leaves events unpublished.
    let first: Vec<usize> = r.unsafe_first.iter().map(|u| u.change).collect();
    assert_eq!(first, vec![1, 2]);
    assert!(
        r.unsafe_first
            .iter()
            .all(|u| u.breaks.contains(&"LIV-01".to_string()))
    );
}

#[test]
fn a_plan_that_removes_the_old_relay_first_is_rejected() {
    let r = outbox_to_cdc(Some(&[2, 4, 1, 3, 5]));
    assert_eq!(r.outcome, MigrationOutcome::GivenOrderRejected);
    let first = &r.steps[0];
    assert_eq!(first.change, 2);
    assert!(
        first.breaks.contains(&"LIV-01".to_string()),
        "{:?}",
        first.breaks
    );
    assert!(
        first.evidence.is_some(),
        "the regression comes with the verifier's reason"
    );
    assert_eq!(r.safe_order, Some(vec![4, 5, 1, 2, 3]));
}

#[test]
fn a_safe_plan_is_accepted_as_given() {
    let r = outbox_to_cdc(Some(&[4, 1, 2, 3, 5]));
    assert_eq!(r.outcome, MigrationOutcome::GivenOrderSafe);
    assert_eq!(r.regressions, 0);
    assert_eq!(r.safe_order, None);
}

#[test]
fn a_dual_write_keeps_its_direct_publish_until_the_relay_runs() {
    let r = migrate(
        &db_first_problem(),
        &proto("dual-write-db-first"),
        &proto("outbox"),
        "test",
        None,
    )
    .expect("valid");
    assert_eq!(r.outcome, MigrationOutcome::SafeOrder);
    let position = |needle: &str| {
        r.steps
            .iter()
            .position(|s| s.edit.describe().contains(needle))
            .unwrap_or_else(|| panic!("no step {needle}"))
    };
    assert!(position("add RELAY(outbox)") < position("remove step 2 PUBLISH(direct)"));
    assert_eq!(
        r.steps.last().map(|s| s.state.verdict),
        Some(Verdict::Verified)
    );
}

#[test]
fn a_degrading_target_is_reported_with_its_regression() {
    let r = migrate(
        &db_first_problem(),
        &proto("outbox"),
        &proto("outbox-no-dedup"),
        "test",
        None,
    )
    .expect("valid");
    assert_eq!(r.outcome, MigrationOutcome::OnlyWithRegressions);
    assert_eq!(r.regressions, 1);
    assert_eq!(r.steps[0].breaks, vec!["INV-04".to_string()]);
}

#[test]
fn an_authority_the_problem_forbids_counts_as_broken() {
    // The database-first problem allows only the database as authority.
    let p = db_first_problem();
    let journal = proto("event-sourcing-journal-db-first");
    let authority_step = |r: &keel::migrate::MigrationReport| {
        r.steps
            .iter()
            .find(|s| matches!(s.edit, keel::repair::Edit::ChangeAuthority { .. }))
            .expect("the authority changes")
            .clone()
    };

    let r = migrate(&p, &proto("outbox"), &journal, "test", None).expect("valid");
    assert_eq!(r.target.verdict, Verdict::Rejected);
    assert_eq!(r.target.broken, vec![ALLOWED_AUTHORITY.to_string()]);
    assert_eq!(r.outcome, MigrationOutcome::OnlyWithRegressions);
    let switch = authority_step(&r);
    assert!(switch.breaks.contains(&ALLOWED_AUTHORITY.to_string()));
    assert_eq!(
        switch.evidence.as_deref(),
        Some("authority 'independent journal' is not allowed by the problem")
    );

    // Back to the allowed authority: the switch fixes it.
    let back = migrate(&p, &journal, &proto("outbox"), "test", None).expect("valid");
    assert!(back.start.broken.contains(&ALLOWED_AUTHORITY.to_string()));
    assert_eq!(back.target.verdict, Verdict::Verified);
    assert!(
        authority_step(&back)
            .fixes
            .contains(&ALLOWED_AUTHORITY.to_string())
    );
}

#[test]
fn orders_must_list_every_change_once() {
    let p = db_first_problem();
    let (from, to) = (proto("outbox"), proto("cdc-reconstruction"));
    assert!(migrate(&p, &from, &to, "test", Some(&[1, 1, 2, 3, 4])).is_err());
    assert!(migrate(&p, &from, &to, "test", Some(&[1, 2, 3])).is_err());
    assert!(migrate(&p, &from, &to, "test", Some(&[0, 1, 2, 3, 4])).is_err());
}

#[test]
fn large_migrations_are_refused_before_any_verification() {
    let design = |steps: Vec<Step>, workers: Vec<Worker>| Protocol {
        id: "x".into(),
        name: "x".into(),
        pattern: None,
        authority: Authority::Database,
        steps,
        workers,
        dedup: Dedup::Atomic,
        acks_failures: false,
        batched: Vec::new(),
        outside_model: Vec::new(),
        description: String::new(),
        evidence: Default::default(),
    };
    let from = design(vec![Step::ReadCheck; 8], vec![]);
    let to = design(
        vec![Step::Publish; 8],
        vec![
            Worker::OutboxRelay {
                ordered: false,
                positional: false,
                unconfirmed: false,
                gives_up: false,
                skips_aged: false,
            },
            Worker::OutboxCleanup { require_sent: true },
            Worker::Projector,
        ],
    );
    let err = migrate(&db_first_problem(), &from, &to, "test", None).unwrap_err();
    assert!(err.contains("11 changes"), "{err}");
}
