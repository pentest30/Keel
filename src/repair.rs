//! Repair: the smallest changes that make an existing design admissible.
//!
//! Synthesis answers "which are the smallest designs that satisfy this problem?". A team
//! with running code asks something else: "what is the smallest change to *our* design
//! that does?". The two answers differ: the minimal synthesized design may drop elements
//! the current design has and that are harmless, so reaching it costs more changes than
//! needed.
//!
//! Repair verifies the current design, enumerates the same candidate space as synthesis
//! (same pruning rules, same capability admission), verifies every candidate and ranks
//! the admissible ones by their edit distance from the current design. Distance only
//! orders the results: every verdict comes from the verifier, never from the distance.
//!
//! Edit distance counts one change per inserted, removed or replaced request-path step
//! (sequence alignment), per added, removed or changed background worker (matched by
//! kind), for a change of the consumer deduplication tactic and for a change of authority.
//!
//! The current design's `dispatch` step and its relay's `skips_aged` flag, which synthesis
//! never proposes, are carried over to the candidates as well as left out of them: keeping
//! them costs nothing, removing them is one scored change each.

use crate::ENGINE_VERSION;
use crate::control::Control;
use crate::engine::verify_parallel_ctl;
use crate::protocol::{Dedup, Protocol, Step, Worker};
use crate::recognize::{Recognition, recognize};
use crate::spec::{Authority, Problem};
use crate::synthesis::{candidate_id, enumerate};
use crate::verify::{CandidateReport, Verdict, verify};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::mem::discriminant;

/// Longest request path the repair search extends to, to follow a longer current design.
/// Beyond it the enumeration grows too fast (24 step variants per position).
pub const MAX_REPAIR_STEPS: usize = 4;

/// One change between the current design and a repaired one. Positions are 1-based:
/// in the current design for `remove_step` and `replace_step`, in the repaired design
/// for `insert_step`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "change", rename_all = "snake_case")]
pub enum Edit {
    ChangeAuthority {
        from: String,
        to: String,
    },
    InsertStep {
        position: usize,
        step: String,
    },
    RemoveStep {
        position: usize,
        step: String,
    },
    ReplaceStep {
        position: usize,
        from: String,
        to: String,
    },
    AddWorker {
        worker: String,
    },
    RemoveWorker {
        worker: String,
    },
    ChangeWorker {
        from: String,
        to: String,
    },
    ChangeDedup {
        from: Dedup,
        to: Dedup,
    },
    /// Whether the consumer acknowledges a delivery its handler failed on.
    ChangeAcksFailures {
        from: bool,
        to: bool,
    },
}

impl Edit {
    pub fn describe(&self) -> String {
        match self {
            Edit::ChangeAuthority { from, to } => format!("authority: {from} -> {to}"),
            Edit::InsertStep { position, step } => {
                format!("request path: insert {step} as step {position}")
            }
            Edit::RemoveStep { position, step } => {
                format!("request path: remove step {position} {step}")
            }
            Edit::ReplaceStep { position, from, to } => {
                format!("request path: step {position} {from} -> {to}")
            }
            Edit::AddWorker { worker } => format!("background: add {worker}"),
            Edit::RemoveWorker { worker } => format!("background: remove {worker}"),
            Edit::ChangeWorker { from, to } => format!("background: {from} -> {to}"),
            Edit::ChangeDedup {
                to: Dedup::Atomic, ..
            } => "consumer: record the operation id with its business effect, atomically \
                  (dedup none -> atomic)"
                .into(),
            Edit::ChangeDedup { .. } => {
                "consumer: drop deduplication (dedup atomic -> none)".into()
            }
            Edit::ChangeAcksFailures { to: false, .. } => {
                "consumer: acknowledge a delivery only once its effect is applied, so a failed \
                 one is delivered again (acks_failures true -> false)"
                    .into()
            }
            Edit::ChangeAcksFailures { .. } => {
                "consumer: acknowledge deliveries even when the handler fails (acks_failures \
                 false -> true)"
                    .into()
            }
        }
    }
}

