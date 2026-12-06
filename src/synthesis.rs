//! Bounded candidate synthesis (FR-03).
//!
//! Candidates are composed bottom-up from the primitive vocabulary: every request-path
//! sequence of up to `max_steps` atomic steps, for every allowed authority, crossed with
//! every combination of background workers (at most one variant per worker kind) and
//! consumer deduplication tactic. Structurally impossible or dead combinations are
//! pruned with an explicit rule and reason; capability conflicts are pruned against the
//! problem's declarations. Every remaining candidate is verified.
//!
//! This module deliberately knows no pattern names: classification happens afterwards,
//! in `recognize.rs`, and never influences which candidates are admissible.

use crate::protocol::{Dedup, Protocol, Step, Worker};
use crate::spec::{Authority, Problem, Tri};
use serde::Serialize;
use std::collections::BTreeMap;

/// All request-path step variants, in a fixed order (determinism).
pub fn step_vocabulary() -> Vec<Step> {
    let mut v = vec![Step::ReadCheck];
    for bits in 0..16u8 {
        v.push(Step::DbCommit {
            check: bits & 1 != 0,
            effect: bits & 2 != 0,
            outbox: bits & 4 != 0,
            history: bits & 8 != 0,
        });
    }
    v.push(Step::Append { guard: false });
    v.push(Step::Append { guard: true });
    v.push(Step::Publish);
    v.push(Step::Stage);
    v.push(Step::Release);
    v
}

/// Worker kinds; a candidate holds at most one variant of each kind.
fn worker_kinds() -> Vec<Vec<Option<Worker>>> {
    vec![
        vec![None, Some(Worker::OutboxRelay)],
        vec![
            None,
            Some(Worker::OutboxCleanup { require_sent: true }),
            Some(Worker::OutboxCleanup {
                require_sent: false,
            }),
        ],
        vec![None, Some(Worker::Projector)],
        vec![
            None,
            Some(Worker::LogExpiry {
                require_projected: true,
            }),
            Some(Worker::LogExpiry {
                require_projected: false,
            }),
        ],
        vec![None, Some(Worker::HistoryRelay)],
        vec![
            None,
            Some(Worker::HistoryExpiry {
                require_published: true,
            }),
            Some(Worker::HistoryExpiry {
                require_published: false,
            }),
        ],
        vec![
            None,
            Some(Worker::Resolver { fence: true }),
            Some(Worker::Resolver { fence: false }),
        ],
    ]
}

pub fn step_code(s: &Step) -> String {
    match *s {
        Step::ReadCheck => "R".into(),
        Step::DbCommit {
            check,
            effect,
            outbox,
            history,
        } => {
            let mut c = String::from("C.");
            for (on, ch) in [(check, 'c'), (effect, 'e'), (outbox, 'o'), (history, 'h')] {
                if on {
                    c.push(ch);
                }
            }
            c
        }
        Step::Append { guard } => if guard { "Ag" } else { "A" }.into(),
        Step::Publish => "P".into(),
        Step::Stage => "S".into(),
        Step::Release => "L".into(),
    }
}

pub fn worker_code(w: &Worker) -> &'static str {
    match *w {
        Worker::OutboxRelay => "orelay",
        Worker::OutboxCleanup { require_sent: true } => "oexp+",
        Worker::OutboxCleanup {
            require_sent: false,
        } => "oexp!",
        Worker::Projector => "proj",
        Worker::LogExpiry {
            require_projected: true,
        } => "lexp+",
        Worker::LogExpiry {
            require_projected: false,
        } => "lexp!",
        Worker::HistoryRelay => "hrelay",
        Worker::HistoryExpiry {
            require_published: true,
        } => "hexp+",
        Worker::HistoryExpiry {
            require_published: false,
        } => "hexp!",
        Worker::Resolver { fence: true } => "res+",
        Worker::Resolver { fence: false } => "res!",
    }
}

/// Stable structural identifier, e.g. `db:C.ceo|orelay|dedup`.
pub fn candidate_id(
    authority: Authority,
    steps: &[Step],
    workers: &[Worker],
    dedup: Dedup,
) -> String {
    let a = match authority {
        Authority::Database => "db",
        Authority::Broker => "br",
    };
    let s: Vec<String> = steps.iter().map(step_code).collect();
    let w: Vec<&str> = workers.iter().map(worker_code).collect();
    let d = match dedup {
        Dedup::Atomic => "dedup",
        Dedup::None => "nodedup",
    };
    format!(
        "{a}:{}|{}|{d}",
        s.join(">"),
        if w.is_empty() {
            "-".into()
        } else {
            w.join(",")
        }
    )
}

