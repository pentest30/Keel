//! Fairness-aware liveness checking for obligations of the form G(A -> F Q).
//!
//! A violation is a reachable fair run that stays forever in states where the obligation
//! is pending (A holds, Q does not). Semantics:
//! * every state may stutter (a run may stay put), so maximal finite runs are covered;
//! * every transition labelled `fair` is under strong fairness: if it is enabled
//!   infinitely often, it is taken infinitely often;
//! * unfair transitions (crash, retry, rollback, outage, lost ACK) are never required.
//!
//! The search is the Emerson–Lei style refinement: compute SCCs of the pending subgraph;
//! an SCC is a fair witness if every fair label enabled inside it is also taken by an
//! edge inside it; otherwise drop the states enabling an untaken label and recurse.

use crate::explore::{Graph, TraceStep};
use crate::model::State;
use serde::Serialize;
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Lasso {
    /// Shortest path to a state of the fair pending cycle.
    pub prefix: Vec<TraceStep>,
    /// One cycle inside the fair SCC (empty when the run simply stutters).
    pub cycle: Vec<TraceStep>,
    /// True when no fair transition is enabled and the run can stay put forever.
    pub stutters: bool,
}

pub fn find_fair_lasso(g: &Graph, pending: impl Fn(&State) -> bool) -> Option<Lasso> {
    let nodes: Vec<u32> = (0..g.states.len() as u32)
        .filter(|&i| pending(&g.states[i as usize]))
        .collect();
    let scc = search(g, &nodes)?;
    let start = scc[0];
    let inside: HashSet<u32> = scc.iter().copied().collect();
    let cycle = cycle_through(g, start, &inside);
    Some(Lasso {
        prefix: g.trace_to(start),
        stutters: cycle.is_empty(),
        cycle,
    })
}

/// Returns the fair SCC whose smallest state index is minimal (shortest prefix).
fn search(g: &Graph, nodes: &[u32]) -> Option<Vec<u32>> {
    let member: HashSet<u32> = nodes.iter().copied().collect();
    let mut best: Option<Vec<u32>> = None;
    for scc in tarjan(g, nodes, &member) {
        let inside: HashSet<u32> = scc.iter().copied().collect();
        let mut enabled = HashSet::new();
        let mut taken = HashSet::new();
        for &v in &scc {
            for &(l, w) in &g.edges[v as usize] {
                if !g.fair[l as usize] {
                    continue;
                }
                enabled.insert(l);
                if inside.contains(&w) {
                    taken.insert(l);
                }
            }
        }
        let bad: HashSet<u32> = enabled.difference(&taken).copied().collect();
        let found = if bad.is_empty() {
            Some(scc)
        } else {
            let rest: Vec<u32> = scc
                .iter()
                .copied()
                .filter(|&v| !g.edges[v as usize].iter().any(|(l, _)| bad.contains(l)))
                .collect();
            if rest.is_empty() {
                None
            } else {
                search(g, &rest)
            }
        };
        if let Some(c) = found
            && best.as_ref().is_none_or(|b| c[0] < b[0])
        {
            best = Some(c);
        }
    }
    best
}

/// Iterative Tarjan SCC over the subgraph induced by `member`. Components are sorted.
fn tarjan(g: &Graph, nodes: &[u32], member: &HashSet<u32>) -> Vec<Vec<u32>> {
    let mut index: HashMap<u32, u32> = HashMap::new();
    let mut low: HashMap<u32, u32> = HashMap::new();
    let mut on_stack: HashSet<u32> = HashSet::new();
    let mut stack: Vec<u32> = Vec::new();
    let mut out = Vec::new();
    let mut next = 0u32;

    for &root in nodes {
        if index.contains_key(&root) {
            continue;
        }
        index.insert(root, next);
        low.insert(root, next);
        next += 1;
        stack.push(root);
        on_stack.insert(root);
        let mut call: Vec<(u32, usize)> = vec![(root, 0)];

        while let Some(&(v, ei)) = call.last() {
            let es = &g.edges[v as usize];
            if ei < es.len() {
                call.last_mut().unwrap().1 += 1;
                let w = es[ei].1;
                if !member.contains(&w) {
                    continue;
                }
                if let Some(&iw) = index.get(&w) {
                    if on_stack.contains(&w) {
                        let lv = low.get_mut(&v).unwrap();
                        *lv = (*lv).min(iw);
                    }
                } else {
                    index.insert(w, next);
                    low.insert(w, next);
                    next += 1;
                    stack.push(w);
                    on_stack.insert(w);
                    call.push((w, 0));
                }
            } else {
                call.pop();
                let lv = low[&v];
                if let Some(&(u, _)) = call.last() {
                    let lu = low.get_mut(&u).unwrap();
                    *lu = (*lu).min(lv);
                }
                if lv == index[&v] {
                    let mut comp = Vec::new();
                    loop {
                        let w = stack.pop().unwrap();
                        on_stack.remove(&w);
                        comp.push(w);
                        if w == v {
                            break;
                        }
                    }
                    comp.sort_unstable();
                    out.push(comp);
                }
            }
        }
    }
    out
}

