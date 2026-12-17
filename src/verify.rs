//! Verification of one candidate protocol against a problem (FR-05), with
//! admissibility checks on authority and capabilities.

use crate::exceptions::Behavior;
use crate::explore::{Fnv, Graph, TraceStep, explore, explore_scoped, explore_until};
use crate::hypotheses::Hypothesis;
use crate::liveness::find_fair_lasso;
use crate::model::{State, op_name};
use crate::protocol::{Dedup, Protocol, Step, Worker};
use crate::spec::{Capability, Problem, Tri};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Verdict {
    /// Relevant finite model explored and property checked (model scope only).
    Verified,
    /// Reproducible counterexample or unsatisfied hard constraint.
    Rejected,
    /// Holds under additional assumptions not yet established (e.g. unknown capability).
    Conditional,
    /// Budget reached, unsupported check or insufficient information.
    Inconclusive,
    /// Holds in the model, but the model excludes traces the system may take and that
    /// Keel cannot represent: a hypothesis it does not model is not asserted, or the
    /// design has a mechanism outside its vocabulary.
    Unknown,
    /// Property-level only: not checked because screening stopped at an earlier
    /// safety violation that already rejects the candidate.
    NotEvaluated,
}

impl Verdict {
    pub fn label(self) -> &'static str {
        match self {
            Verdict::Verified => "VERIFIED (model scope)",
            Verdict::Rejected => "REJECTED",
            Verdict::Conditional => "CONDITIONAL",
            Verdict::Inconclusive => "INCONCLUSIVE",
            Verdict::Unknown => "UNKNOWN",
            Verdict::NotEvaluated => "not evaluated",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PropId {
    #[serde(rename = "INV-01")]
    Inv01,
    #[serde(rename = "INV-02")]
    Inv02,
    #[serde(rename = "INV-03")]
    Inv03,
    #[serde(rename = "INV-04")]
    Inv04,
    #[serde(rename = "INV-05")]
    Inv05,
    #[serde(rename = "INV-06")]
    Inv06,
    #[serde(rename = "INV-07")]
    Inv07,
    #[serde(rename = "INV-08")]
    Inv08,
    #[serde(rename = "INV-09")]
    Inv09,
    #[serde(rename = "INV-10")]
    Inv10,
    #[serde(rename = "INV-11")]
    Inv11,
    #[serde(rename = "INV-12")]
    Inv12,
    #[serde(rename = "INV-13")]
    Inv13,
    #[serde(rename = "INV-14")]
    Inv14,
    #[serde(rename = "LIV-01")]
    Liv01,
    #[serde(rename = "LIV-02")]
    Liv02,
    #[serde(rename = "LIV-03")]
    Liv03,
    #[serde(rename = "LIV-04")]
    Liv04,
    #[serde(rename = "LIV-05")]
    Liv05,
}

impl PropId {
    pub const ALL: [PropId; 19] = [
        PropId::Inv01,
        PropId::Inv02,
        PropId::Inv03,
        PropId::Inv04,
        PropId::Inv05,
        PropId::Inv06,
        PropId::Inv07,
        PropId::Inv08,
        PropId::Inv09,
        PropId::Inv10,
        PropId::Inv11,
        PropId::Inv12,
        PropId::Inv13,
        PropId::Inv14,
        PropId::Liv01,
        PropId::Liv02,
        PropId::Liv03,
        PropId::Liv04,
        PropId::Liv05,
    ];

    pub fn code(self) -> &'static str {
        match self {
            PropId::Inv01 => "INV-01",
            PropId::Inv02 => "INV-02",
            PropId::Inv03 => "INV-03",
            PropId::Inv04 => "INV-04",
            PropId::Inv05 => "INV-05",
            PropId::Inv06 => "INV-06",
            PropId::Inv07 => "INV-07",
            PropId::Inv08 => "INV-08",
            PropId::Inv09 => "INV-09",
            PropId::Inv10 => "INV-10",
            PropId::Inv11 => "INV-11",
            PropId::Inv12 => "INV-12",
            PropId::Inv13 => "INV-13",
            PropId::Inv14 => "INV-14",
            PropId::Liv01 => "LIV-01",
            PropId::Liv02 => "LIV-02",
            PropId::Liv03 => "LIV-03",
            PropId::Liv04 => "LIV-04",
            PropId::Liv05 => "LIV-05",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            PropId::Inv01 => "No event for an unauthorized decision",
            PropId::Inv02 => "No database effect for an unauthorized decision",
            PropId::Inv03 => "Recoverable publication gap",
            PropId::Inv04 => "At-most-once consumer business effect",
            PropId::Inv05 => "Database-first visibility",
            PropId::Inv06 => "Recoverable materialization gap",
            PropId::Inv07 => "Decisions are irrevocable",
            PropId::Inv08 => "Domain capacity respected (per aggregate)",
            PropId::Inv09 => "Per-aggregate publication order",
            PropId::Inv10 => "Per-aggregate delivery order (every physical copy)",
            PropId::Inv11 => "At most one authoritative record per decision",
            PropId::Inv12 => "No rejection reported for a recorded decision",
            PropId::Inv13 => "Database effect applied at most once per decision",
            PropId::Inv14 => "A confirmed message stays held by the broker until consumed",
            PropId::Liv01 => "Eventual visible publication",
            PropId::Liv02 => "Eventual database materialization",
            PropId::Liv03 => "Eventual consumer business effect",
            PropId::Liv04 => "Per-aggregate convergence (newest event applied last)",
            PropId::Liv05 => "Staged events are eventually resolved",
        }
    }
    pub fn formula(self) -> &'static str {
        match self {
            PropId::Inv01 => "G(P(e) -> A(e))",
            PropId::Inv02 => "G(D(e) -> A(e))",
            PropId::Inv03 => "G((A(e) and not P(e)) -> R(e))",
            PropId::Inv04 => "G(N(e) <= 1)",
            PropId::Inv05 => "G(P(e) -> D(e))",
            PropId::Inv06 => "G((A(e) and not D(e)) -> R_D(e))",
            PropId::Inv07 => "G(not (A(e) and Abort(e)))",
            PropId::Inv08 => "G(for each aggregate k: sum of authorized quantities on k <= stock)",
            PropId::Inv09 => "G((key(e) = key(f) and A(e) before A(f) and P(f)) -> P(e))",
            PropId::Inv11 => "G(records(e) <= 1)",
            PropId::Inv12 => "G(Rejected(e) -> not A(e))",
            PropId::Inv13 => "G(db_applied(e) <= 1)",
            PropId::Inv14 => "G(P(e) -> held(e) W consumed(e))",
            PropId::Inv10 => {
                "G((key(e) = key(f) and A(e) before A(f) and copy(e) published after P(f)) -> copy discarded by dedup)"
            }
            PropId::Liv01 => "G(A(e) -> F P(e))",
            PropId::Liv02 => "G(A(e) -> F D(e))",
            PropId::Liv03 => "G(A(e) -> F N(e) >= 1)",
            PropId::Liv04 => "G(newest_k(e) -> F last_applied_k = e)",
            PropId::Liv05 => "G(staged(e) -> F not staged(e))",
        }
    }
    /// Where the property comes from: the v0.1 specification or a proposed v0.2 addition.
    pub fn origin(self) -> &'static str {
        match self {
            PropId::Inv06 | PropId::Inv07 | PropId::Inv08 | PropId::Liv03 => "proposed v0.2",
            PropId::Liv04 => "proposed v0.2 (FR-01 ordering, convergence)",
            PropId::Liv05 => "proposed v0.2 (non-circular validation: orphaned intents)",
            PropId::Inv09 => "proposed v0.2 (FR-01 ordering)",
            PropId::Inv10 => "proposed v0.2 (FR-01 ordering, physical deliveries)",
            PropId::Inv11 | PropId::Inv12 => "proposed v0.2 (append deduplication window)",
            PropId::Inv13 => "proposed v0.3 (replayed commits and projections)",
            PropId::Inv14 => "proposed v0.4 (from Brighter: transient messages by default)",
            _ => "spec v0.1",
        }
    }
    pub fn is_liveness(self) -> bool {
        matches!(
            self,
            PropId::Liv01 | PropId::Liv02 | PropId::Liv03 | PropId::Liv04 | PropId::Liv05
        )
    }

    /// Safety: a description of the first violation in `s`, if any.
    fn violation(self, p: &Problem, s: &State) -> Option<String> {
        if self == PropId::Inv08 {
            for k in 0..=2u8 {
                let total = s.authorized_total(p, k);
                if total > p.domain.stock as u16 {
                    let on = if p.domain.keys.is_empty() {
                        String::new()
                    } else {
                        format!(" on aggregate {k}")
                    };
                    return Some(format!(
                        "authorized {total} units{on} but only {} exist",
                        p.domain.stock
                    ));
                }
            }
            return None;
        }
        if self == PropId::Inv09 {
            for (f, df) in s.durable.iter().enumerate() {
                if df.p() && s.earlier_unpublished(p, f) {
                    let e = s
                        .durable
                        .iter()
                        .enumerate()
                        .find(|(e, d)| {
                            *e != f
                                && p.domain.key(*e) == p.domain.key(f)
                                && d.seq > 0
                                && d.seq < df.seq
                                && !d.p()
                        })
                        .map(|(e, _)| op_name(e))
                        .unwrap_or_default();
                    return Some(format!(
                        "{} visible before {e}, which was authorized first on the same aggregate",
                        op_name(f)
                    ));
                }
            }
            return None;
        }
        for (e, d) in s.durable.iter().enumerate() {
            let bad = match self {
                PropId::Inv01 => {
                    (d.p() && !d.a()).then_some("event visible without authorization (ghost event)")
                }
                PropId::Inv02 => {
                    (d.d() && !d.a()).then_some("database effect without authorization")
                }
                PropId::Inv03 => (d.a() && !d.p() && !d.recoverable_publication()).then_some(
                    "authorized, unpublished and nothing durable left to publish from (lost event)",
                ),
                PropId::Inv04 => {
                    (d.effects > 1).then_some("consumer applied the business effect more than once")
                }
                PropId::Inv05 => {
                    (d.p() && !d.d()).then_some("event visible before the database effect")
                }
                PropId::Inv06 => (d.a() && !d.d() && !d.recoverable_materialization()).then_some(
                    "authorized, not materialized and nothing durable left to project from",
                ),
                PropId::Inv07 => {
                    (d.authorized && d.aborted).then_some("operation both authorized and aborted")
                }
                PropId::Inv11 => d.dup_entry.then_some(
                    "the decision log holds a second record of the same decision (a retry outside the deduplication window)",
                ),
                PropId::Inv12 => (d.authorized
                    && s.volatile[e].status == crate::model::HandlerStatus::Rejected)
                    .then_some("the client was told the operation was rejected, but its decision is recorded"),
                PropId::Inv13 => (d.db_applied > 1).then_some(
                    "the decision's database transaction or projection was applied twice (a double effect, such as a double debit)",
                ),
                // Keel has no trace in which the broker drops a copy it confirmed: the
                // property holds in every model, and its verdict comes from its premise,
                // broker_keeps_accepted, which is not modeled. Without it, INV-14 is
                // UNKNOWN; contradicted by the sources, UNKNOWN on a contradicted premise.
                PropId::Inv14 => None,
                PropId::Inv10 => d.stale_delivery.then_some(
                    "a copy was published after a later event of the same aggregate and will be applied out of order",
                ),
                _ => None,
            };
            if let Some(msg) = bad {
                return Some(format!("{}: {msg}", op_name(e)));
            }
        }
        None
    }

    /// The liveness obligation of operation `e` is outstanding in `s`.
    fn pending(self, p: &Problem, s: &State, e: usize) -> bool {
        let d = &s.durable[e];
        match self {
            PropId::Liv04 => {
                let newest = d.a()
                    && d.seq > 0
                    && !s.durable.iter().enumerate().any(|(f, x)| {
                        f != e && p.domain.key(f) == p.domain.key(e) && x.seq > d.seq
                    });
                newest && !d.last_applied
            }
            PropId::Liv05 => d.staged,
            PropId::Liv01 => d.a() && !d.p(),
            PropId::Liv02 => d.a() && !d.d(),
            PropId::Liv03 => d.a() && d.effects == 0,
            _ => false,
        }
    }
}