/// The changes that turn `from` into `to`, in reading order: authority, request path,
/// background workers, consumer.
pub fn edits(from: &Protocol, to: &Protocol) -> Vec<Edit> {
    Diff::between(from, to).edits()
}

/// What one change switches between the two designs of a [`Diff`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Authority,
    /// An aligned request-path column.
    Step(usize),
    /// A matched pair of background workers.
    Worker(usize),
    Dedup,
    AcksFailures,
}

/// Aligned difference between two designs. Every element of either design appears once,
/// unchanged or as one side of a change, and every change can be applied on its own: any
/// subset of the changes gives a design between the two ([`Diff::apply`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diff {
    from: Protocol,
    to: Protocol,
    /// Request path, aligned: (current step, target step); equal sides are unchanged.
    steps: Vec<(Option<Step>, Option<Step>)>,
    /// Background workers, matched: identical, same kind, removed or added.
    workers: Vec<(Option<Worker>, Option<Worker>)>,
    /// The changes, in reading order.
    changes: Vec<(Part, Edit)>,
}

impl Diff {
    pub fn between(from: &Protocol, to: &Protocol) -> Diff {
        let steps = align_steps(&from.steps, &to.steps);
        let workers = match_workers(&from.workers, &to.workers);
        let mut changes = Vec::new();
        if from.authority != to.authority {
            changes.push((
                Part::Authority,
                Edit::ChangeAuthority {
                    from: from.authority.label().into(),
                    to: to.authority.label().into(),
                },
            ));
        }
        let (mut i, mut j) = (0, 0);
        for (col, pair) in steps.iter().enumerate() {
            let edit = match *pair {
                (Some(a), Some(b)) if a == b => None,
                (Some(a), Some(b)) => Some(Edit::ReplaceStep {
                    position: i + 1,
                    from: a.describe(),
                    to: b.describe(),
                }),
                (Some(a), None) => Some(Edit::RemoveStep {
                    position: i + 1,
                    step: a.describe(),
                }),
                (None, Some(b)) => Some(Edit::InsertStep {
                    position: j + 1,
                    step: b.describe(),
                }),
                (None, None) => None,
            };
            i += usize::from(pair.0.is_some());
            j += usize::from(pair.1.is_some());
            if let Some(e) = edit {
                changes.push((Part::Step(col), e));
            }
        }
        // Worker changes first, then removals, then additions.
        for (k, pair) in workers.iter().enumerate() {
            if let (Some(a), Some(b)) = *pair
                && a != b
            {
                changes.push((
                    Part::Worker(k),
                    Edit::ChangeWorker {
                        from: a.describe(),
                        to: b.describe(),
                    },
                ));
            }
        }
        for (k, pair) in workers.iter().enumerate() {
            if let (Some(a), None) = *pair {
                changes.push((
                    Part::Worker(k),
                    Edit::RemoveWorker {
                        worker: a.describe(),
                    },
                ));
            }
        }
        for (k, pair) in workers.iter().enumerate() {
            if let (None, Some(b)) = *pair {
                changes.push((
                    Part::Worker(k),
                    Edit::AddWorker {
                        worker: b.describe(),
                    },
                ));
            }
        }
        if from.dedup != to.dedup {
            changes.push((
                Part::Dedup,
                Edit::ChangeDedup {
                    from: from.dedup,
                    to: to.dedup,
                },
            ));
        }
        if from.acks_failures != to.acks_failures {
            changes.push((
                Part::AcksFailures,
                Edit::ChangeAcksFailures {
                    from: from.acks_failures,
                    to: to.acks_failures,
                },
            ));
        }
        Diff {
            from: from.clone(),
            to: to.clone(),
            steps,
            workers,
            changes,
        }
    }

