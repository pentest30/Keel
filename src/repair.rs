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

use crate::ENGINE_VERSION;
use crate::engine::verify_parallel;
use crate::protocol::{Dedup, Protocol, Step, Worker};
use crate::recognize::{Recognition, recognize};
use crate::spec::{Authority, Problem};
use crate::synthesis::enumerate;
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
        }
    }
}

/// The changes that turn `from` into `to`, in reading order: authority, request path,
/// background workers, consumer.
pub fn edits(from: &Protocol, to: &Protocol) -> Vec<Edit> {
    let mut out = Vec::new();
    if from.authority != to.authority {
        out.push(Edit::ChangeAuthority {
            from: from.authority.label().into(),
            to: to.authority.label().into(),
        });
    }
    out.extend(step_edits(&from.steps, &to.steps));
    out.extend(worker_edits(&from.workers, &to.workers));
    if from.dedup != to.dedup {
        out.push(Edit::ChangeDedup {
            from: from.dedup,
            to: to.dedup,
        });
    }
    out
}

/// Minimal alignment of two request paths (Levenshtein, unit costs), with its edit script.
fn step_edits(a: &[Step], b: &[Step]) -> Vec<Edit> {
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
    let mut out = Vec::new();
    let (mut i, mut j) = (n, m);
    while i > 0 || j > 0 {
        let diagonal = i > 0 && j > 0;
        if diagonal && a[i - 1] == b[j - 1] && d[i][j] == d[i - 1][j - 1] {
            i -= 1;
            j -= 1;
        } else if i > 0 && d[i][j] == d[i - 1][j] + 1 {
            out.push(Edit::RemoveStep {
                position: i,
                step: a[i - 1].describe(),
            });
            i -= 1;
        } else if j > 0 && d[i][j] == d[i][j - 1] + 1 {
            out.push(Edit::InsertStep {
                position: j,
                step: b[j - 1].describe(),
            });
            j -= 1;
        } else {
            out.push(Edit::ReplaceStep {
                position: i,
                from: a[i - 1].describe(),
                to: b[j - 1].describe(),
            });
            i -= 1;
            j -= 1;
        }
    }
    out.reverse();
    out
}

/// Workers are a set: identical ones match first, then workers of the same kind count as
/// one change, the rest as additions or removals.
fn worker_edits(a: &[Worker], b: &[Worker]) -> Vec<Edit> {
    let mut open: Vec<Option<&Worker>> = b.iter().map(Some).collect();
    let mut rest = Vec::new();
    for w in a {
        match open.iter_mut().find(|s| **s == Some(w)) {
            Some(slot) => *slot = None,
            None => rest.push(w),
        }
    }
    let mut out = Vec::new();
    let mut removed = Vec::new();
    for w in rest {
        let same_kind = open
            .iter_mut()
            .find(|s| matches!(s, Some(x) if discriminant(*x) == discriminant(w)));
        match same_kind {
            Some(slot) => {
                out.push(Edit::ChangeWorker {
                    from: w.describe(),
                    to: slot.expect("matched").describe(),
                });
                *slot = None;
            }
            None => removed.push(w),
        }
    }
    out.extend(removed.into_iter().map(|w| Edit::RemoveWorker {
        worker: w.describe(),
    }));
    out.extend(open.into_iter().flatten().map(|w| Edit::AddWorker {
        worker: w.describe(),
    }));
    out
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
        return report;
    }

    let authorities: Vec<Authority> = Authority::ALL
        .into_iter()
        .filter(|a| p.allowed_authorities.contains(a))
        .collect();
    let en = enumerate(&space, &authorities, true);
    report.search_truncated = en.truncated;
    let results = verify_parallel(p, &en.candidates);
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
    report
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
