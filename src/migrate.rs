//! Migration: an order of the changes between two designs in which no deployed
//! intermediate design breaks what held before it.
//!
//! A migration is deployed one change at a time and every intermediate design runs for a
//! while, so checking the target alone is not enough. The changes are those of the aligned
//! difference used by repair ([`Diff`]); any subset of them is a design between the two.
//! Every such design is verified, and the orders of the changes are the paths through this
//! lattice of subsets.
//!
//! A property is *established* in a design when its verdict is VERIFIED or CONDITIONAL. A
//! capability the design needs and the problem declares unavailable, and an authority the
//! problem does not allow, count as broken constraints. A step *regresses* when something
//! established before it is not after it (REJECTED, or not established either way:
//! INCONCLUSIVE).
//!
//! The search returns the order with the fewest regressions. Ties go to the order that
//! leaves the fewest unestablished properties along the way (fix early), then to the one
//! that adds before it replaces and replaces before it removes (expand, switch, contract:
//! an old mechanism stays until its replacement is in place, which also leaves it time to
//! drain what is still pending), then to the lowest change numbers. A given order can be
//! checked instead: it is rejected at its first regressing step, with what that step
//! breaks and a safe order when one exists.
//!
//! Scope: every intermediate design is verified on its own, as if deployed on an empty
//! system. The switch itself (records written by one design and still pending when the
//! next one takes over, such as outbox rows when their relay is removed) is not modeled,
//! and properties are true or false: a step that loses every event and one that loses
//! events only on a crash both violate eventual publication.

use crate::ENGINE_VERSION;
use crate::control::Control;
use crate::protocol::Protocol;
use crate::repair::{Diff, Edit, RepairOutcome, repair_ctl};
use crate::spec::{Problem, Tri};
use crate::verify::{CandidateReport, Verdict, verify};
use serde::Serialize;
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Every subset of the changes is verified: 2^n designs for n changes.
pub const MAX_MIGRATION_CHANGES: usize = 10;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DesignState {
    /// Changes applied, numbered as in `MigrationReport::changes`.
    pub applied: Vec<usize>,
    pub signature: String,
    pub verdict: Verdict,
    /// Properties rejected, capabilities declared unavailable, and
    /// [`ALLOWED_AUTHORITY`] when the problem does not allow the design's authority.
    pub broken: Vec<String>,
    /// Properties established neither way (budget reached, not evaluated).
    pub unknown: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MigrationStep {
    /// The change applied at this step, numbered as in `MigrationReport::changes`.
    pub change: usize,
    pub edit: Edit,
    pub state: DesignState,
    /// Established after this step and not before.
    pub fixes: Vec<String>,
    /// Established before this step and not after: regressions.
    pub breaks: Vec<String>,
    /// Why the first broken item fails after this step.
    pub evidence: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UnsafeFirst {
    pub change: usize,
    pub edit: Edit,
    pub breaks: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MigrationOutcome {
    /// The two designs are identical.
    NothingToMigrate,
    /// Some order never breaks what held before a step; `steps` is the best one.
    SafeOrder,
    /// Every order breaks something on the way; `steps` breaks the least.
    OnlyWithRegressions,
    /// The given order never regresses.
    GivenOrderSafe,
    /// The given order breaks something at some step.
    GivenOrderRejected,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MigrationReport {
    pub engine_version: String,
    pub problem: Problem,
    /// Where the target comes from (a file, a catalog id, the closest repair).
    pub target_source: String,
    pub start: DesignState,
    pub target: DesignState,
    pub changes: Vec<Edit>,
    pub outcome: MigrationOutcome,
    /// The order checked (given) or found, step by step.
    pub steps: Vec<MigrationStep>,
    /// Total regressions along `steps`.
    pub regressions: usize,
    /// When the given order regresses: a safe order, if one exists.
    pub safe_order: Option<Vec<usize>>,
    /// Changes that cannot be applied first without breaking something.
    pub unsafe_first: Vec<UnsafeFirst>,
    /// Designs verified: every subset of the changes.
    pub designs_verified: usize,
}

/// What a design breaks and leaves unknown, and every item it was checked on.
struct Status {
    broken: BTreeSet<String>,
    unknown: BTreeSet<String>,
    checked: BTreeSet<String>,
}

/// What the verification of a migration leaves out.
pub const SCOPE: &str = "each intermediate design is verified on its own, as if deployed on an \
                         empty system; records still pending at a switch (e.g. outbox rows when \
                         their relay is removed) are not modeled.";

/// The constraint a design breaks when the problem does not allow its authority.
pub const ALLOWED_AUTHORITY: &str = "allowed authority";

fn status(p: &Problem, r: &CandidateReport) -> Status {
    let mut s = Status {
        broken: BTreeSet::new(),
        unknown: BTreeSet::new(),
        checked: BTreeSet::new(),
    };
    for prop in &r.properties {
        let code = prop.id.code().to_string();
        s.checked.insert(code.clone());
        match prop.verdict {
            Verdict::Verified | Verdict::Conditional => {}
            Verdict::Rejected => {
                s.broken.insert(code);
            }
            Verdict::Inconclusive | Verdict::Unknown | Verdict::NotEvaluated => {
                s.unknown.insert(code);
            }
        }
    }
    for cap in r.capabilities.iter().filter(|c| c.declared == Tri::No) {
        let code = format!("capability {}", cap.capability.label());
        s.checked.insert(code.clone());
        s.broken.insert(code);
    }
    if !p.allowed_authorities.contains(&r.protocol.authority) {
        s.checked.insert(ALLOWED_AUTHORITY.into());
        s.broken.insert(ALLOWED_AUTHORITY.into());
    }
    s
}

/// Expand, switch, contract: additions first, removals last.
fn phase(e: &Edit) -> u8 {
    match e {
        Edit::InsertStep { .. } | Edit::AddWorker { .. } => 0,
        Edit::RemoveStep { .. } | Edit::RemoveWorker { .. } => 2,
        Edit::ChangeAuthority { .. }
        | Edit::ReplaceStep { .. }
        | Edit::ChangeWorker { .. }
        | Edit::ChangeDedup { .. }
        | Edit::ChangeAcksFailures { .. } => 1,
    }
}

fn flags(mask: usize, n: usize) -> Vec<bool> {
    (0..n).map(|i| mask & (1 << i) != 0).collect()
}

/// Full verification of every design, on all cores, in input order.
fn verify_all(p: &Problem, designs: &[Protocol]) -> Vec<CandidateReport> {
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(16)
        .min(designs.len().max(1));
    let next = AtomicUsize::new(0);
    let mut out: Vec<Option<CandidateReport>> = (0..designs.len()).map(|_| None).collect();
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= designs.len() {
                            break done;
                        }
                        done.push((i, verify(p, &designs[i])));
                    }
                })
            })
            .collect();
        for h in handles {
            for (i, r) in h.join().expect("verification thread") {
                out[i] = Some(r);
            }
        }
    });
    out.into_iter()
        .map(|r| r.expect("every design verified"))
        .collect()
}