    /// Number of changes.
    pub fn len(&self) -> usize {
        self.changes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// The changes, in reading order.
    pub fn edits(&self) -> Vec<Edit> {
        self.changes.iter().map(|(_, e)| e.clone()).collect()
    }

    /// The design with exactly the changes flagged in `applied` (one flag per change, in
    /// reading order). No change gives the current design, all of them the target.
    pub fn apply(&self, applied: &[bool]) -> Protocol {
        assert_eq!(applied.len(), self.changes.len(), "one flag per change");
        let count = applied.iter().filter(|a| **a).count();
        if count == 0 {
            return self.from.clone();
        }
        if count == applied.len() {
            return self.to.clone();
        }
        let on = |part: Part| {
            self.changes
                .iter()
                .zip(applied)
                .any(|((p, _), a)| *p == part && *a)
        };
        let pick = |pair: (Option<Step>, Option<Step>), part: Part| {
            if pair.0 == pair.1 || !on(part) {
                pair.0
            } else {
                pair.1
            }
        };
        let steps = self
            .steps
            .iter()
            .enumerate()
            .filter_map(|(i, pair)| pick(*pair, Part::Step(i)))
            .collect();
        let workers = self
            .workers
            .iter()
            .enumerate()
            .filter_map(
                |(k, &(a, b))| {
                    if a == b || !on(Part::Worker(k)) { a } else { b }
                },
            )
            .collect();
        let tag = applied
            .iter()
            .enumerate()
            .filter(|(_, a)| **a)
            .map(|(i, _)| (i + 1).to_string())
            .collect::<Vec<_>>()
            .join("+");
        let mut proto = Protocol {
            id: format!("{}+{tag}", self.from.id),
            name: format!("{} with change(s) {tag}", self.from.name),
            pattern: None,
            authority: if on(Part::Authority) {
                self.to.authority
            } else {
                self.from.authority
            },
            steps,
            workers,
            dedup: if on(Part::Dedup) {
                self.to.dedup
            } else {
                self.from.dedup
            },
            acks_failures: if on(Part::AcksFailures) {
                self.to.acks_failures
            } else {
                self.from.acks_failures
            },
            batched: Vec::new(),
            outside_model: self.from.outside_model.clone(),
            description: String::new(),
            evidence: Default::default(),
        };
        // A batched pass stays batched in every intermediate design that keeps it.
        proto.batched = self
            .from
            .batched
            .iter()
            .copied()
            .filter(|c| c.in_design(&proto))
            .collect();
        proto
    }
}

/// Minimal alignment of two request paths (Levenshtein, unit costs), as columns.
fn align_steps(a: &[Step], b: &[Step]) -> Vec<(Option<Step>, Option<Step>)> {
    let (n, m) = (a.len(), b.len());
    let mut d = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=n {
        for j in 1..=m {
            let sub = d[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]);
            d[i][j] = sub.min(d[i - 1][j] + 1).min(d[i][j - 1] + 1);
        }
    }
    // Backtrace. Among equally short scripts, keep identical steps aligned, then prefer
    // removals and insertions to replacements: "insert STAGE, remove PUBLISH" reads better
    // than two replacements that shift every step.
    let mut cols = Vec::new();
    let (mut i, mut j) = (n, m);
    while i > 0 || j > 0 {
        let diagonal = i > 0 && j > 0;
        if diagonal && a[i - 1] == b[j - 1] && d[i][j] == d[i - 1][j - 1] {
            cols.push((Some(a[i - 1]), Some(b[j - 1])));
            i -= 1;
            j -= 1;
        } else if i > 0 && d[i][j] == d[i - 1][j] + 1 {
            cols.push((Some(a[i - 1]), None));
            i -= 1;
        } else if j > 0 && d[i][j] == d[i][j - 1] + 1 {
            cols.push((None, Some(b[j - 1])));
            j -= 1;
        } else {
            cols.push((Some(a[i - 1]), Some(b[j - 1])));
            i -= 1;
            j -= 1;
        }
    }
    cols.reverse();
    cols
}

