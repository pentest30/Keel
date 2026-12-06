//! Reconstruction condition (spec §4.4): H(T1) = H(T2) -> E(T1) = E(T2).
//!
//! Given the finite modeled domain as (retained history, required events) pairs, the
//! mapping from history to events must be a function. Any two transactions with equal
//! retained history but different required events make reconstruction ambiguous.

use serde::Serialize;
use std::collections::HashMap;
use std::hash::Hash;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Ambiguity<H, E> {
    pub history: H,
    pub first_transaction: usize,
    pub first_events: E,
    pub second_transaction: usize,
    pub second_events: E,
}

/// Returns the first ambiguous pair, in input order.
pub fn check_reconstruction<H, E>(domain: &[(H, E)]) -> Result<(), Ambiguity<H, E>>
where
    H: Eq + Hash + Clone,
    E: Eq + Clone,
{
    let mut seen: HashMap<&H, usize> = HashMap::new();
    for (i, (h, e)) in domain.iter().enumerate() {
        match seen.get(h) {
            Some(&j) if domain[j].1 != *e => {
                return Err(Ambiguity {
                    history: h.clone(),
                    first_transaction: j,
                    first_events: domain[j].1.clone(),
                    second_transaction: i,
                    second_events: e.clone(),
                });
            }
            Some(_) => {}
            None => {
                seen.insert(h, i);
            }
        }
    }
    Ok(())
}
