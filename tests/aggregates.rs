//! Independent aggregate groups are explored separately (`verify::aggregate_groups`).
//! These tests check the decomposition against exploring the whole product: every
//! property must reach the same verdict either way.

use keel::catalog::{self, scenario};
use keel::spec::{Authority, Problem};
use keel::verify::{Verdict, aggregate_groups, verify};

fn product(p: &Problem) -> Problem {
    let mut q = p.clone();
    q.limits.explore_product = true;
    q
}

/// Compares every catalog protocol under `p`, split and as a product. A property is
/// compared wherever the product reaches a definite verdict; where the product exceeds
/// its state budget, the split run must still be at least as definite. Returns how many
/// property verdicts were compared and how many only the split run settled.
fn same_verdicts(p: &Problem) -> (usize, usize) {
    assert!(aggregate_groups(p).is_some(), "{} has one group", p.name);
    assert!(aggregate_groups(&product(p)).is_none());
    let (mut compared, mut settled) = (0, 0);
    for proto in catalog::all() {
        let split = verify(p, &proto);
        let whole = verify(&product(p), &proto);
        for (a, b) in split.properties.iter().zip(&whole.properties) {
            assert_eq!(a.id, b.id);
            match b.verdict {
                Verdict::Verified | Verdict::Rejected => {
                    assert_eq!(
                        a.verdict,
                        b.verdict,
                        "{}: {} {}",
                        p.name,
                        proto.id,
                        a.id.code()
                    );
                    compared += 1;
                }
                _ => {
                    if matches!(a.verdict, Verdict::Verified | Verdict::Rejected) {
                        settled += 1;
                    }
                }
            }
        }
        if whole.exploration.complete {
            assert_eq!(split.verdict, whole.verdict, "{}: {}", p.name, proto.id);
            assert!(
                split.exploration.states <= whole.exploration.states,
                "{}: {} split {} > product {}",
                p.name,
                proto.id,
                split.exploration.states,
                whole.exploration.states
            );
        }
    }
    (compared, settled)
}

/// Every authority, and a budget below the default: some of the products exceed the default
/// too, and exploring them that far takes minutes.
fn all_authorities(mut p: Problem) -> Problem {
    p.limits.max_states = 500_000;
    p.allowed_authorities = Authority::ALL.to_vec();
    p
}

#[test]
fn split_matches_product_on_two_aggregates() {
    let (compared, settled) = same_verdicts(&all_authorities(scenario("two-aggregates").unwrap()));
    println!("two-aggregates: {compared} compared, {settled} settled only when split");
    assert!(compared > 200, "{compared}");
}

/// Two operations contend on one aggregate and a third is independent, with ordering,
/// convergence, the append dedup window and dedup expiry all checked.
#[test]
fn split_matches_product_with_a_contended_group() {
    let mut p = all_authorities(scenario("ordered-db-first").unwrap());
    p.domain.quantities = vec![30, 30, 30];
    p.domain.keys = vec![0, 0, 1];
    p.requirements.per_key_convergence = true;
    p.failures.append_dedup_window = true;
    p.failures.dedup_expiry = true;
    let (compared, settled) = same_verdicts(&p);
    println!("contended group: {compared} compared, {settled} settled only when split");
    assert!(compared > 100, "{compared}");
    assert!(settled > 0);
}

#[test]
fn split_reports_its_groups_and_saves_states() {
    let p = scenario("two-aggregates").unwrap();
    let proto = catalog::get("outbox").unwrap();
    let split = verify(&p, &proto);
    let whole = verify(&product(&p), &proto);
    assert_eq!(split.exploration.groups, 2);
    assert_eq!(whole.exploration.groups, 1);
    assert!(split.exploration.states * 10 < whole.exploration.states);
}