/// Workers are a set: identical ones match first, then workers of the same kind, the
/// rest are removals or additions. Pairs follow the current design's order, additions last.
fn match_workers(a: &[Worker], b: &[Worker]) -> Vec<(Option<Worker>, Option<Worker>)> {
    let mut open: Vec<Option<Worker>> = b.iter().copied().map(Some).collect();
    let mut partner: Vec<Option<Worker>> = vec![None; a.len()];
    for (w, slot) in a.iter().zip(partner.iter_mut()) {
        if let Some(o) = open.iter_mut().find(|o| **o == Some(*w)) {
            *slot = o.take();
        }
    }
    for (w, slot) in a.iter().zip(partner.iter_mut()) {
        if slot.is_some() {
            continue;
        }
        if let Some(o) = open
            .iter_mut()
            .find(|o| matches!(o, Some(x) if discriminant(x) == discriminant(w)))
        {
            *slot = o.take();
        }
    }
    a.iter()
        .copied()
        .map(Some)
        .zip(partner)
        .chain(open.into_iter().flatten().map(|w| (None, Some(w))))
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Repair {
    /// Number of changes from the current design.
    pub distance: usize,
    pub edits: Vec<Edit>,
    pub recognition: Recognition,
    /// Other candidates at the same distance with an identical explored model.
    pub equivalents: Vec<String>,
    pub report: CandidateReport,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RepairOutcome {
    /// The current design is verified: nothing to repair.
    AlreadyVerified,
    /// At least one verified repair exists.
    VerifiedRepair,
    /// Only repairs that hold under unestablished assumptions.
    ConditionalRepairOnly,
    /// No admissible design in the searched space.
    NoRepair,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RepairReport {
    pub engine_version: String,
    pub problem: Problem,
    pub current: CandidateReport,
    pub outcome: RepairOutcome,
    /// Longest request path in the searched space.
    pub max_steps: usize,
    /// Set when the current design is longer than the searched space.
    pub current_longer_than_search: bool,
    pub candidates_verified: usize,
    pub admissible: usize,
    /// Extra distance kept beyond the smallest one of each verdict.
    pub slack: usize,
    /// Verified repairs, closest first.
    pub verified: Vec<Repair>,
    /// Conditional repairs, closest first. Empty when the current design is already
    /// conditional: only a verified repair would then improve it.
    pub conditional: Vec<Repair>,
    pub search_truncated: bool,
}

/// Ranks the admissible designs of the synthesis space by their distance from `current`.
/// Keeps, for each verdict, the repairs whose distance is at most the smallest one plus
/// `slack`.
pub fn repair(p: &Problem, current: &Protocol, slack: usize) -> RepairReport {
    repair_ctl(p, current, slack, &Control::default()).expect("not cancelled")
}

/// As [`repair`], stopping at the next candidate when cancelled (then `None`).
pub fn repair_ctl(
    p: &Problem,
    current: &Protocol,
    slack: usize,
    ctl: &Control,
) -> Option<RepairReport> {
    let current_report = verify(p, current);
    let max_steps = p
        .limits
        .max_steps
        .max(current.steps.len().min(MAX_REPAIR_STEPS));
    let mut space = p.clone();
    space.limits.max_steps = max_steps;

    let mut report = RepairReport {
        engine_version: ENGINE_VERSION.into(),
        problem: p.clone(),
        current: current_report.clone(),
        outcome: RepairOutcome::AlreadyVerified,
        max_steps,
        current_longer_than_search: current.steps.len() > max_steps,
        candidates_verified: 0,
        admissible: 0,
        slack,
        verified: Vec::new(),
        conditional: Vec::new(),
        search_truncated: false,
    };
    if current_report.verdict == Verdict::Verified {
        return Some(report);
    }

    let authorities: Vec<Authority> = Authority::ALL
        .into_iter()
        .filter(|a| p.allowed_authorities.contains(a))
        .collect();
    let mut en = enumerate(&space, &authorities, true);
    report.search_truncated = en.truncated;
    en.candidates = with_current_choices(current, std::mem::take(&mut en.candidates));
    // A mechanism outside the model belongs to the system, not to the design: no edit
    // removes it, so every candidate is checked with it. So does a batched pass: the
    // candidate's component of the same kind is assumed to read its records the same way.
    for cand in &mut en.candidates {
        cand.outside_model = current.outside_model.clone();
        cand.batched = current
            .batched
            .iter()
            .copied()
            .filter(|c| c.in_design(cand))
            .collect();
    }
    let results: Vec<(CandidateReport, Option<u64>)> = verify_parallel_ctl(p, &en.candidates, ctl)
        .into_iter()
        .collect::<Option<_>>()?;
    report.candidates_verified = results.len();

    let mut verified = Vec::new();
    let mut conditional = Vec::new();
    for (cand, (rep, fingerprint)) in en.candidates.iter().zip(results) {
        let bucket = match rep.verdict {
            Verdict::Verified => &mut verified,
            Verdict::Conditional => &mut conditional,
            _ => continue,
        };
        report.admissible += 1;
        let e = edits(current, cand);
        bucket.push((e.len(), cand.id.clone(), fingerprint, e, cand.clone()));
    }

    report.verified = closest(p, verified, slack);
    if current_report.verdict != Verdict::Conditional {
        report.conditional = closest(p, conditional, slack);
    }
    report.outcome = if !report.verified.is_empty() {
        RepairOutcome::VerifiedRepair
    } else if !report.conditional.is_empty() {
        RepairOutcome::ConditionalRepairOnly
    } else {
        RepairOutcome::NoRepair
    };
    Some(report)
}

/// The current design's `dispatch` and its relay's `skips_aged` are latency and retention
/// choices that synthesis never proposes, so no candidate of the enumeration has them, and
/// every repair would list their removal even when the defect is elsewhere. Carrying them
/// over from the current design is not adding them: each candidate with an outbox commit is
/// also checked with the dispatch right after that commit, each with an outbox relay with
/// `skips_aged` on that relay, in every combination the current design has. The candidate
/// without them stays, so removing either is still a scored repair.
fn with_current_choices(current: &Protocol, candidates: Vec<Protocol>) -> Vec<Protocol> {
    let dispatch = current.steps.contains(&Step::Dispatch);
    let aged = current.has_worker(|w| {
        matches!(
            w,
            Worker::OutboxRelay {
                skips_aged: true,
                ..
            }
        )
    });
    if !dispatch && !aged {
        return candidates;
    }
    let mut out = Vec::with_capacity(candidates.len() * 2);
    for cand in candidates {
        let commit = cand
            .steps
            .iter()
            .position(|s| matches!(s, Step::DbCommit { outbox: true, .. }))
            .filter(|_| dispatch);
        let relay = aged && cand.has_worker(|w| matches!(w, Worker::OutboxRelay { .. }));
        for (with_dispatch, with_aged) in [(true, false), (false, true), (true, true)] {
            if (with_dispatch && commit.is_none()) || (with_aged && !relay) {
                continue;
            }
            let mut v = cand.clone();
            if let Some(i) = commit.filter(|_| with_dispatch) {
                v.steps.insert(i + 1, Step::Dispatch);
            }
            if with_aged {
                for w in &mut v.workers {
                    if let Worker::OutboxRelay { skips_aged, .. } = w {
                        *skips_aged = true;
                    }
                }
            }
            v.id = candidate_id(v.authority, &v.steps, &v.workers, v.dedup);
            if v.validate().is_ok() {
                out.push(v);
            }
        }
        out.push(cand);
    }
    out
}

type Ranked = (usize, String, Option<u64>, Vec<Edit>, Protocol);

/// Keeps the closest repairs, merges behavioural duplicates at the same distance and
/// re-verifies the survivors with the full (non-screening) check for complete evidence.
fn closest(p: &Problem, mut found: Vec<Ranked>, slack: usize) -> Vec<Repair> {
    found.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let Some(best) = found.first().map(|f| f.0) else {
        return Vec::new();
    };
    let mut kept: Vec<Repair> = Vec::new();
    let mut seen: BTreeMap<(usize, u64), usize> = BTreeMap::new();
    for (distance, id, fingerprint, edits, proto) in found {
        if distance > best + slack {
            break;
        }
        if let Some(fp) = fingerprint
            && let Some(&i) = seen.get(&(distance, fp))
        {
            kept[i].equivalents.push(id);
            continue;
        }
        if let Some(fp) = fingerprint {
            seen.insert((distance, fp), kept.len());
        }
        kept.push(Repair {
            distance,
            edits,
            recognition: recognize(&proto),
            equivalents: Vec::new(),
            report: verify(p, &proto),
        });
    }
    kept
}

/// Plain-text report.
pub fn render_text(r: &RepairReport) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Problem : {}", r.problem.name);
    let _ = writeln!(out, "Engine  : {}", r.engine_version);
    let _ = writeln!(
        out,
        "Current : {} ({})",
        r.current.protocol.id, r.current.protocol.name
    );
    let _ = writeln!(out, "          {}", r.current.signature);
    let _ = writeln!(out, "Verdict : {}", r.current.verdict.label());
    for prop in r
        .current
        .properties
        .iter()
        .filter(|p| p.verdict == Verdict::Rejected)
    {
        let _ = writeln!(out, "          violates {} {}", prop.id.code(), prop.title);
    }
    if r.current.verdict == Verdict::Conditional {
        for reason in &r.current.reasons {
            let _ = writeln!(out, "          condition: {reason}");
        }
    }
    if r.outcome == RepairOutcome::AlreadyVerified {
        let _ = writeln!(
            out,
            "\nNothing to repair: the current design is verified (model scope)."
        );
        return out;
    }
    let _ = writeln!(
        out,
        "Search  : synthesis space, request paths of up to {} steps; {} candidates verified, {} admissible{}",
        r.max_steps,
        r.candidates_verified,
        r.admissible,
        if r.search_truncated {
            " (enumeration truncated)"
        } else {
            ""
        }
    );
    if r.current_longer_than_search {
        let _ = writeln!(
            out,
            "          note: the current design has {} steps; repairs that keep all of them are outside the searched space",
            r.current.protocol.steps.len()
        );
    }
    render_group(&mut out, "Verified repairs", &r.verified);
    render_group(&mut out, "Conditional repairs", &r.conditional);
    let _ = writeln!(
        out,
        "\nOutcome : {}",
        match r.outcome {
            RepairOutcome::AlreadyVerified => "already verified",
            RepairOutcome::VerifiedRepair => "a verified repair exists",
            RepairOutcome::ConditionalRepairOnly =>
                "only CONDITIONAL repairs (unknown capabilities must be confirmed)",
            RepairOutcome::NoRepair => "no admissible design in the searched space",
        }
    );
    out
}

fn render_group(out: &mut String, title: &str, repairs: &[Repair]) {
    let Some(first) = repairs.first() else {
        return;
    };
    let _ = writeln!(
        out,
        "\n{title} (closest: {} change{}):",
        first.distance,
        if first.distance == 1 { "" } else { "s" }
    );
    for r in repairs {
        let _ = writeln!(out, "  {}   {} change(s)", r.report.protocol.id, r.distance);
        let _ = writeln!(out, "      structure : {}", r.report.signature);
        let _ = writeln!(out, "      recognized: {}", r.recognition.label());
        for (i, e) in r.edits.iter().enumerate() {
            let _ = writeln!(
                out,
                "      {} {}",
                if i == 0 { "changes   :" } else { "           " },
                e.describe()
            );
        }
        if r.report.verdict == Verdict::Conditional {
            for reason in &r.report.reasons {
                let _ = writeln!(out, "      condition : {reason}");
            }
        }
        if !r.equivalents.is_empty() {
            let _ = writeln!(out, "      same model: {}", r.equivalents.join(", "));
        }
    }
}
