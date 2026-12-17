//! Explicit-state breadth-first exploration with canonical state hashing and
//! predecessor links (FR-05). States are stored in BFS discovery order, so the first
//! violating state index always yields a shortest counterexample.
//!
//! The explorer is generic over a transition system (`System`): the catalogue's model
//! (`Catalog`) is one, each sketch is another. All of them share the state budget (a graph
//! cut at the budget is incomplete, never a counterexample by itself), the stop at a
//! safety violation, and the analyses of `liveness`.

use crate::model::{State, successors_of};
use crate::protocol::Protocol;
use crate::spec::Problem;
use serde::Serialize;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hash, Hasher};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TraceStep {
    pub action: String,
    pub state: String,
}

/// One step out of a state: its label, whether it is under strong fairness, the state
/// it leads to.
pub struct Step<S, L> {
    pub label: L,
    pub fair: bool,
    pub next: S,
}

/// A transition system the explorer can walk.
pub trait System {
    type State: Clone + Eq + Hash;
    type Label: Clone + Eq + Hash;

    fn initial(&self) -> Self::State;

    /// Appends the steps out of `s` to `out`, in a fixed order: the order fixes the
    /// exploration's, so the counterexamples are reproducible.
    fn successors(&self, s: &Self::State, out: &mut Vec<Step<Self::State, Self::Label>>);

    /// The fairness class of a fair label. Labels of one class share one obligation: if
    /// the class is enabled infinitely often, one of its labels is taken infinitely
    /// often. `None` (the default) makes each fair label its own class.
    fn class(&self, _label: &Self::Label) -> Option<u32> {
        None
    }
}

/// The catalogue's model: a problem, a protocol, and optionally only some operations
/// taking steps.
pub struct Catalog<'a> {
    pub p: &'a Problem,
    pub proto: &'a Protocol,
    pub active: Option<&'a [bool]>,
}

impl System for Catalog<'_> {
    type State = State;
    type Label = String;

    fn initial(&self) -> State {
        State::initial(self.p)
    }

    fn successors(&self, s: &State, out: &mut Vec<Step<State, String>>) {
        out.extend(
            successors_of(self.p, self.proto, s, self.active)
                .into_iter()
                .map(|t| Step {
                    label: t.label,
                    fair: t.fair,
                    next: t.next,
                }),
        );
    }
}

/// A fairness class that no `System::class` returns: fair labels without a shared class
/// get `OWN_CLASS + label id`.
const OWN_CLASS: u32 = 1 << 24;

pub struct Graph<S = State, L = String> {
    pub states: Vec<S>,
    /// (predecessor index, label id) for every non-initial state.
    pub parent: Vec<Option<(u32, u32)>>,
    /// Outgoing edges per state: (label id, target index).
    pub edges: Vec<Vec<(u32, u32)>>,
    pub labels: Vec<L>,
    pub fair: Vec<bool>,
    /// Fairness class per label (`None` for an unfair label).
    pub class: Vec<Option<u32>>,
    /// Per state: a successor was dropped at the state budget.
    pub truncated: Vec<bool>,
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
    explore_system(&Catalog { p, proto, active }, max_states, stop)
}

/// Breadth-first exploration of any system, until exhaustion, the state budget, or the
/// first state satisfying `stop`.
pub fn explore_system<M: System>(
    m: &M,
    max_states: usize,
    stop: &dyn Fn(&M::State) -> bool,
) -> Graph<M::State, M::Label> {
    let init = m.initial();
    let init_stops = stop(&init);
    let mut index: HashMap<M::State, u32, BuildHasherDefault<Fx>> = HashMap::default();
    let mut g = Graph {
        states: vec![init.clone()],
        parent: vec![None],
        edges: Vec::new(),
        labels: Vec::new(),
        fair: Vec::new(),
        class: Vec::new(),
        truncated: Vec::new(),
        complete: !init_stops,
        stopped_at_violation: init_stops,
        transitions: 0,
    };
    if init_stops {
        g.edges.push(Vec::new());
        g.truncated.push(false);
        return g;
    }
    index.insert(init, 0);
    let mut label_ix: HashMap<M::Label, u32, BuildHasherDefault<Fx>> = HashMap::default();
    let mut buf = Vec::new();

    let mut head = 0usize;
    while head < g.states.len() {
        buf.clear();
        m.successors(&g.states[head], &mut buf);
        let mut es = Vec::with_capacity(buf.len());
        let mut cut = false;
        for tr in buf.drain(..) {
            let lid = match label_ix.get(&tr.label) {
                Some(&l) => {
                    debug_assert_eq!(
                        g.fair[l as usize], tr.fair,
                        "a label is fair in one step and unfair in another"
                    );
                    l
                }
                None => {
                    let l = g.labels.len() as u32;
                    let class = tr.fair.then(|| m.class(&tr.label).unwrap_or(OWN_CLASS + l));
                    label_ix.insert(tr.label.clone(), l);
                    g.labels.push(tr.label);
                    g.fair.push(tr.fair);
                    g.class.push(class);
                    l
                }
            };
            let target = match index.get(&tr.next) {
                Some(&i) => i,
                None => {
                    if g.states.len() >= max_states {
                        g.complete = false;
                        cut = true;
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
                        g.truncated.push(cut);
                        while g.edges.len() < g.states.len() {
                            g.edges.push(Vec::new());
                            g.truncated.push(false);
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
        g.truncated.push(cut);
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

/// A multiply-rotate hasher (the one rustc uses) for the state index: states are hashed
/// once each, where the default hasher's resistance to collisions is not needed. Only
/// lookups use it, so it changes no result.
#[derive(Default, Clone, Copy)]
pub struct Fx(u64);

impl Fx {
    fn add(&mut self, w: u64) {
        self.0 = (self.0.rotate_left(5) ^ w).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

impl Hasher for Fx {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut w = [0u8; 8];
            w[..chunk.len()].copy_from_slice(chunk);
            self.add(u64::from_le_bytes(w));
        }
    }

    fn write_u8(&mut self, i: u8) {
        self.add(i as u64);
    }

    fn write_u16(&mut self, i: u16) {
        self.add(i as u64);
    }

    fn write_u32(&mut self, i: u32) {
        self.add(i as u64);
    }

    fn write_u64(&mut self, i: u64) {
        self.add(i);
    }

    fn write_usize(&mut self, i: usize) {
        self.add(i as u64);
    }
}

impl<S, L> Graph<S, L> {
    /// The steps of the shortest path (BFS tree) from the initial state to state `i`:
    /// (label id, state reached), the initial state excluded.
    pub fn path_to(&self, i: u32) -> Vec<(u32, u32)> {
        let mut rev = Vec::new();
        let mut cur = i;
        while let Some((prev, lid)) = self.parent[cur as usize] {
            rev.push((lid, cur));
            cur = prev;
        }
        rev.reverse();
        rev
    }
}

impl<S: Hash, L: Hash> Graph<S, L> {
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
}

impl Graph {
    /// Shortest path (BFS tree) from the initial state to state `i`.
    pub fn trace_to(&self, i: u32) -> Vec<TraceStep> {
        let mut out = vec![TraceStep {
            action: "initial state".into(),
            state: self.states[0].describe(),
        }];
        out.extend(self.path_to(i).into_iter().map(|(l, s)| TraceStep {
            action: self.labels[l as usize].clone(),
            state: self.states[s as usize].describe(),
        }));
        out
    }
}