/// Shortest cycle from `start` back to itself inside the SCC (BFS), as trace steps.
fn cycle_through(g: &Graph, start: u32, inside: &HashSet<u32>) -> Vec<TraceStep> {
    let mut prev: HashMap<u32, (u32, u32)> = HashMap::new();
    let mut queue = VecDeque::new();
    for &(l, w) in &g.edges[start as usize] {
        if w == start {
            return vec![TraceStep {
                action: g.labels[l as usize].clone(),
                state: g.states[w as usize].describe(),
            }];
        }
        if inside.contains(&w) && !prev.contains_key(&w) {
            prev.insert(w, (start, l));
            queue.push_back(w);
        }
    }
    while let Some(v) = queue.pop_front() {
        for &(l, w) in &g.edges[v as usize] {
            if w == start {
                let mut rev = vec![TraceStep {
                    action: g.labels[l as usize].clone(),
                    state: g.states[w as usize].describe(),
                }];
                let mut cur = v;
                while cur != start {
                    let (p, pl) = prev[&cur];
                    rev.push(TraceStep {
                        action: g.labels[pl as usize].clone(),
                        state: g.states[cur as usize].describe(),
                    });
                    cur = p;
                }
                rev.reverse();
                return rev;
            }
            if inside.contains(&w) && !prev.contains_key(&w) {
                prev.insert(w, (v, l));
                queue.push_back(w);
            }
        }
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::db_first_problem;

    /// Builds a graph over `n` distinct dummy states with labelled edges.
    fn graph(n: usize, edges: &[(u32, &str, bool, u32)]) -> Graph {
        let p = db_first_problem();
        let states: Vec<State> = (0..n)
            .map(|i| {
                let mut s = State::initial(&p);
                s.crashes = i as u8; // distinct states
                s
            })
            .collect();
        let mut g = Graph {
            parent: (0..n)
                .map(|i| if i == 0 { None } else { Some((0, 0)) })
                .collect(),
            edges: vec![Vec::new(); n],
            labels: Vec::new(),
            fair: Vec::new(),
            complete: true,
            stopped_at_violation: false,
            transitions: edges.len(),
            states,
        };
        for &(from, label, fair, to) in edges {
            let l = match g.labels.iter().position(|x| x == label) {
                Some(l) => l as u32,
                None => {
                    g.labels.push(label.into());
                    g.fair.push(fair);
                    (g.labels.len() - 1) as u32
                }
            };
            g.edges[from as usize].push((l, to));
        }
        g
    }

    #[test]
    fn unfair_retry_loop_with_fair_exit_is_not_a_violation() {
        // 0 -ack_lost(unfair)-> 0, 0 -ack(fair)-> 1 (obligation discharged in 1)
        let g = graph(2, &[(0, "lost", false, 0), (0, "ack", true, 1)]);
        assert!(find_fair_lasso(&g, |s| s.crashes == 0).is_none());
    }

    #[test]
    fn deadlock_with_pending_obligation_is_a_violation() {
        let g = graph(2, &[(0, "crash", false, 1)]);
        let l = find_fair_lasso(&g, |_| true).unwrap();
        assert!(l.stutters);
    }

    #[test]
    fn fair_cycle_that_never_discharges_is_a_violation() {
        // 0 <-> 1 via fair steps, all pending; the only exit is unfair.
        let g = graph(
            3,
            &[(0, "a", true, 1), (1, "b", true, 0), (1, "leave", false, 2)],
        );
        let l = find_fair_lasso(&g, |s| s.crashes < 2).unwrap();
        assert!(!l.stutters);
        assert_eq!(l.cycle.len(), 2);
    }

    #[test]
    fn strong_fairness_prunes_states_enabling_an_untaken_exit() {
        // Cycle 0 <-> 1; state 1 also enables fair "exit" to 2 (discharged). Strong
        // fairness forces "exit" eventually, so there is no violation...
        let g = graph(
            3,
            &[(0, "a", true, 1), (1, "b", true, 0), (1, "exit", true, 2)],
        );
        assert!(find_fair_lasso(&g, |s| s.crashes < 2).is_none());
        // ...but a self-loop at 0 lets a fair run avoid state 1 forever only if "a" is
        // not required: "a" is fair and enabled at 0, so it is still forced.
        let g = graph(
            3,
            &[
                (0, "spin", true, 0),
                (0, "a", true, 1),
                (1, "exit", true, 2),
            ],
        );
        assert!(find_fair_lasso(&g, |s| s.crashes < 2).is_none());
    }
}
