//! Explicit-state breadth-first exploration with canonical state hashing and
//! predecessor links (FR-05). States are stored in BFS discovery order, so the first
//! violating state index always yields a shortest counterexample.

use crate::model::{State, successors_of};
use crate::protocol::Protocol;
use crate::spec::Problem;
use serde::Serialize;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TraceStep {
    pub action: String,
    pub state: String,
}

pub struct Graph {
    pub states: Vec<State>,
    /// (predecessor index, label id) for every non-initial state.
    pub parent: Vec<Option<(u32, u32)>>,
    /// Outgoing edges per state: (label id, target index).
    pub edges: Vec<Vec<(u32, u32)>>,
    pub labels: Vec<String>,
    pub fair: Vec<bool>,
    /// True when every reachable state was explored within the budget.
    pub complete: bool,
    /// True when exploration stopped early because a stop predicate (a safety
    /// violation) was reached. The graph is then a BFS prefix, not the full model.
    pub stopped_at_violation: bool,
    pub transitions: usize,
}

pub fn explore(p: &Problem, proto: &Protocol, max_states: usize) -> Graph {
    explore_until(p, proto, max_states, &|_| false)
}

/// Explores until exhaustion, the state budget, or the first state satisfying `stop`
/// (which is kept, so the shortest trace to it is available).
pub fn explore_until(
    p: &Problem,
    proto: &Protocol,
    max_states: usize,
    stop: &dyn Fn(&State) -> bool,
) -> Graph {
    explore_scoped(p, proto, max_states, stop, None)
}

/// `explore_until` with only the operations in `active` taking steps.
pub fn explore_scoped(
    p: &Problem,
    proto: &Protocol,
    max_states: usize,
    stop: &dyn Fn(&State) -> bool,
    active: Option<&[bool]>,
) -> Graph {
    let init = State::initial(p);
    let init_stops = stop(&init);
    let mut index: HashMap<State, u32> = HashMap::new();
    let mut g = Graph {
        states: vec![init.clone()],
        parent: vec![None],
        edges: Vec::new(),
        labels: Vec::new(),
        fair: Vec::new(),
        complete: !init_stops,
        stopped_at_violation: init_stops,
        transitions: 0,
    };
    if init_stops {
        g.edges.push(Vec::new());
        return g;
    }
    index.insert(init, 0);
    let mut label_ix: HashMap<String, u32> = HashMap::new();

    let mut head = 0usize;
    while head < g.states.len() {
        let succ = successors_of(p, proto, &g.states[head], active);
        let mut es = Vec::with_capacity(succ.len());
        for tr in succ {
            let lid = match label_ix.get(&tr.label) {
                Some(&l) => l,
                None => {
                    let l = g.labels.len() as u32;
                    label_ix.insert(tr.label.clone(), l);
                    g.labels.push(tr.label);
                    g.fair.push(tr.fair);
                    l
                }
            };
            let target = match index.get(&tr.next) {
                Some(&i) => i,
                None => {
                    if g.states.len() >= max_states {
                        g.complete = false;
                        continue;
                    }
                    let i = g.states.len() as u32;
                    let halt = stop(&tr.next);
                    index.insert(tr.next.clone(), i);
                    g.states.push(tr.next);
                    g.parent.push(Some((head as u32, lid)));
                    if halt {
                        es.push((lid, i));
                        g.transitions += 1;
                        g.edges.push(es);
                        while g.edges.len() < g.states.len() {
                            g.edges.push(Vec::new());
                        }
                        g.complete = false;
                        g.stopped_at_violation = true;
                        return g;
                    }
                    i
                }
            };
            es.push((lid, target));
            g.transitions += 1;
        }
        g.edges.push(es);
        head += 1;
    }
    g
}

/// FNV-1a: stable across platforms and toolchains, unlike the std default hasher.
pub struct Fnv(u64);

impl Default for Fnv {
    fn default() -> Self {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
}

impl Hasher for Fnv {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 ^= *b as u64;
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

impl Graph {
    /// Fingerprint of the reachable labelled transition system in BFS order.
    pub fn fingerprint(&self) -> u64 {
        let mut h = Fnv::default();
        self.states.len().hash(&mut h);
        self.complete.hash(&mut h);
        for (s, es) in self.states.iter().zip(&self.edges) {
            s.hash(&mut h);
            es.len().hash(&mut h);
            for &(l, t) in es {
                self.labels[l as usize].hash(&mut h);
                self.fair[l as usize].hash(&mut h);
                t.hash(&mut h);
            }
        }
        h.finish()
    }

    /// Shortest path (BFS tree) from the initial state to state `i`.
    pub fn trace_to(&self, i: u32) -> Vec<TraceStep> {
        let mut rev = Vec::new();
        let mut cur = i;
        while let Some((prev, lid)) = self.parent[cur as usize] {
            rev.push(TraceStep {
                action: self.labels[lid as usize].clone(),
                state: self.states[cur as usize].describe(),
            });
            cur = prev;
        }
        rev.push(TraceStep {
            action: "initial state".into(),
            state: self.states[0].describe(),
        });
        rev.reverse();
        rev
    }
}