/// The default target of a migration: the closest verified repair of `from`, or else the
/// closest conditional one, with how it was chosen.
pub fn closest_repair(
    p: &Problem,
    from: &Protocol,
    ctl: &Control,
) -> Result<(Protocol, String), String> {
    let r = repair_ctl(p, from, 0, ctl).ok_or("cancelled")?;
    if r.outcome == RepairOutcome::AlreadyVerified {
        return Err("the current design is verified: there is nothing to repair".into());
    }
    let (pool, kind) = if r.verified.is_empty() {
        (&r.conditional, "conditional")
    } else {
        (&r.verified, "verified")
    };
    let first = pool
        .first()
        .ok_or("no admissible design in the repair search space")?;
    let tied = pool.iter().filter(|x| x.distance == first.distance).count();
    Ok((
        first.report.protocol.clone(),
        format!(
            "closest {kind} repair, {} change(s); {tied} at that distance",
            first.distance
        ),
    ))
}

/// Finds (or checks) an order of the changes from `from` to `to`. `order` lists the
/// change numbers (1-based, as in the report's `changes`) to check one given order.
pub fn migrate(
    p: &Problem,
    from: &Protocol,
    to: &Protocol,
    target_source: &str,
    order: Option<&[usize]>,
) -> Result<MigrationReport, String> {
    let diff = Diff::between(from, to);
    let n = diff.len();
    if n > MAX_MIGRATION_CHANGES {
        return Err(format!(
            "the migration has {n} changes; at most {MAX_MIGRATION_CHANGES} are explored \
             (every combination is verified): split it into stages"
        ));
    }
    if let Some(o) = order {
        let mut sorted = o.to_vec();
        sorted.sort_unstable();
        if sorted != (1..=n).collect::<Vec<_>>() {
            return Err(format!(
                "the order must list each change from 1 to {n} exactly once"
            ));
        }
    }
    let edits = diff.edits();
    let count = 1usize << n;
    let designs: Vec<Protocol> = (0..count).map(|m| diff.apply(&flags(m, n))).collect();
    let reports = verify_all(p, &designs);
    let statuses: Vec<Status> = reports.iter().map(|r| status(p, r)).collect();
    let universe: BTreeSet<String> = statuses
        .iter()
        .flat_map(|s| s.checked.iter().cloned())
        .collect();
    let established: Vec<BTreeSet<String>> = statuses
        .iter()
        .map(|s| {
            universe
                .iter()
                .filter(|c| !s.broken.contains(*c) && !s.unknown.contains(*c))
                .cloned()
                .collect()
        })
        .collect();
    let lost = |a: usize, b: usize| -> Vec<String> {
        established[a]
            .difference(&established[b])
            .cloned()
            .collect()
    };
    let state = |m: usize| DesignState {
        applied: (0..n)
            .filter(|i| m & (1 << i) != 0)
            .map(|i| i + 1)
            .collect(),
        signature: reports[m].signature.clone(),
        verdict: reports[m].verdict,
        broken: statuses[m].broken.iter().cloned().collect(),
        unknown: statuses[m].unknown.iter().cloned().collect(),
    };
    let walk = |order: &[usize]| -> Vec<MigrationStep> {
        let mut m = 0usize;
        let mut steps = Vec::new();
        for &c in order {
            let next = m | (1 << (c - 1));
            let breaks = lost(m, next);
            let evidence = breaks.first().and_then(|code| {
                reports[next]
                    .properties
                    .iter()
                    .find(|prop| prop.id.code() == code.as_str())
                    .map(|prop| prop.detail.clone())
                    .or_else(|| {
                        reports[next]
                            .capabilities
                            .iter()
                            .find(|cap| *code == format!("capability {}", cap.capability.label()))
                            .map(|cap| {
                                format!("needed for {}, declared unavailable", cap.needed_for)
                            })
                    })
                    .or_else(|| {
                        (code == ALLOWED_AUTHORITY).then(|| {
                            format!(
                                "authority '{}' is not allowed by the problem",
                                reports[next].protocol.authority.label()
                            )
                        })
                    })
            });
            steps.push(MigrationStep {
                change: c,
                edit: edits[c - 1].clone(),
                state: state(next),
                fixes: lost(next, m),
                breaks,
                evidence,
            });
            m = next;
        }
        steps
    };

    let mut report = MigrationReport {
        engine_version: ENGINE_VERSION.into(),
        problem: p.clone(),
        target_source: target_source.into(),
        start: state(0),
        target: state(count - 1),
        changes: edits.clone(),
        outcome: MigrationOutcome::NothingToMigrate,
        steps: Vec::new(),
        regressions: 0,
        safe_order: None,
        unsafe_first: Vec::new(),
        designs_verified: count,
    };
    if n == 0 {
        return Ok(report);
    }

    // best[m]: (regressions, unestablished items along the way, order as (phase, change))
    // to reach the design with exactly the changes of `m`, over every order of them.
    type Cost = (usize, usize, Vec<(u8, usize)>);
    let mut best: Vec<Option<Cost>> = vec![None; count];
    best[0] = Some((0, 0, Vec::new()));
    let mut masks: Vec<usize> = (0..count).collect();
    masks.sort_by_key(|m| m.count_ones());
    for &m in &masks {
        let Some((regressions, area, path)) = best[m].clone() else {
            continue;
        };
        for (c, edit) in edits.iter().enumerate() {
            if m & (1 << c) != 0 {
                continue;
            }
            let next = m | (1 << c);
            let mut order = path.clone();
            order.push((phase(edit), c + 1));
            let candidate = (
                regressions + lost(m, next).len(),
                area + universe.len() - established[next].len(),
                order,
            );
            if best[next].as_ref().is_none_or(|b| candidate < *b) {
                best[next] = Some(candidate);
            }
        }
    }
    let (fewest, _, path) = best[count - 1].clone().expect("the target is reachable");
    let found: Vec<usize> = path.into_iter().map(|(_, c)| c).collect();

    report.unsafe_first = (0..n)
        .filter_map(|c| {
            let breaks = lost(0, 1 << c);
            (!breaks.is_empty()).then(|| UnsafeFirst {
                change: c + 1,
                edit: edits[c].clone(),
                breaks,
            })
        })
        .collect();
    match order {
        Some(given) => {
            report.steps = walk(given);
            report.regressions = report.steps.iter().map(|s| s.breaks.len()).sum();
            if report.regressions == 0 {
                report.outcome = MigrationOutcome::GivenOrderSafe;
            } else {
                report.outcome = MigrationOutcome::GivenOrderRejected;
                report.safe_order = (fewest == 0).then_some(found);
            }
        }
        None => {
            report.steps = walk(&found);
            report.regressions = fewest;
            report.outcome = if fewest == 0 {
                MigrationOutcome::SafeOrder
            } else {
                MigrationOutcome::OnlyWithRegressions
            };
        }
    }
    Ok(report)
}

