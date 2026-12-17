//! Fairness-aware liveness checking, for any explored system (`explore::System`).
//!
//! Two analyses share the graph:
//!
//! * Obligations of the form G(A -> F Q) (`fair_component`, `find_fair_lasso`). A
//!   violation is a reachable fair run that stays forever in states where the obligation
//!   is pending (A holds, Q does not). Semantics:
//!   * every state may stutter (a run may stay put), so maximal finite runs are covered;
//!   * every fairness class is under strong fairness: if one of its labels is enabled
//!     infinitely often, one is taken infinitely often (by default each fair label is its
//!     own class);
//!   * unfair transitions (crash, retry, rollback, outage, lost ACK) are never required.
//!
//!   The search is the Emerson–Lei style refinement: compute SCCs of the pending subgraph;
//!   an SCC is a fair witness if every fairness class enabled inside it is also taken by
//!   an edge inside it; otherwise drop the states enabling an untaken class and recurse.
//!
//! * Where runs end (`bottom_components`). Once the unfair steps stop, a run under
//!   strong fairness of the fair steps ends in a bottom component of the graph of fair
//!   steps and visits each of its states. A component that holds a state which lost a
//!   successor at the state budget is never taken for a bottom one.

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

/// The catalogue's lasso, as trace steps.
pub fn find_fair_lasso(g: &Graph, pending: impl Fn(&State) -> bool) -> Option<Lasso> {
    let scc = fair_component(g, pending)?;
    let start = scc[0];
    let inside: HashSet<u32> = scc.iter().copied().collect();
    let cycle: Vec<TraceStep> = shortest_cycle(g, start, &inside)
        .into_iter()
        .map(|(l, s)| TraceStep {
            action: g.labels[l as usize].clone(),
            state: g.states[s as usize].describe(),
        })
        .collect();
    Some(Lasso {
        prefix: g.trace_to(start),
        stutters: cycle.is_empty(),
        cycle,
    })
}

/// A fair component that stays among `pending` states, sorted: the one whose smallest
/// state index is minimal (shortest prefix). A single state with no edge inside is a run
/// that stutters there.
pub fn fair_component<S, L>(g: &Graph<S, L>, pending: impl Fn(&S) -> bool) -> Option<Vec<u32>> {
    let nodes: Vec<u32> = (0..g.states.len() as u32)
        .filter(|&i| pending(&g.states[i as usize]))
        .collect();
    fair_component_among(g, &nodes)
}

/// `fair_component` with the pending states given by index, in increasing order.
pub fn fair_component_among<S, L>(g: &Graph<S, L>, nodes: &[u32]) -> Option<Vec<u32>> {
    let mut t = Tarjan::new(g.states.len());
    search(g, &mut t, nodes)
}

