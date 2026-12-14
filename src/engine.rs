//! Synthesis run: enumerate -> prune -> verify -> merge behavioural duplicates ->
//! minimal admissible designs -> structural recognition -> conflict analysis.

use crate::ENGINE_VERSION;
use crate::control::Control;
use crate::protocol::Protocol;
use crate::recognize::{Recognition, recognize};
use crate::spec::{Authority, Problem, Tri};
use crate::synthesis::{PruneStat, enumerate, is_reduction, step_vocabulary};
use crate::verify::{CandidateReport, Counterexample, Verdict, verify, verify_screening};
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// At least one candidate is verified within model scope.
    Solutions,
    /// No verified candidate, but some hold under unestablished assumptions.
    ConditionalOnly,
    /// No admissible candidate; see `conflicts`.
    NoValidSolution,
    /// Budgets were reached before a conclusion was possible, or the candidates that hold
    /// in the model are UNKNOWN (they rest on hypotheses the problem does not assert).
    Inconclusive,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SearchStats {
    pub authorities: Vec<Authority>,
    pub max_steps: usize,
    pub step_variants: usize,
    pub sequences_considered: usize,
    pub sequences_pruned: usize,
    pub combinations_considered: usize,
    pub combinations_pruned: usize,
    pub verified_models: usize,
    pub behavioural_duplicates: usize,
    pub distinct_models: usize,
    pub truncated: bool,
    /// True if the run was cancelled; results cover the candidates verified before.
    pub cancelled: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub verified: usize,
    pub conditional: usize,
    pub inconclusive: usize,
    /// Hold in the model, but rest on an exclusion Keel cannot model.
    pub unknown: usize,
    pub rejected: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CandidateSummary {
    pub id: String,
    pub verdict: Verdict,
    pub violated: Vec<String>,
    pub states: usize,
    pub minimal: bool,
    /// Set when this candidate's explored model is identical to an earlier candidate's.
    pub equivalent_to: Option<String>,
    pub recognition: Recognition,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Design {
    pub recognition: Recognition,
    /// Other candidates with an identical explored model.
    pub equivalents: Vec<String>,
    /// Verified candidates that strictly extend this one.
    pub extensions: usize,
    pub report: CandidateReport,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RejectionGroup {
    pub property: String,
    pub title: String,
    pub count: usize,
    pub example: CandidateReport,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Relaxation {
    /// Constraints that, relaxed together, would admit `example`.
    pub relax: Vec<String>,
    pub example: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SynthesisReport {
    pub engine_version: String,
    pub problem: Problem,
    pub outcome: Outcome,
    pub search: SearchStats,
    pub pruning: Vec<PruneStat>,
    pub counts: Counts,
    pub minimal_verified: Vec<Design>,
    pub minimal_conditional: Vec<Design>,
    pub rejections: Vec<RejectionGroup>,
    pub conflicts: Vec<Relaxation>,
    /// True if the conflict analysis hit its effort budget (relaxations may not be minimal).
    pub conflicts_bounded: bool,
    pub candidates: Vec<CandidateSummary>,
}

/// Verifies candidates on all cores; results are returned in input order.
pub fn verify_parallel(p: &Problem, protos: &[Protocol]) -> Vec<(CandidateReport, Option<u64>)> {
    verify_parallel_ctl(p, protos, &Control::default())
        .into_iter()
        .map(|r| r.expect("not cancelled"))
        .collect()
}

/// As `verify_parallel`, stopping early when cancelled: unfinished entries are `None`.
pub fn verify_parallel_ctl(
    p: &Problem,
    protos: &[Protocol],
    ctl: &Control,
) -> Vec<Option<(CandidateReport, Option<u64>)>> {
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(16)
        .min(protos.len().max(1));
    let next = AtomicUsize::new(0);
    let mut all: Vec<(usize, (CandidateReport, Option<u64>))> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut local = Vec::new();
                    loop {
                        if ctl.cancelled() {
                            break;
                        }
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= protos.len() {
                            break;
                        }
                        local.push((i, verify_screening(p, &protos[i])));
                        ctl.tick();
                    }
                    local
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("verifier thread panicked"))
            .collect()
    });
    let mut out: Vec<Option<(CandidateReport, Option<u64>)>> = vec![None; protos.len()];
    for (i, r) in all.drain(..) {
        out[i] = Some(r);
    }
    out
}

fn violated(r: &CandidateReport) -> Vec<String> {
    r.properties
        .iter()
        .filter(|x| x.verdict == Verdict::Rejected)
        .map(|x| x.id.code().to_string())
        .collect()
}

fn trace_len(r: &CandidateReport, code: &str) -> usize {
    r.properties
        .iter()
        .find(|x| x.id.code() == code)
        .and_then(|x| x.counterexample.as_ref())
        .map_or(usize::MAX, |c| match c {
            Counterexample::Safety { trace, .. } => trace.len(),
            Counterexample::Liveness { prefix, cycle, .. } => prefix.len() + cycle.len(),
        })
}

pub fn synthesize(p: &Problem) -> SynthesisReport {
    synthesize_ctl(p, &Control::default())
}

/// Synthesis with cancellation. A cancelled run reports the candidates verified so far
/// (`search.cancelled`), and never claims "no valid solution".
pub fn synthesize_ctl(p: &Problem, ctl: &Control) -> SynthesisReport {
    let authorities: Vec<Authority> = Authority::ALL
        .into_iter()
        .filter(|a| p.allowed_authorities.contains(a))
        .collect();
    let mut en = enumerate(p, &authorities, true);
    ctl.start_phase("verifying candidates", en.candidates.len());
    let raw = verify_parallel_ctl(p, &en.candidates, ctl);
    let cancelled = raw.iter().any(Option::is_none);
    let (kept, results): (Vec<Protocol>, Vec<(CandidateReport, Option<u64>)>) = en
        .candidates
        .drain(..)
        .zip(raw)
        .filter_map(|(c, r)| r.map(|r| (c, r)))
        .unzip();
    en.candidates = kept;

    // Behavioural duplicates: identical explored models.
    let mut first_by_fp: HashMap<u64, usize> = HashMap::new();
    let mut rep_of: Vec<usize> = Vec::with_capacity(results.len());
    for (i, (_, fp)) in results.iter().enumerate() {
        rep_of.push(match fp {
            Some(fp) => *first_by_fp.entry(*fp).or_insert(i),
            None => i,
        });
    }
    let is_rep = |i: usize| rep_of[i] == i;

    let verdict_of = |i: usize| results[i].0.verdict;
    let verified_ix: Vec<usize> = (0..results.len())
        .filter(|&i| verdict_of(i) == Verdict::Verified)
        .collect();
    let conditional_ix: Vec<usize> = (0..results.len())
        .filter(|&i| verdict_of(i) == Verdict::Conditional)
        .collect();

    let minimal_among = |set: &[usize]| -> Vec<usize> {
        set.iter()
            .copied()
            .filter(|&a| {
                !set.iter()
                    .any(|&b| is_reduction(&en.candidates[b], &en.candidates[a]))
            })
            .collect()
    };
    let minimal_verified: BTreeSet<usize> = minimal_among(&verified_ix).into_iter().collect();
    let minimal_conditional: BTreeSet<usize> = minimal_among(&conditional_ix).into_iter().collect();

    let design = |i: usize, pool: &[usize]| Design {
        recognition: recognize(&en.candidates[i]),
        equivalents: (0..results.len())
            .filter(|&j| j != i && rep_of[j] == rep_of[i])
            .map(|j| en.candidates[j].id.clone())
            .collect(),
        extensions: pool
            .iter()
            .filter(|&&b| is_reduction(&en.candidates[i], &en.candidates[b]))
            .count(),
        report: results[i].0.clone(),
    };
    let minimal_designs = |set: &BTreeSet<usize>, pool: &[usize]| -> Vec<Design> {
        set.iter()
            .copied()
            .filter(|&i| is_rep(i) || !set.contains(&rep_of[i]))
            .map(|i| design(i, pool))
            .collect()
    };

    let mut counts = Counts::default();
    let mut groups: Vec<(String, String, Vec<usize>)> = Vec::new();
    for i in (0..results.len()).filter(|&i| is_rep(i)) {
        let r = &results[i].0;
        match r.verdict {
            Verdict::Verified => counts.verified += 1,
            Verdict::Conditional => counts.conditional += 1,
            Verdict::Inconclusive | Verdict::NotEvaluated => counts.inconclusive += 1,
            Verdict::Unknown => counts.unknown += 1,
            Verdict::Rejected => {
                counts.rejected += 1;
                if let Some(first) = r.properties.iter().find(|x| x.verdict == Verdict::Rejected) {
                    let code = first.id.code().to_string();
                    match groups.iter_mut().find(|g| g.0 == code) {
                        Some(g) => g.2.push(i),
                        None => groups.push((code, first.title.clone(), vec![i])),
                    }
                }
            }
        }
    }
    groups.sort_by(|a, b| a.0.cmp(&b.0));
    let rejections = groups
        .into_iter()
        .map(|(code, title, members)| {
            let ex = *members
                .iter()
                .min_by_key(|&&i| (trace_len(&results[i].0, &code), i))
                .unwrap();
            RejectionGroup {
                property: code,
                title,
                count: members.len(),
                example: results[ex].0.clone(),
            }
        })
        .collect();

    let candidates: Vec<CandidateSummary> = (0..results.len())
        .map(|i| CandidateSummary {
            id: en.candidates[i].id.clone(),
            verdict: verdict_of(i),
            violated: violated(&results[i].0),
            states: results[i].0.exploration.states,
            minimal: minimal_verified.contains(&i) || minimal_conditional.contains(&i),
            equivalent_to: (!is_rep(i)).then(|| en.candidates[rep_of[i]].id.clone()),
            recognition: recognize(&en.candidates[i]),
        })
        .collect();

    let outcome = if counts.verified > 0 {
        Outcome::Solutions
    } else if counts.conditional > 0 {
        Outcome::ConditionalOnly
    } else if counts.inconclusive > 0 || counts.unknown > 0 || en.truncated || cancelled {
        Outcome::Inconclusive
    } else {
        Outcome::NoValidSolution
    };
    let (conflicts, conflicts_bounded) = if outcome == Outcome::NoValidSolution {
        conflict_analysis(p)
    } else {
        (Vec::new(), false)
    };

    let distinct = (0..results.len()).filter(|&i| is_rep(i)).count();
    SynthesisReport {
        engine_version: ENGINE_VERSION.into(),
        problem: p.clone(),
        outcome,
        search: SearchStats {
            authorities,
            max_steps: p.limits.max_steps,
            step_variants: step_vocabulary().len(),
            sequences_considered: en.sequences_considered,
            sequences_pruned: en.sequences_pruned,
            combinations_considered: en.combinations_considered,
            combinations_pruned: en
                .pruned
                .iter()
                .filter(|s| s.level != "request path")
                .map(|s| s.count)
                .sum(),
            verified_models: results.len(),
            behavioural_duplicates: results.len() - distinct,
            distinct_models: distinct,
            truncated: en.truncated,
            cancelled,
        },
        pruning: en.pruned,
        counts,
        minimal_verified: minimal_designs(&minimal_verified, &verified_ix),
        minimal_conditional: minimal_designs(&minimal_conditional, &conditional_ix),
        rejections,
        conflicts,
        conflicts_bounded,
        candidates,
    }
}

/// When nothing is admissible: synthesize again ignoring authority and capability
/// declarations and find minimal relaxations that would admit a design (AC-12).
///
/// A candidate's blocking set is the set of constraints that exclude it. Screening
/// gives exact sets for fully explored candidates and lower bounds for candidates
/// stopped at their first safety violation. A stopped candidate whose lower bound
/// already contains a known exact set cannot yield a smaller relaxation and is
/// skipped (sound); the others are fully verified, smallest bound first, within a
/// budget. Each reported relaxation is exact for its cited example.
fn conflict_analysis(p: &Problem) -> (Vec<Relaxation>, bool) {
    let en = enumerate(p, &Authority::ALL, false);
    let screened = verify_parallel(p, &en.candidates);

    let mut exact: Vec<(BTreeSet<String>, usize)> = Vec::new();
    let mut partial: Vec<(BTreeSet<String>, usize)> = Vec::new();
    for (i, (r, _)) in screened.iter().enumerate() {
        if r.verdict == Verdict::Inconclusive {
            continue;
        }
        let b = blocking(p, r);
        if r.exploration.stopped_at_violation {
            partial.push((b, i));
        } else if !b.is_empty() {
            exact.push((b, i));
        }
    }
    partial.sort_by(|a, b| a.0.len().cmp(&b.0.len()).then(a.1.cmp(&b.1)));

    let mut budget_exhausted = false;
    let mut checks = 0usize;
    let mut k = 0usize;
    while k < partial.len() {
        // Next batch: candidates not dominated by an exact set already known.
        let mut batch: Vec<usize> = Vec::new();
        while k < partial.len() && batch.len() < 64 {
            let (lb, i) = &partial[k];
            k += 1;
            if !exact.iter().any(|(e, _)| e.is_subset(lb)) {
                batch.push(*i);
            }
        }
        if batch.is_empty() {
            continue;
        }
        if checks + batch.len() > CONFLICT_FULL_CHECKS {
            budget_exhausted = true;
            break;
        }
        checks += batch.len();
        let protos: Vec<Protocol> = batch.iter().map(|&i| en.candidates[i].clone()).collect();
        for (r, &i) in verify_full_parallel(p, &protos).iter().zip(&batch) {
            if r.properties
                .iter()
                .any(|x| x.verdict == Verdict::Inconclusive)
            {
                continue;
            }
            let b = blocking(p, r);
            if !b.is_empty() {
                exact.push((b, i));
            }
        }
    }

    let mut minimal: Vec<(BTreeSet<String>, usize)> = Vec::new();
    for (set, i) in &exact {
        let dominated = exact.iter().any(|(b, _)| b != set && b.is_subset(set));
        if !dominated && !minimal.iter().any(|(m, _)| m == set) {
            minimal.push((set.clone(), *i));
        }
    }
    let mut out: Vec<Relaxation> = minimal
        .iter()
        .map(|(s, i)| Relaxation {
            relax: s.iter().cloned().collect(),
            example: en.candidates[*i].id.clone(),
            label: recognize(&en.candidates[*i]).label(),
        })
        .collect();
    out.sort_by(|a, b| {
        a.relax
            .len()
            .cmp(&b.relax.len())
            .then(a.relax.cmp(&b.relax))
    });
    out.truncate(10);
    (out, budget_exhausted)
}

const CONFLICT_FULL_CHECKS: usize = 1_000;

fn verify_full_parallel(p: &Problem, protos: &[Protocol]) -> Vec<CandidateReport> {
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(16);
    let next = AtomicUsize::new(0);
    let mut all: Vec<(usize, CandidateReport)> = std::thread::scope(|scope| {
        let hs: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut local = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= protos.len() {
                            break;
                        }
                        local.push((i, verify(p, &protos[i])));
                    }
                    local
                })
            })
            .collect();
        hs.into_iter()
            .flat_map(|h| h.join().expect("verifier thread panicked"))
            .collect()
    });
    all.sort_by_key(|(i, _)| *i);
    all.into_iter().map(|(_, r)| r).collect()
}

/// Constraints that exclude this candidate (complete only for a fully explored model).
fn blocking(p: &Problem, r: &CandidateReport) -> BTreeSet<String> {
    let mut block = BTreeSet::new();
    if !p.allowed_authorities.contains(&r.protocol.authority) {
        block.insert(format!(
            "allow authority '{}'",
            r.protocol.authority.label()
        ));
    }
    for c in &r.capabilities {
        if c.declared == Tri::No {
            block.insert(format!("make {} available", c.capability.label()));
        }
    }
    for x in &r.properties {
        if x.verdict == Verdict::Rejected {
            block.insert(format!("drop {} {}", x.id.code(), x.title));
        }
    }
    block
}

/// Finds a synthesized candidate by id (ignoring problem restrictions), for inspection.
pub fn find_candidate(p: &Problem, id: &str) -> Option<Protocol> {
    enumerate(p, &Authority::ALL, false)
        .candidates
        .into_iter()
        .find(|c| c.id == id)
}