fn state_line(s: &DesignState) -> String {
    let mut line = s.verdict.label().to_string();
    if !s.broken.is_empty() {
        line.push_str(&format!("; broken: {}", s.broken.join(", ")));
    }
    if !s.unknown.is_empty() {
        line.push_str(&format!("; unknown: {}", s.unknown.join(", ")));
    }
    line
}

fn numbers(order: &[usize]) -> String {
    order
        .iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Plain-text report.
pub fn render_text(r: &MigrationReport) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Problem : {}", r.problem.name);
    let _ = writeln!(out, "Engine  : {}", r.engine_version);
    let _ = writeln!(out, "From    : {}", r.start.signature);
    let _ = writeln!(out, "          {}", state_line(&r.start));
    let _ = writeln!(out, "To      : {}", r.target.signature);
    let _ = writeln!(
        out,
        "          {} ({})",
        state_line(&r.target),
        r.target_source
    );
    if r.outcome == MigrationOutcome::NothingToMigrate {
        let _ = writeln!(out, "\nNothing to migrate: the two designs are identical.");
        return out;
    }
    let _ = writeln!(
        out,
        "Changes : {} ({} designs verified, one per combination of changes)",
        r.changes.len(),
        r.designs_verified
    );
    for (i, e) in r.changes.iter().enumerate() {
        let _ = writeln!(out, "  {}. {}", i + 1, e.describe());
    }
    let order: Vec<usize> = r.steps.iter().map(|s| s.change).collect();
    let _ = writeln!(out);
    let _ = match r.outcome {
        MigrationOutcome::SafeOrder => writeln!(
            out,
            "Safe order: {} (no step breaks what held before it)",
            numbers(&order)
        ),
        MigrationOutcome::OnlyWithRegressions => writeln!(
            out,
            "No safe order: every order breaks something on the way. Least harmful: {} ({} regression(s))",
            numbers(&order),
            r.regressions
        ),
        MigrationOutcome::GivenOrderSafe => {
            writeln!(out, "Order checked: {}: safe", numbers(&order))
        }
        MigrationOutcome::GivenOrderRejected => writeln!(
            out,
            "Order checked: {}: REJECTED ({} regression(s))",
            numbers(&order),
            r.regressions
        ),
        MigrationOutcome::NothingToMigrate => Ok(()),
    };
    let _ = writeln!(out, "  start               {}", state_line(&r.start));
    for (i, s) in r.steps.iter().enumerate() {
        let _ = writeln!(
            out,
            "  step {} (change {})  {}",
            i + 1,
            s.change,
            state_line(&s.state)
        );
        let _ = writeln!(out, "      {}", s.edit.describe());
        if !s.fixes.is_empty() {
            let _ = writeln!(out, "      fixes : {}", s.fixes.join(", "));
        }
        if !s.breaks.is_empty() {
            let _ = writeln!(out, "      BREAKS: {}", s.breaks.join(", "));
            if let Some(e) = &s.evidence {
                let _ = writeln!(out, "      why   : {e}");
            }
        }
    }
    if let Some(safe) = &r.safe_order {
        let _ = writeln!(out, "\nSafe order instead: {}", numbers(safe));
    }
    if !r.unsafe_first.is_empty() {
        let _ = writeln!(out, "\nCannot go first:");
        for u in &r.unsafe_first {
            let _ = writeln!(
                out,
                "  change {} ({}): breaks {}",
                u.change,
                u.edit.describe(),
                u.breaks.join(", ")
            );
        }
    }
    let _ = writeln!(out, "\nScope   : {SCOPE}");
    out
}