pub fn properties_for(p: &Problem) -> Vec<PropId> {
    let r = &p.requirements;
    let mut v = vec![PropId::Inv01, PropId::Inv02, PropId::Inv03];
    if r.at_most_once_effect {
        v.push(PropId::Inv04);
    }
    if r.db_first_visibility {
        v.push(PropId::Inv05);
    }
    if r.eventual_materialization {
        v.push(PropId::Inv06);
    }
    v.push(PropId::Inv07);
    v.push(PropId::Inv08);
    v.push(PropId::Inv13);
    if p.append_window() {
        v.push(PropId::Inv11);
    }
    // A late append retry, or a replayed commit whose check now fails, can tell the
    // client "rejected" for a decision already recorded.
    if p.append_window() || !p.assumes(Hypothesis::CommitReplayIsNoop) {
        v.push(PropId::Inv12);
    }
    if r.per_key_order {
        v.push(PropId::Inv09);
        v.push(PropId::Inv10);
    }
    if r.eventual_publication {
        v.push(PropId::Liv01);
    }
    if r.eventual_materialization {
        v.push(PropId::Liv02);
    }
    if r.eventual_consumer_effect {
        v.push(PropId::Liv03);
    }
    if r.per_key_convergence {
        v.push(PropId::Liv04);
    }
    if r.broker_holds_confirmed {
        v.push(PropId::Inv14);
    }
    // Every staged (invisible) event is released or discarded eventually; otherwise it
    // is redelivered or retained forever. Only designs that STAGE can violate it.
    v.push(PropId::Liv05);
    v
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Counterexample {
    Safety {
        violation: String,
        trace: Vec<TraceStep>,
    },
    Liveness {
        op: String,
        prefix: Vec<TraceStep>,
        cycle: Vec<TraceStep>,
        stutters: bool,
        /// Found with documented exceptions applied: the excepted behaviors that stay
        /// possible along the cycle, so that in the real system the situation lasts only
        /// until one of them happens (`exceptions.rs`). Empty otherwise.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        until: Vec<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PropertyResult {
    pub id: PropId,
    pub title: String,
    pub formula: String,
    pub origin: String,
    pub verdict: Verdict,
    pub detail: String,
    pub counterexample: Option<Counterexample>,
    /// For a VERIFIED property: what it holds under, beyond the model's bounds. The
    /// hypotheses the problem asserts that can affect it (`assumes.<name>`), the
    /// capabilities the design needs (`capability.<name>`) and the failures the problem
    /// turns off (`failures.<name>`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<String>,
    /// The documented exceptions applied to the property (`exceptions.rs`): the
    /// behaviors it was checked without, such as `relay_gives_up`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exceptions: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CapabilityFinding {
    pub capability: Capability,
    pub needed_for: String,
    pub declared: Tri,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Exploration {
    /// Total over the aggregate groups explored separately (one group when not split).
    pub states: usize,
    pub transitions: usize,
    pub complete: bool,
    pub stopped_at_violation: bool,
    pub max_states: usize,
    pub operations: usize,
    pub max_crashes: u8,
    /// Independent aggregate groups explored separately; 1 when explored as one model.
    #[serde(skip_serializing_if = "is_one")]
    pub groups: usize,
}

fn is_one(n: &usize) -> bool {
    *n == 1
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CandidateReport {
    pub protocol: Protocol,
    pub signature: String,
    pub verdict: Verdict,
    pub reasons: Vec<String>,
    pub capabilities: Vec<CapabilityFinding>,
    pub exploration: Exploration,
    pub properties: Vec<PropertyResult>,
    /// What the verified properties hold under (the union of their `depends_on`), and
    /// last the model's bounds.
    pub depends_on: Vec<String>,
    pub assumptions: Vec<String>,
    /// Which facts of the design and the problem cite evidence, and which claims about
    /// the system none supports. Absent when neither cites any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence: Option<crate::evidence::EvidenceSummary>,
}

/// Aggregate groups for this design: none when a relay can mark another aggregate's row
/// (`relay_marks_only_sent_rows` not assumed), or a message can take another operation's
/// id (`message_ids_unique` not assumed), since operations then interact.
fn groups_for(p: &Problem, proto: &Protocol) -> Option<Vec<Vec<usize>>> {
    let crosses = !p.assumes(Hypothesis::RelayMarksOnlySentRows)
        && proto.has_worker(|w| matches!(w, Worker::OutboxRelay { .. }));
    let ids_collide =
        !p.assumes(Hypothesis::MessageIdsUnique) && Hypothesis::MessageIdsUnique.applies(p, proto);
    if crosses || ids_collide {
        None
    } else {
        aggregate_groups(p)
    }
}

/// The problem at one initial stock, when the stock ranges over several values.
fn at_stock(p: &Problem, stock: u8) -> Problem {
    let mut q = p.clone();
    q.domain.stock = stock;
    q.domain.stock_max = None;
    q
}

/// Names the stock in what a run found, so a counterexample says which regime it is in.
fn tag_stock(mut part: GroupResult, stock: u8) -> GroupResult {
    for x in &mut part.properties {
        if matches!(x.verdict, Verdict::Rejected | Verdict::Inconclusive) {
            x.detail = format!("with stock {stock}: {}", x.detail);
        }
    }
    part
}

/// A stock that ranges over several values: one exploration per value (and per group),
/// combined as the groups are. The runs of the model are the union of the runs from each
/// initial stock, so a property is violated exactly when it is violated from one of them.
/// `stop`, if given, ends the search at the first run that violates a safety property.
type StopAt<'a> = &'a dyn Fn(&Problem, &State) -> bool;

fn stock_parts(p: &Problem, proto: &Protocol, stop: Option<StopAt>) -> Vec<GroupResult> {
    let mut parts = Vec::new();
    for s in p.domain.stocks() {
        let q = at_stock(p, s);
        let groups = groups_for(&q, proto).unwrap_or_else(|| vec![Vec::new()]);
        for grp in &groups {
            let scope = (!grp.is_empty()).then(|| mask(&q, grp));
            let g = match stop {
                Some(f) => explore_scoped(
                    &q,
                    proto,
                    q.limits.max_states,
                    &|st| f(&q, st),
                    scope.as_deref(),
                ),
                None => {
                    explore_scoped(&q, proto, q.limits.max_states, &|_| false, scope.as_deref())
                }
            };
            let part = tag_stock(group_result(&q, &g), s);
            let stopped = part.stopped_at_violation;
            parts.push(part);
            if stopped && stop.is_some() {
                return parts;
            }
        }
    }
    parts
}

/// How many explorations a full verification of `p` runs.
fn stock_part_count(p: &Problem, proto: &Protocol) -> usize {
    p.domain
        .stocks()
        .into_iter()
        .map(|s| groups_for(&at_stock(p, s), proto).map_or(1, |g| g.len()))
        .sum()
}

pub fn verify(p: &Problem, proto: &Protocol) -> CandidateReport {
    // Properties with documented exceptions are checked again, each set of behaviors on
    // its own exploration without them; the others keep the first exploration's result.
    let mut sets: BTreeMap<BTreeSet<Behavior>, Vec<PropId>> = BTreeMap::new();
    for id in properties_for(p) {
        let set: BTreeSet<Behavior> = crate::exceptions::applied(p, proto, id)
            .iter()
            .filter_map(|x| x.behavior.loss())
            .collect();
        if !set.is_empty() {
            sets.entry(set).or_default().push(id);
        }
    }
    let base = verify_as_is(p, proto);
    if sets.is_empty() {
        return base;
    }
    let mut properties = base.properties;
    let mut exploration = base.exploration;
    for (set, ids) in sets {
        let mut q = p.clone();
        q.excepted = set.clone();
        let r = verify_as_is(&q, proto);
        exploration.states += r.exploration.states;
        exploration.transitions += r.exploration.transitions;
        exploration.complete &= r.exploration.complete;
        exploration.stopped_at_violation |= r.exploration.stopped_at_violation;
        for id in ids {
            let Some(mut x) = r.properties.iter().find(|x| x.id == id).cloned() else {
                continue;
            };
            x.exceptions = set.iter().map(|b| b.key().to_string()).collect();
            if let Some(cx) = x.counterexample.as_mut() {
                ended_by(&q, proto, id, cx);
            }
            if let Some(slot) = properties.iter_mut().find(|y| y.id == id) {
                *slot = x;
            }
        }
    }
    report(p, proto, properties, exploration)
}

/// A liveness counterexample found without the excepted behaviors (`q.excepted`): fills
/// `until` with those that stay possible in a state of the cycle (or the state the run
/// stops in), with what documents them. In the real system they end the situation: a row
/// stuck in a stopped batch stays stuck only until it expires. The trace is replayed on
/// the model to recover its states; a trace that does not replay (a stock explored on its
/// own) is left as it is. A safety violation needs no such note: the excepted model's
/// states are states of the real one.
fn ended_by(q: &Problem, proto: &Protocol, id: PropId, cx: &mut Counterexample) {
    let Counterexample::Liveness {
        prefix,
        cycle,
        stutters,
        until,
        ..
    } = cx
    else {
        return;
    };
    let mut state = State::initial(q);
    if prefix.first().is_none_or(|s| s.state != state.describe()) {
        return;
    }
    let mut path = Vec::new();
    for step in prefix.iter().skip(1).chain(cycle.iter()) {
        let Some(t) = crate::model::successors(q, proto, &state)
            .into_iter()
            .find(|t| t.label == step.action && t.next.describe() == step.state)
        else {
            return;
        };
        state = t.next;
        path.push(state.clone());
    }
    let looping: Vec<State> = if *stutters {
        path.last().cloned().into_iter().collect()
    } else {
        path.split_off(path.len().saturating_sub(cycle.len()))
    };
    for x in crate::exceptions::applied(q, proto, id) {
        let mut real = q.clone();
        let Some(b) = x.behavior.loss() else {
            continue;
        };
        real.excepted.remove(&b);
        let possible = looping.iter().any(|s| {
            let have: BTreeSet<String> = crate::model::successors(q, proto, s)
                .into_iter()
                .map(|t| t.label)
                .collect();
            crate::model::successors(&real, proto, s)
                .iter()
                .any(|t| !have.contains(&t.label))
        });
        if possible {
            until.push(crate::exceptions::until(x));
        }
    }
}

/// Verification with every behavior of the model, or without those `p.excepted` names.
fn verify_as_is(p: &Problem, proto: &Protocol) -> CandidateReport {
    if p.domain.stocks().len() > 1 {
        let parts = stock_parts(p, proto, None);
        return combine(p, proto, &parts, parts.len());
    }
    let Some(groups) = groups_for(p, proto) else {
        let g = explore(p, proto, p.limits.max_states);
        return verify_graph(p, proto, &g);
    };
    let parts: Vec<GroupResult> = groups
        .iter()
        .map(|grp| {
            let g = explore_scoped(
                p,
                proto,
                p.limits.max_states,
                &|_| false,
                Some(&mask(p, grp)),
            );
            group_result(p, &g)
        })
        .collect();
    combine(p, proto, &parts, groups.len())
}

/// Operations grouped by aggregate key, when there is more than one group.
///
/// Operations on different aggregates interact in the model only through the crash
/// budget: every transition of an operation reads and writes that operation's state and
/// the state of operations on the same aggregate, and every property is stated per
/// operation or per aggregate. A run of the whole model therefore projects onto a run of
/// each group (a crash that hits no running handler of the group is dropped, which only
/// leaves budget unused), and the projection of a fair run is fair because fairness is
/// per transition and every fair transition belongs to one operation. Conversely, a run
/// of one group, with the other operations idle, is a run of the whole model. Each
/// property is therefore violated in the whole model exactly when it is violated in some
/// group, and the groups are explored separately: the state count is their sum rather
/// than their product. `limits.explore_product` turns this off.
pub fn aggregate_groups(p: &Problem) -> Option<Vec<Vec<usize>>> {
    if p.limits.explore_product || p.domain.keys.is_empty() {
        return None;
    }
    let mut keys = p.domain.keys.clone();
    keys.sort_unstable();
    keys.dedup();
    if keys.len() < 2 {
        return None;
    }
    let n = p.domain.quantities.len();
    Some(
        keys.iter()
            .map(|&k| (0..n).filter(|&e| p.domain.key(e) == k).collect())
            .collect(),
    )
}

fn mask(p: &Problem, group: &[usize]) -> Vec<bool> {
    let mut m = vec![false; p.domain.quantities.len()];
    for &e in group {
        m[e] = true;
    }
    m
}

struct GroupResult {
    properties: Vec<PropertyResult>,
    states: usize,
    transitions: usize,
    complete: bool,
    stopped_at_violation: bool,
    fingerprint: Option<u64>,
}

fn group_result(p: &Problem, g: &Graph) -> GroupResult {
    GroupResult {
        properties: check_properties(p, g),
        states: g.states.len(),
        transitions: g.transitions,
        complete: g.complete,
        stopped_at_violation: g.stopped_at_violation,
        fingerprint: g.complete.then(|| g.fingerprint()),
    }
}

/// Per property: rejected if any group rejects it (the first such group's evidence),
/// otherwise inconclusive, then not evaluated, then verified.
fn combine(p: &Problem, proto: &Protocol, parts: &[GroupResult], groups: usize) -> CandidateReport {
    let rank = |v: Verdict| match v {
        Verdict::Rejected => 3,
        Verdict::Inconclusive => 2,
        Verdict::NotEvaluated => 1,
        _ => 0,
    };
    let mut properties = parts[0].properties.clone();
    for part in &parts[1..] {
        for (mine, theirs) in properties.iter_mut().zip(&part.properties) {
            if rank(theirs.verdict) > rank(mine.verdict) {
                *mine = theirs.clone();
            }
        }
    }
    let exploration = Exploration {
        states: parts.iter().map(|x| x.states).sum(),
        transitions: parts.iter().map(|x| x.transitions).sum(),
        complete: parts.len() == groups && parts.iter().all(|x| x.complete),
        stopped_at_violation: parts.iter().any(|x| x.stopped_at_violation),
        max_states: p.limits.max_states,
        operations: p.domain.quantities.len(),
        max_crashes: p.failures.max_crashes,
        groups,
    };
    report(p, proto, properties, exploration)
}

/// Screening verification for synthesis: exploration stops at the first violation of a
/// mandatory safety property (the candidate is rejected either way; its remaining
/// properties are reported as not evaluated). Returns the model fingerprint only for
/// fully explored models: equal fingerprints mean identical models.
pub fn verify_screening(p: &Problem, proto: &Protocol) -> (CandidateReport, Option<u64>) {
    let safety: Vec<PropId> = properties_for(p)
        .into_iter()
        .filter(|x| !x.is_liveness())
        .collect();
    if p.domain.stocks().len() > 1 {
        let violates =
            |q: &Problem, s: &State| safety.iter().any(|id| id.violation(q, s).is_some());
        let parts = stock_parts(p, proto, Some(&violates));
        let total = stock_part_count(p, proto);
        let fp = if parts.len() == total && parts.iter().all(|x| x.complete) {
            let mut h = Fnv::default();
            for x in &parts {
                x.fingerprint.hash(&mut h);
            }
            Some(h.finish())
        } else {
            None
        };
        return (combine(p, proto, &parts, total), fp);
    }
    let stop = |s: &State| safety.iter().any(|id| id.violation(p, s).is_some());
    let Some(groups) = groups_for(p, proto) else {
        let g = explore_until(p, proto, p.limits.max_states, &stop);
        let fp = g.complete.then(|| g.fingerprint());
        return (verify_graph(p, proto, &g), fp);
    };
    // Once one group violates a safety property the candidate is rejected, so the
    // remaining groups are not explored.
    let mut parts = Vec::new();
    for grp in &groups {
        let g = explore_scoped(p, proto, p.limits.max_states, &stop, Some(&mask(p, grp)));
        let part = group_result(p, &g);
        let stopped = part.stopped_at_violation;
        parts.push(part);
        if stopped {
            break;
        }
    }
    let fp = if parts.len() == groups.len() && parts.iter().all(|x| x.complete) {
        let mut h = Fnv::default();
        for x in &parts {
            x.fingerprint.hash(&mut h);
        }
        Some(h.finish())
    } else {
        None
    };
    (combine(p, proto, &parts, groups.len()), fp)
}

fn check_properties(p: &Problem, g: &Graph) -> Vec<PropertyResult> {
    properties_for(p)
        .into_iter()
        .map(|id| {
            if id.is_liveness() {
                check_liveness(p, g, id)
            } else {
                check_safety(p, g, id)
            }
        })
        .collect()
}

pub fn verify_graph(p: &Problem, proto: &Protocol, g: &Graph) -> CandidateReport {
    let exploration = Exploration {
        states: g.states.len(),
        transitions: g.transitions,
        complete: g.complete,
        stopped_at_violation: g.stopped_at_violation,
        max_states: p.limits.max_states,
        operations: p.domain.quantities.len(),
        max_crashes: p.failures.max_crashes,
        groups: 1,
    };
    report(p, proto, check_properties(p, g), exploration)
}

fn report(
    p: &Problem,
    proto: &Protocol,
    mut properties: Vec<PropertyResult>,
    exploration: Exploration,
) -> CandidateReport {
    honest(p, proto, &mut properties);
    let capabilities: Vec<CapabilityFinding> = proto
        .required_capabilities()
        .into_iter()
        .map(|(c, why)| CapabilityFinding {
            capability: c,
            needed_for: why,
            declared: p.capability(c),
        })
        .collect();

    let mut reasons = Vec::new();
    let mut verdict = Verdict::Verified;
    let mut demote = |v: Verdict, why: String, reasons: &mut Vec<String>| {
        let rank = |v: Verdict| match v {
            Verdict::Verified => 0,
            Verdict::Conditional => 1,
            Verdict::Inconclusive => 2,
            Verdict::Unknown => 3,
            Verdict::Rejected => 4,
            Verdict::NotEvaluated => 0,
        };
        if rank(v) > rank(verdict) {
            verdict = v;
        }
        reasons.push(why);
    };

    if !p.allowed_authorities.contains(&proto.authority) {
        demote(
            Verdict::Rejected,
            format!(
                "authority '{}' is not allowed by the problem",
                proto.authority.label()
            ),
            &mut reasons,
        );
    }
    for f in &capabilities {
        match f.declared {
            Tri::No => demote(
                Verdict::Rejected,
                format!(
                    "requires {} (for {}), declared unavailable",
                    f.capability.label(),
                    f.needed_for
                ),
                &mut reasons,
            ),
            Tri::Unknown => demote(
                Verdict::Conditional,
                format!(
                    "requires {} (for {}), availability unknown",
                    f.capability.label(),
                    f.needed_for
                ),
                &mut reasons,
            ),
            Tri::Yes => {}
        }
    }
    for r in &properties {
        match r.verdict {
            Verdict::Rejected => demote(
                Verdict::Rejected,
                format!("{} {} violated: {}", r.id.code(), r.title, r.detail),
                &mut reasons,
            ),
            Verdict::Inconclusive => demote(
                Verdict::Inconclusive,
                format!("{} {}: {}", r.id.code(), r.title, r.detail),
                &mut reasons,
            ),
            Verdict::Unknown => demote(
                Verdict::Unknown,
                format!("{} {} unknown: {}", r.id.code(), r.title, r.detail),
                &mut reasons,
            ),
            _ => {}
        }
    }

    let mut depends_on: Vec<String> = Vec::new();
    for r in properties.iter().filter(|r| r.verdict == Verdict::Verified) {
        for x in &r.depends_on {
            if !depends_on.contains(x) {
                depends_on.push(x.clone());
            }
        }
    }
    depends_on.sort();
    depends_on.push(bounds(p));

    CandidateReport {
        protocol: proto.clone(),
        signature: proto.signature(),
        verdict,
        reasons,
        capabilities,
        exploration,
        properties,
        depends_on,
        assumptions: assumptions(p, proto),
        evidence: None,
    }
}

/// Short reasons for a verdict, from the same sources as the verifier's: an authority
/// the problem forbids, broken properties, unavailable or unknown capabilities,
/// inconclusive properties. A verdict none of them explains keeps the verifier's reasons.
pub fn short_reasons(p: &Problem, r: &CandidateReport) -> Vec<String> {
    let mut out = Vec::new();
    if !p.allowed_authorities.contains(&r.protocol.authority) {
        out.push(format!(
            "authority '{}' not allowed",
            r.protocol.authority.label()
        ));
    }
    out.extend(
        r.properties
            .iter()
            .filter(|x| x.verdict == Verdict::Rejected)
            .map(|x| x.id.code().to_string()),
    );
    out.extend(r.capabilities.iter().filter_map(|c| match c.declared {
        Tri::No => Some(format!("{} unavailable", c.capability.label())),
        Tri::Unknown => Some(format!("{} unknown", c.capability.label())),
        Tri::Yes => None,
    }));
    out.extend(
        r.properties
            .iter()
            .filter(|x| x.verdict == Verdict::Inconclusive)
            .map(|x| format!("{} inconclusive", x.id.code())),
    );
    out.extend(
        r.properties
            .iter()
            .filter(|x| x.verdict == Verdict::Unknown)
            .map(|x| format!("{} unknown", x.id.code())),
    );
    if out.is_empty() && r.verdict != Verdict::Verified {
        out.clone_from(&r.reasons);
    }
    out
}

fn check_safety(p: &Problem, g: &Graph, id: PropId) -> PropertyResult {
    // States are in BFS order: the first violation has a shortest trace.
    for (i, s) in g.states.iter().enumerate() {
        if let Some(violation) = id.violation(p, s) {
            return result(
                id,
                Verdict::Rejected,
                violation.clone(),
                Some(Counterexample::Safety {
                    violation,
                    trace: g.trace_to(i as u32),
                }),
            );
        }
    }
    if g.stopped_at_violation {
        return result(
            id,
            Verdict::NotEvaluated,
            "screening stopped at the first safety violation; run `keel show` for full evidence"
                .into(),
            None,
        );
    }
    if g.complete {
        result(
            id,
            Verdict::Verified,
            format!("holds in all {} reachable states", g.states.len()),
            None,
        )
    } else {
        result(
            id,
            Verdict::Inconclusive,
            format!(
                "no violation in {} explored states, but the state budget was reached before exhaustion",
                g.states.len()
            ),
            None,
        )
    }
}

fn check_liveness(p: &Problem, g: &Graph, id: PropId) -> PropertyResult {
    if g.stopped_at_violation {
        return result(
            id,
            Verdict::NotEvaluated,
            "screening stopped at the first safety violation; run `keel show` for full evidence"
                .into(),
            None,
        );
    }
    if !g.complete {
        return result(
            id,
            Verdict::Inconclusive,
            format!(
                "state budget reached after {} states; liveness needs the complete graph",
                g.states.len()
            ),
            None,
        );
    }
    let n = g.states.first().map_or(0, |s| s.durable.len());
    for e in 0..n {
        if let Some(lasso) = find_fair_lasso(g, |s| id.pending(p, s, e)) {
            let how = if lasso.stutters {
                "the run can stop with the obligation outstanding (no fair step remains enabled)"
            } else {
                "a fair cycle keeps the obligation outstanding forever"
            };
            return result(
                id,
                Verdict::Rejected,
                format!("{}: {how}", op_name(e)),
                Some(Counterexample::Liveness {
                    op: op_name(e),
                    prefix: lasso.prefix,
                    cycle: lasso.cycle,
                    stutters: lasso.stutters,
                    until: Vec::new(),
                }),
            );
        }
    }
    result(
        id,
        Verdict::Verified,
        "no fair run leaves the obligation outstanding (under the fairness and crash-bound assumptions)".into(),
        None,
    )
}

fn result(
    id: PropId,
    verdict: Verdict,
    detail: String,
    cx: Option<Counterexample>,
) -> PropertyResult {
    PropertyResult {
        id,
        title: id.title().into(),
        formula: id.formula().into(),
        origin: id.origin().into(),
        verdict,
        detail,
        counterexample: cx,
        depends_on: Vec::new(),
        exceptions: Vec::new(),
    }
}

/// The model's bounds, which every verdict holds within.
fn bounds(p: &Problem) -> String {
    format!(
        "bounds: {} operation(s), stock {}, at most {} crash(es) per run, one event per operation, counters saturate at 2",
        p.domain.quantities.len(),
        p.domain.stock_label(),
        p.failures.max_crashes
    )
}

/// Turns a VERIFIED property that rests on an exclusion Keel cannot model into UNKNOWN,
/// and records what every other VERIFIED property depends on.
fn honest(p: &Problem, proto: &Protocol, properties: &mut [PropertyResult]) {
    let applicable: Vec<Hypothesis> = Hypothesis::ALL
        .into_iter()
        .filter(|h| h.applies(p, proto))
        .collect();
    let capabilities: Vec<String> = proto
        .required_capabilities()
        .into_keys()
        .map(|c| format!("capability.{}", crate::evidence::capability_key(c)))
        .collect();
    let f = &p.failures;
    let off: Vec<String> = [
        ("client_retries", f.client_retries),
        ("lost_acks", f.lost_acks),
        ("db_rollback", f.db_rollback),
        ("broker_unavailable", f.broker_unavailable),
        ("journal_unavailable", f.journal_unavailable),
        ("max_crashes", f.max_crashes > 0),
    ]
    .into_iter()
    .filter(|(_, on)| !on)
    .map(|(n, _)| format!("failures.{n} off"))
    .collect();
    for r in properties.iter_mut() {
        if r.verdict != Verdict::Verified {
            continue;
        }
        let missing: Vec<String> = applicable
            .iter()
            .filter(|h| !h.modeled() && !p.assumes(**h) && h.affects().contains(&r.id))
            .map(|h| format!("assumes.{} not asserted", h.key()))
            .chain(
                proto
                    .outside_model
                    .iter()
                    .filter(|o| o.affects(r.id))
                    .map(|o| format!("outside the model: {}", o.mechanism)),
            )
            .collect();
        if !missing.is_empty() {
            r.verdict = Verdict::Unknown;
            r.detail = format!(
                "holds in the model, but the model leaves out traces the system may take: {}",
                missing.join("; ")
            );
            continue;
        }
        let mut deps: Vec<String> = applicable
            .iter()
            .filter(|h| p.assumes(**h) && h.affects().contains(&r.id))
            .map(|h| format!("assumes.{}", h.key()))
            .collect();
        deps.extend(capabilities.iter().cloned());
        deps.extend(off.iter().cloned());
        deps.extend(r.exceptions.iter().map(|b| format!("exception.{b}")));
        r.depends_on = deps;
    }
}

fn assumptions(p: &Problem, proto: &Protocol) -> Vec<String> {
    let f = &p.failures;
    let scope = if p.domain.keys.is_empty() {
        format!(
            "Finite model: {} concurrent operation(s) on one aggregate, stock {}, quantities {:?}.",
            p.domain.quantities.len(),
            p.domain.stock_label(),
            p.domain.quantities
        )
    } else {
        format!(
            "Finite model: {} concurrent operation(s) on aggregates {:?}, stock {} per aggregate, quantities {:?}; capacity checks and guards apply per aggregate.",
            p.domain.quantities.len(),
            p.domain.keys,
            p.domain.stock_label(),
            p.domain.quantities
        )
    };
    let uses_journal = proto
        .steps
        .iter()
        .any(|s| matches!(s, Step::Journal { .. }));
    let mut a = vec![
        scope,
        format!("At most {} application crash(es) per run; durable state survives a crash.", f.max_crashes),
        "Liveness is checked under fairness: a progress step (handler step, relay, projector, resolver, expiry, consumer) that is enabled infinitely often eventually succeeds. Outages, rollbacks and lost ACKs may occur but never forever. A liveness property verified this way depends on assumes.fair_progress.".into(),
        "Client retries are possible but never relied upon for liveness.".into(),
        "Copy and effect counters saturate at 2 (2 means 'more than once').".into(),
    ];
    let mut failures = Vec::new();
    if f.lost_acks {
        failures.push("lost ACKs");
    }
    if f.db_rollback {
        failures.push("database rollback");
    }
    let weaker_relay = proto.has_worker(|w| {
        matches!(
            w,
            Worker::OutboxRelay {
                unconfirmed: true,
                ..
            } | Worker::OutboxRelay { gives_up: true, .. }
        )
    });
    if f.broker_unavailable {
        failures.push(if weaker_relay {
            "broker unavailable (on the request path and to the relay)"
        } else {
            "broker unavailable on the request path"
        });
    }
    if f.journal_unavailable && uses_journal {
        failures.push("journal unavailable on the request path");
    }
    if f.client_retries {
        failures.push("client retries with stable operation ids");
    }
    if p.append_window() && (proto.uses_append() || uses_journal) {
        failures.push("append deduplication only within a window (late client retries)");
    }
    if p.dedup_expires() && proto.dedup == Dedup::Atomic {
        failures.push("consumer dedup records expiring while redeliveries are possible");
    }
    if !failures.is_empty() {
        a.push(format!("Modeled failures: {}.", failures.join(", ")));
    }
    a.push(
        if f.lost_acks {
            "A lost ACK also stands for any failure between a send and its record (a relay recording its progress, a consumer acknowledging), a crash included."
        } else if f.max_crashes > 0 {
            "No acknowledgement is lost, but a relay or consumer can crash between a send and its record (recording its progress, acknowledging), so the send is made again; such a crash counts toward the run's crashes."
        } else {
            "Every send is recorded with it: no acknowledgement is lost and nothing crashes."
        }
        .into(),
    );
    a.extend(weaker_assumptions(p, proto));
    if uses_journal {
        a.push(
            "The journal is durable and evaluates the expected-version guard per aggregate stream."
                .into(),
        );
    }
    if p.requirements.per_key_order {
        a.push(
            "INV-09 checks the order in which events become visible; INV-10 checks every physical copy, including copies re-sent after a lost acknowledgement. Consumer-side reordering is not modeled (see assumes.fifo_per_key_consumer)."
                .into(),
        );
        if proto.ordered_workers() {
            a.push(
                "Ordered workers send one aggregate's records in authorization order and wait on the oldest unpublished one (head-of-line)."
                    .into(),
            );
        }
    }
    for h in Hypothesis::ALL.into_iter().filter(|h| h.applies(p, proto)) {
        let affects: Vec<&str> = h.affects().iter().map(|x| x.code()).collect();
        a.push(if p.assumes(h) {
            format!("Assumed (assumes.{}): {}", h.key(), h.statement())
        } else if h.modeled() {
            format!(
                "Not assumed (assumes.{}), worst case modeled: {}.",
                h.key(),
                h.worst_case()
            )
        } else {
            format!(
                "Not assumed (assumes.{}) and not modeled: {} {} UNKNOWN where the model finds no violation.",
                h.key(),
                affects.join(", "),
                if affects.len() == 1 { "is" } else { "are" }
            )
        });
    }
    for o in &proto.outside_model {
        let affects = if o.affects.is_empty() {
            "every property".to_string()
        } else {
            o.affects
                .iter()
                .map(|x| x.code())
                .collect::<Vec<_>>()
                .join(", ")
        };
        a.push(format!(
            "Outside the model: {} ({affects} UNKNOWN where the model finds no violation).",
            o.mechanism
        ));
    }
    a.push("Results hold for this abstract model only, not for an unbounded system or a deployed implementation.".into());
    a
}

/// How the weaker variants in a design lose work, and whether the failure that makes them
/// lose it is modeled: without it, they behave like the variant a design should use.
fn weaker_assumptions(p: &Problem, proto: &Protocol) -> Vec<String> {
    let f = &p.failures;
    // The failures that make the weaker variants lose work, or the hypothesis that would
    // have excluded the loss without them.
    let relay_loses = f.broker_unavailable || !p.assumes(Hypothesis::RelayLosesOnlyInOutage);
    let mut a = Vec::new();
    for (i, s) in proto.steps.iter().enumerate() {
        if matches!(
            s,
            Step::DbCommit {
                swallows_errors: true,
                ..
            }
        ) {
            a.push(if f.db_rollback {
                format!("Step {} swallows errors: when a write fails inside its transaction, the writes made before it commit and the handler goes on. Any of them may be the one that fails.", i + 1)
            } else {
                format!("Step {} swallows errors, but no transaction fails here (database rollback is off): it always commits all its writes.", i + 1)
            });
        }
    }
    for w in &proto.workers {
        let Worker::OutboxRelay {
            unconfirmed,
            gives_up,
            skips_aged,
            ..
        } = *w
        else {
            continue;
        };
        if unconfirmed {
            a.push(if relay_loses {
                "The relay does not wait for the broker's confirmation: a message the broker drops while it is unavailable is marked sent."
            } else {
                "The relay does not wait for the broker's confirmation, but the broker is always available here (broker unavailable is off): it drops nothing."
            }.into());
        }
        if gives_up {
            a.push(if relay_loses {
                "The relay gives up on a row when its retries fail while the broker is unavailable: it marks the row failed and never sends it again."
            } else {
                "The relay gives up after failed retries, but the broker is always available here (broker unavailable is off): it never gives up."
            }.into());
        }
        // Aging needs no failure: time passes whatever the model turns on.
        if skips_aged {
            a.push("The relay leaves out of its read the rows older than an age: time is not modeled, so a pending row may age out at any moment, and eventually does if it stays pending; it stays in the outbox and the relay never sends it (a DISPATCH of the operation's own row, which reads it by id, still does). A record that stops or stalls the relay's batch ages out too, which ends the stop (once per run).".into());
        }
    }
    if proto.acks_failures {
        a.push(if f.db_rollback {
            "The consumer acknowledges a delivery even when its handler fails: the copy is dropped and its effect never applied."
        } else {
            "The consumer acknowledges failed deliveries, but no handler fails here (database rollback is off)."
        }.into());
    }
    a
}