fn same_kind(a: &Step, b: &Step) -> bool {
    std::mem::discriminant(a) == std::mem::discriminant(b)
}

/// Index of the step that commits the authoritative decision, if any.
pub fn commit_point(authority: Authority, steps: &[Step]) -> Option<usize> {
    steps.iter().position(|s| {
        matches!(
            (authority, s),
            (Authority::Database, Step::DbCommit { .. }) | (Authority::Broker, Step::Append { .. })
        )
    })
}

/// A structural pruning rule that fired, with its explanation.
pub struct Prune {
    pub rule: &'static str,
    pub reason: String,
}

fn prune(rule: &'static str, reason: impl Into<String>) -> Result<(), Prune> {
    Err(Prune {
        rule,
        reason: reason.into(),
    })
}

/// Structural rules on the request path. Each rule removes designs that are impossible,
/// dead or redundant by construction — never designs that are merely unsafe; those are
/// left for the verifier so that their counterexamples stay inspectable.
pub fn check_steps(authority: Authority, steps: &[Step]) -> Result<(), Prune> {
    for (i, a) in steps.iter().enumerate() {
        if steps[i + 1..].iter().any(|b| same_kind(a, b)) {
            return prune(
                "S01 repeated-primitive",
                "the same primitive appears twice on the request path; retries already reuse the operation id",
            );
        }
    }
    let Some(cp) = commit_point(authority, steps) else {
        return prune(
            "S02 no-commit-point",
            match authority {
                Authority::Database => {
                    "database authority needs a DB_COMMIT to make the decision durable"
                }
                Authority::Broker => {
                    "broker authority needs an APPEND to make the decision durable"
                }
            },
        );
    };
    for (i, s) in steps.iter().enumerate() {
        match (authority, *s) {
            (Authority::Database, Step::Append { .. }) => {
                return prune(
                    "S03 append-without-broker-authority",
                    "APPEND records an authoritative decision; with database authority it adds nothing beyond PUBLISH",
                );
            }
            (
                _,
                Step::DbCommit {
                    effect: false,
                    outbox: false,
                    history: false,
                    ..
                },
            ) => {
                return prune("S04 empty-transaction", "DB_COMMIT writes nothing");
            }
            (Authority::Broker, Step::DbCommit { check: true, .. }) => {
                return prune(
                    "S05 check-outside-authority",
                    "an invariant check only constrains the decision at the authoritative commit point",
                );
            }
            (
                Authority::Broker,
                Step::DbCommit {
                    outbox, history, ..
                },
            ) if outbox || history => {
                return prune(
                    "S06 republication-after-append",
                    "with broker authority the event is already visible through APPEND",
                );
            }
            (Authority::Broker, Step::Publish | Step::Stage | Step::Release) => {
                return prune(
                    "S06 republication-after-append",
                    "with broker authority the event is already visible through APPEND",
                );
            }
            (_, Step::ReadCheck) => {
                if i != 0 {
                    return prune(
                        "S07 misplaced-authorization",
                        "AUTHORIZE (unlocked read) only makes sense before the commit point",
                    );
                }
                let rechecks = match steps[cp] {
                    Step::DbCommit { check, .. } => check,
                    Step::Append { guard } => guard,
                    _ => false,
                };
                if rechecks {
                    return prune(
                        "S08 redundant-authorization",
                        "the commit point already re-validates the invariant atomically",
                    );
                }
            }
            (_, Step::Release) => {
                let staged_before = steps[..i].iter().any(|x| matches!(x, Step::Stage));
                if !staged_before {
                    return prune(
                        "S09 release-without-stage",
                        "RELEASE needs an earlier STAGE",
                    );
                }
                if i < cp {
                    return prune(
                        "S10 release-before-commit",
                        "RELEASE needs commit evidence, which cannot exist before the commit point",
                    );
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Data-flow rules on workers: a worker needs its input to exist, and durable recovery
/// data needs a reader.
pub fn check_workers(steps: &[Step], workers: &[Worker]) -> Result<(), Prune> {
    let writes = |f: fn(&Step) -> bool| steps.iter().any(f);
    let outbox = writes(|s| matches!(s, Step::DbCommit { outbox: true, .. }));
    let history = writes(|s| matches!(s, Step::DbCommit { history: true, .. }));
    let log = writes(|s| matches!(s, Step::Append { .. }));
    let staged = writes(|s| matches!(s, Step::Stage));
    let released_in_path = writes(|s| matches!(s, Step::Release));
    let sync_effect = writes(|s| matches!(s, Step::DbCommit { effect: true, .. }));
    let has = |pred: fn(&Worker) -> bool| workers.iter().any(pred);

    for w in workers {
        let input = match w {
            Worker::OutboxRelay | Worker::OutboxCleanup { .. } => outbox,
            Worker::Projector | Worker::LogExpiry { .. } => log,
            Worker::HistoryRelay | Worker::HistoryExpiry { .. } => history,
            Worker::Resolver { .. } => staged,
        };
        if !input {
            return prune(
                "W1 worker-without-input",
                "a worker has nothing to process: no request-path step writes its input",
            );
        }
    }
    if outbox && !has(|w| matches!(w, Worker::OutboxRelay)) {
        return prune(
            "W2 unread-record",
            "a durable event record is written but nothing ever reads it",
        );
    }
    if history && !has(|w| matches!(w, Worker::HistoryRelay)) {
        return prune(
            "W2 unread-record",
            "change history is retained but nothing ever reads it",
        );
    }
    if has(|w| {
        matches!(
            w,
            Worker::LogExpiry {
                require_projected: true
            }
        )
    }) && !has(|w| matches!(w, Worker::Projector))
        && !sync_effect
    {
        return prune(
            "W3 expiry-never-fires",
            "log expiry waits for a projection that nothing performs",
        );
    }
    if staged && !released_in_path && !has(|w| matches!(w, Worker::Resolver { .. })) {
        return prune(
            "W4 staged-never-visible",
            "a staged event is never released or resolved",
        );
    }
    Ok(())
}

type Stats = BTreeMap<(String, String), (usize, String)>;

fn add_stat(stats: &mut Stats, pr: Prune, example: String, n: usize) {
    let e = stats
        .entry((pr.rule.to_string(), pr.reason))
        .or_insert((0, example));
    e.0 += n;
}

fn level_of(rule: &str) -> &'static str {
    match rule.as_bytes().first() {
        Some(b'S') => "request path",
        Some(b'W') => "workers",
        _ => "admission",
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PruneStat {
    /// "request path" (counts sequences) or "workers" / "admission" (count combinations).
    pub level: String,
    pub rule: String,
    pub reason: String,
    pub count: usize,
    pub example: String,
}

pub struct Enumeration {
    pub candidates: Vec<Protocol>,
    pub pruned: Vec<PruneStat>,
    /// Request-path sequences considered, per authority.
    pub sequences_considered: usize,
    pub sequences_pruned: usize,
    /// (sequence, workers, dedup) combinations built from surviving sequences.
    pub combinations_considered: usize,
    /// True if `max_candidates` cut the enumeration short.
    pub truncated: bool,
}

/// Enumerates candidates. With `respect_problem = false`, authority and capability
/// declarations are ignored (used for conflict analysis).
pub fn enumerate(p: &Problem, authorities: &[Authority], respect_problem: bool) -> Enumeration {
    let vocab = step_vocabulary();
    let mut sequences: Vec<Vec<Step>> = Vec::new();
    let mut frontier: Vec<Vec<Step>> = vec![Vec::new()];
    for _ in 0..p.limits.max_steps {
        let mut next = Vec::new();
        for seq in &frontier {
            for s in &vocab {
                let mut n = seq.clone();
                n.push(*s);
                next.push(n);
            }
        }
        sequences.extend(next.iter().cloned());
        frontier = next;
    }

    let mut stats: Stats = BTreeMap::new();
    let mut candidates = Vec::new();
    let mut sequences_considered = 0usize;
    let mut sequences_pruned = 0usize;
    let mut combinations_considered = 0usize;
    let mut truncated = false;

    let kinds = worker_kinds();
    let mut worker_sets: Vec<Vec<Worker>> = vec![Vec::new()];
    for kind in &kinds {
        let mut next = Vec::new();
        for set in &worker_sets {
            for opt in kind {
                let mut n = set.clone();
                if let Some(w) = opt {
                    n.push(*w);
                }
                next.push(n);
            }
        }
        worker_sets = next;
    }

    'outer: for &authority in authorities {
        for steps in &sequences {
            sequences_considered += 1;
            if let Err(pr) = check_steps(authority, steps) {
                sequences_pruned += 1;
                let a = match authority {
                    Authority::Database => "db",
                    Authority::Broker => "br",
                };
                let code: Vec<String> = steps.iter().map(step_code).collect();
                add_stat(&mut stats, pr, format!("{a}:{}", code.join(">")), 1);
                continue;
            }
            for workers in &worker_sets {
                for dedup in [Dedup::None, Dedup::Atomic] {
                    combinations_considered += 1;
                    let id = candidate_id(authority, steps, workers, dedup);
                    if let Err(pr) = check_workers(steps, workers) {
                        add_stat(&mut stats, pr, id, 1);
                        continue;
                    }
                    let proto = Protocol {
                        id: id.clone(),
                        name: "synthesized candidate".into(),
                        pattern: None,
                        authority,
                        steps: steps.clone(),
                        workers: workers.clone(),
                        dedup,
                        description:
                            "Composed by bounded enumeration over the primitive vocabulary.".into(),
                    };
                    if respect_problem {
                        if !p.allowed_authorities.contains(&authority) {
                            add_stat(
                                &mut stats,
                                Prune {
                                    rule: "C1 authority-not-allowed",
                                    reason: format!(
                                        "authority '{}' is not allowed",
                                        authority.label()
                                    ),
                                },
                                id,
                                1,
                            );
                            continue;
                        }
                        if let Some((c, why)) = proto
                            .required_capabilities()
                            .into_iter()
                            .find(|(c, _)| p.capability(*c) == Tri::No)
                        {
                            add_stat(
                                &mut stats,
                                Prune {
                                    rule: "C2 capability-unavailable",
                                    reason: format!(
                                        "requires {} (e.g. for {why}), declared unavailable",
                                        c.label()
                                    ),
                                },
                                id,
                                1,
                            );
                            continue;
                        }
                    }
                    if candidates.len() >= p.limits.max_candidates {
                        truncated = true;
                        break 'outer;
                    }
                    candidates.push(proto);
                }
            }
        }
    }

    let mut pruned: Vec<PruneStat> = stats
        .into_iter()
        .map(|((rule, reason), (count, example))| PruneStat {
            level: level_of(&rule).into(),
            rule,
            reason,
            count,
            example,
        })
        .collect();
    pruned.sort_by(|a, b| a.rule.cmp(&b.rule).then(b.count.cmp(&a.count)));
    Enumeration {
        candidates,
        pruned,
        sequences_considered,
        sequences_pruned,
        combinations_considered,
        truncated,
    }
}

/// `a` is a structural reduction of `b`: same authority, `a`'s steps are a subsequence
/// of `b`'s with each step using a subset of the flags, `a`'s workers are a subset of
/// `b`'s, and `a`'s dedup is no stronger.
pub fn is_reduction(a: &Protocol, b: &Protocol) -> bool {
    if a.authority != b.authority || a == b {
        return false;
    }
    if a.dedup == Dedup::Atomic && b.dedup == Dedup::None {
        return false;
    }
    if !a.workers.iter().all(|w| b.workers.contains(w)) {
        return false;
    }
    let mut j = 0;
    for s in &a.steps {
        while j < b.steps.len() && !step_le(s, &b.steps[j]) {
            j += 1;
        }
        if j == b.steps.len() {
            return false;
        }
        j += 1;
    }
    a.steps != b.steps || a.workers.len() < b.workers.len() || a.dedup != b.dedup
}

fn step_le(a: &Step, b: &Step) -> bool {
    match (*a, *b) {
        (
            Step::DbCommit {
                check: c1,
                effect: e1,
                outbox: o1,
                history: h1,
            },
            Step::DbCommit {
                check: c2,
                effect: e2,
                outbox: o2,
                history: h2,
            },
        ) => (!c1 || c2) && (!e1 || e2) && (!o1 || o2) && (!h1 || h2),
        (Step::Append { guard: g1 }, Step::Append { guard: g2 }) => !g1 || g2,
        (x, y) => x == y,
    }
}

/// Canonical position of a worker kind (the order used in candidate ids).
pub fn worker_rank(w: &Worker) -> usize {
    match w {
        Worker::OutboxRelay => 0,
        Worker::OutboxCleanup { .. } => 1,
        Worker::Projector => 2,
        Worker::LogExpiry { .. } => 3,
        Worker::HistoryRelay => 4,
        Worker::HistoryExpiry { .. } => 5,
        Worker::Resolver { .. } => 6,
    }
}