fn search<S, L>(g: &Graph<S, L>, t: &mut Tarjan, nodes: &[u32]) -> Option<Vec<u32>> {
    let mut best: Option<Vec<u32>> = None;
    for scc in t.components(g, nodes, |_| true) {
        for &v in &scc {
            t.mark[v as usize] = true;
        }
        let mut enabled = HashSet::new();
        let mut taken = HashSet::new();
        for &v in &scc {
            for &(l, w) in &g.edges[v as usize] {
                let Some(c) = g.class[l as usize] else {
                    continue;
                };
                enabled.insert(c);
                if t.mark[w as usize] {
                    taken.insert(c);
                }
            }
        }
        for &v in &scc {
            t.mark[v as usize] = false;
        }
        let bad: HashSet<u32> = enabled.difference(&taken).copied().collect();
        let found = if bad.is_empty() {
            Some(scc)
        } else {
            let rest: Vec<u32> = scc
                .iter()
                .copied()
                .filter(|&v| {
                    !g.edges[v as usize]
                        .iter()
                        .any(|&(l, _)| g.class[l as usize].is_some_and(|c| bad.contains(&c)))
                })
                .collect();
            if rest.is_empty() {
                None
            } else {
                search(g, t, &rest)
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

/// Strongly connected components with arrays sized once per graph (iterative Tarjan).
struct Tarjan {
    index: Vec<u32>,
    low: Vec<u32>,
    on_stack: Vec<bool>,
    member: Vec<bool>,
    /// Scratch membership, free for the caller between two calls of `components`.
    mark: Vec<bool>,
}

const NONE: u32 = u32::MAX;

impl Tarjan {
    fn new(n: usize) -> Self {
        Tarjan {
            index: vec![NONE; n],
            low: vec![0; n],
            on_stack: vec![false; n],
            member: vec![false; n],
            mark: vec![false; n],
        }
    }

    /// The components of the subgraph induced by `nodes`, through the edges whose label
    /// `edge_ok` accepts; each component sorted.
    fn components<S, L>(
        &mut self,
        g: &Graph<S, L>,
        nodes: &[u32],
        edge_ok: impl Fn(u32) -> bool,
    ) -> Vec<Vec<u32>> {
        for &v in nodes {
            self.member[v as usize] = true;
        }
        let mut stack: Vec<u32> = Vec::new();
        let mut out = Vec::new();
        let mut next = 0u32;
        let mut call: Vec<(u32, usize)> = Vec::new();
        for &root in nodes {
            if self.index[root as usize] != NONE {
                continue;
            }
            self.index[root as usize] = next;
            self.low[root as usize] = next;
            next += 1;
            stack.push(root);
            self.on_stack[root as usize] = true;
            call.push((root, 0));
            while let Some(&(v, ei)) = call.last() {
                let vu = v as usize;
                let es = &g.edges[vu];
                if ei < es.len() {
                    call.last_mut().expect("non-empty").1 += 1;
                    let (l, w) = es[ei];
                    let wu = w as usize;
                    if !self.member[wu] || !edge_ok(l) {
                        continue;
                    }
                    if self.index[wu] == NONE {
                        self.index[wu] = next;
                        self.low[wu] = next;
                        next += 1;
                        stack.push(w);
                        self.on_stack[wu] = true;
                        call.push((w, 0));
                    } else if self.on_stack[wu] {
                        self.low[vu] = self.low[vu].min(self.index[wu]);
                    }
                } else {
                    call.pop();
                    let lv = self.low[vu];
                    if let Some(&(u, _)) = call.last() {
                        let lu = &mut self.low[u as usize];
                        *lu = (*lu).min(lv);
                    }
                    if lv == self.index[vu] {
                        let mut comp = Vec::new();
                        loop {
                            let w = stack.pop().expect("non-empty");
                            self.on_stack[w as usize] = false;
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
        for &v in nodes {
            self.member[v as usize] = false;
            self.index[v as usize] = NONE;
        }
        out
    }
}

/// Shortest cycle from `start` back to itself inside the SCC (BFS): (label id, state
/// reached) per step; empty when there is none.
pub fn shortest_cycle<S, L>(g: &Graph<S, L>, start: u32, inside: &HashSet<u32>) -> Vec<(u32, u32)> {
    let mut prev: HashMap<u32, (u32, u32)> = HashMap::new();
    let mut queue = VecDeque::new();
    for &(l, w) in &g.edges[start as usize] {
        if w == start {
            return vec![(l, w)];
        }
        if inside.contains(&w) && !prev.contains_key(&w) {
            prev.insert(w, (start, l));
            queue.push_back(w);
        }
    }
    while let Some(v) = queue.pop_front() {
        for &(l, w) in &g.edges[v as usize] {
            if w == start {
                let mut rev = vec![(l, w)];
                let mut cur = v;
                while cur != start {
                    let (p, pl) = prev[&cur];
                    rev.push((pl, cur));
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

/// A way back from `start` to itself inside `comp` that takes every fairness class the
/// component takes inside, so that repeating it is a fair run: (label id, state reached)
/// per step; empty when there is none.
pub fn covering_cycle<S, L>(g: &Graph<S, L>, start: u32, comp: &HashSet<u32>) -> Vec<(u32, u32)> {
    let mut need: HashSet<u32> = HashSet::new();
    for &u in comp {
        for &(l, w) in &g.edges[u as usize] {
            if let (true, Some(c)) = (comp.contains(&w), g.class[l as usize]) {
                need.insert(c);
            }
        }
    }
    let mut path: Vec<(u32, u32)> = Vec::new();
    let mut cur = start;
    let mut done: HashSet<u32> = HashSet::new();
    loop {
        let missing: HashSet<u32> = need.difference(&done).copied().collect();
        let hit = |l: u32, w: u32| {
            if missing.is_empty() {
                w == start
            } else {
                g.class[l as usize].is_some_and(|c| missing.contains(&c))
            }
        };
        let mut prev: HashMap<u32, (u32, u32)> = HashMap::new();
        let mut queue = VecDeque::from([cur]);
        let mut seen = HashSet::from([cur]);
        let mut step: Option<(u32, u32, u32)> = None;
        'bfs: while let Some(u) = queue.pop_front() {
            for &(l, w) in &g.edges[u as usize] {
                if !comp.contains(&w) {
                    continue;
                }
                if hit(l, w) {
                    step = Some((u, l, w));
                    break 'bfs;
                }
                if seen.insert(w) {
                    prev.insert(w, (u, l));
                    queue.push_back(w);
                }
            }
        }
        let Some((u, l, w)) = step else {
            break;
        };
        let mut seg = vec![(l, w)];
        let mut x = u;
        while x != cur {
            let (p, pl) = prev[&x];
            seg.push((pl, x));
            x = p;
        }
        seg.reverse();
        for &(l, _) in &seg {
            if let Some(c) = g.class[l as usize] {
                done.insert(c);
            }
        }
        path.extend(seg);
        cur = w;
        if missing.is_empty() {
            break;
        }
    }
    path
}

/// The components of the graph of fair steps, and which of them are bottom ones: no fair
/// step leaves them, and none of their states lost a successor at the state budget.
pub struct Bottoms {
    /// Component of each state.
    pub comp: Vec<u32>,
    /// Per component: whether it is a bottom one.
    pub bottom: Vec<bool>,
}

impl Bottoms {
    /// Whether runs can end in state `s`'s component.
    pub fn ends_in(&self, s: u32) -> bool {
        self.bottom[self.comp[s as usize] as usize]
    }
}

pub fn bottom_components<S, L>(g: &Graph<S, L>) -> Bottoms {
    let n = g.states.len();
    let all: Vec<u32> = (0..n as u32).collect();
    let mut t = Tarjan::new(n);
    let comps = t.components(g, &all, |l| g.fair[l as usize]);
    let mut comp = vec![NONE; n];
    for (k, c) in comps.iter().enumerate() {
        for &v in c {
            comp[v as usize] = k as u32;
        }
    }
    let mut bottom = vec![true; comps.len()];
    for (v, edges) in g.edges.iter().enumerate() {
        let c = comp[v] as usize;
        if g.truncated[v] {
            bottom[c] = false;
        }
        for &(l, w) in edges {
            if g.fair[l as usize] && comp[w as usize] as usize != c {
                bottom[c] = false;
            }
        }
    }
    Bottoms { comp, bottom }
}

/// Fair steps from `start` back to it, staying in its component of `b`: (label id, state
/// reached) per step, ending with `start`; empty when no fair step is left there.
pub fn fair_cycle_in<S, L>(g: &Graph<S, L>, b: &Bottoms, start: u32) -> Vec<(u32, u32)> {
    let c = b.comp[start as usize];
    let mut prev: HashMap<u32, (u32, u32)> = HashMap::new();
    let mut queue = VecDeque::from([start]);
    while let Some(v) = queue.pop_front() {
        for &(l, w) in &g.edges[v as usize] {
            if !g.fair[l as usize] || b.comp[w as usize] != c {
                continue;
            }
            if w == start {
                let mut rev = vec![(l, start)];
                let mut at = v;
                while at != start {
                    let (p, pl) = prev[&at];
                    rev.push((pl, at));
                    at = p;
                }
                rev.reverse();
                return rev;
            }
            if let std::collections::hash_map::Entry::Vacant(e) = prev.entry(w) {
                e.insert((v, l));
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
            class: Vec::new(),
            truncated: vec![false; n],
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
                    g.class.push(fair.then_some(g.labels.len() as u32 - 1));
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

    #[test]
    fn a_shared_class_is_one_obligation() {
        // 0 <-> 1 by fair "a"; 1 also enables fair "exit" to 2. With "a" and "exit" in
        // one class, taking "a" inside the cycle discharges the class: a violation.
        let mut g = graph(
            3,
            &[(0, "a", true, 1), (1, "a2", true, 0), (1, "exit", true, 2)],
        );
        assert!(fair_component(&g, |s| s.crashes < 2).is_none());
        g.class = vec![Some(7), Some(7), Some(7)];
        assert_eq!(fair_component(&g, |s| s.crashes < 2), Some(vec![0, 1]));
    }

    #[test]
    fn a_component_cut_at_the_budget_is_not_a_bottom_one() {
        // 0 -> 1 (fair), 1 has no fair step left: bottom. Once 1 lost a successor at the
        // budget, nothing is known about where runs end there.
        let mut g = graph(2, &[(0, "a", true, 1), (1, "env", false, 0)]);
        let b = bottom_components(&g);
        assert!(!b.ends_in(0));
        assert!(b.ends_in(1));
        g.truncated[1] = true;
        assert!(!bottom_components(&g).ends_in(1));
    }
}
