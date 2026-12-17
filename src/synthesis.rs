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
            swallows_errors: false,
        });
    }
    v.push(Step::Append { guard: false });
    v.push(Step::Append { guard: true });
    v.push(Step::Publish);
    v.push(Step::Stage);
    v.push(Step::Release);
    v.push(Step::Journal { guard: false });
    v.push(Step::Journal { guard: true });
    v
}

/// Worker kinds; a candidate holds at most one variant of each kind. Each kind is
/// paired with the durable record it reads (its input).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Input {
    Outbox,
    Log,
    History,
    Staged,
    Journal,
}

/// Relay variants: unordered, ordered, ordered with replay from a recorded position.
fn relay_modes() -> impl Iterator<Item = (bool, bool)> {
    [(false, false), (true, false), (true, true)].into_iter()
}

fn worker_kinds() -> Vec<(Input, Vec<Worker>)> {
    let b = [false, true];
    vec![
        (
            Input::Outbox,
            relay_modes()
                .map(|(ordered, positional)| Worker::OutboxRelay {
                    ordered,
                    positional,
                    unconfirmed: false,
                    gives_up: false,
                    skips_aged: false,
                })
                .collect(),
        ),
        (
            Input::Outbox,
            vec![
                Worker::OutboxCleanup { require_sent: true },
                Worker::OutboxCleanup {
                    require_sent: false,
                },
            ],
        ),
        (Input::Log, vec![Worker::Projector]),
        (
            Input::Log,
            vec![
                Worker::LogExpiry {
                    require_projected: true,
                },
                Worker::LogExpiry {
                    require_projected: false,
                },
            ],
        ),
        (
            Input::History,
            relay_modes()
                .map(|(ordered, positional)| Worker::HistoryRelay {
                    ordered,
                    positional,
                })
                .collect(),
        ),
        (
            Input::History,
            vec![
                Worker::HistoryExpiry {
                    require_published: true,
                },
                Worker::HistoryExpiry {
                    require_published: false,
                },
            ],
        ),
        (
            Input::Staged,
            [true, false]
                .iter()
                .flat_map(|&fence| {
                    b.iter().map(move |&o| Worker::Resolver {
                        fence,
                        ordered: o,
                        wait: false,
                        cleanup: false,
                    })
                })
                .collect(),
        ),
        (Input::Journal, vec![Worker::JournalProjector]),
        (
            Input::Journal,
            b.iter()
                .flat_map(|&o| {
                    b.iter().map(move |&a| Worker::JournalRelay {
                        ordered: o,
                        after_projection: a,
                    })
                })
                .collect(),
        ),
        (
            Input::Journal,
            vec![
                Worker::JournalExpiry { require_done: true },
                Worker::JournalExpiry {
                    require_done: false,
                },
            ],
        ),
    ]
}

fn writes_input(steps: &[Step], i: Input) -> bool {
    steps.iter().any(|s| match i {
        Input::Outbox => matches!(s, Step::DbCommit { outbox: true, .. }),
        Input::History => matches!(s, Step::DbCommit { history: true, .. }),
        Input::Log => matches!(s, Step::Append { .. }),
        Input::Staged => matches!(s, Step::Stage),
        Input::Journal => matches!(s, Step::Journal { .. }),
    })
}

pub fn step_code(s: &Step) -> String {
    match *s {
        Step::ReadCheck => "R".into(),
        Step::DbCommit {
            check,
            effect,
            outbox,
            history,
            swallows_errors,
        } => {
            let mut c = String::from("C.");
            for (on, ch) in [(check, 'c'), (effect, 'e'), (outbox, 'o'), (history, 'h')] {
                if on {
                    c.push(ch);
                }
            }
            // A weaker commit, never synthesized.
            if swallows_errors {
                c.push('!');
            }
            c
        }
        Step::Append { guard } => if guard { "Ag" } else { "A" }.into(),
        Step::Publish => "P".into(),
        Step::Stage => "S".into(),
        Step::Release => "L".into(),
        Step::Journal { guard } => if guard { "Jg" } else { "J" }.into(),
        // Never synthesized: it only names a design given to Keel.
        Step::Dispatch => "D".into(),
    }
}

/// Short code of a worker; `#` marks an ordered (head-of-line) variant. The weaker relays,
/// never synthesized, add `!u` (unconfirmed), `!g` (gives up) and `!a` (skips aged rows).
pub fn worker_code(w: &Worker) -> String {
    let weaker = match *w {
        Worker::OutboxRelay {
            unconfirmed,
            gives_up,
            skips_aged,
            ..
        } => format!(
            "{}{}{}",
            if unconfirmed { "!u" } else { "" },
            if gives_up { "!g" } else { "" },
            if skips_aged { "!a" } else { "" }
        ),
        _ => String::new(),
    };
    format!("{}{weaker}", base_worker_code(w))
}

fn base_worker_code(w: &Worker) -> &'static str {
    match *w {
        Worker::OutboxRelay {
            ordered: false,
            positional: false,
            ..
        } => "orelay",
        Worker::OutboxRelay {
            ordered: true,
            positional: false,
            ..
        } => "orelay#",
        Worker::OutboxRelay {
            positional: true, ..
        } => "orelay@",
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
        Worker::HistoryRelay {
            ordered: false,
            positional: false,
        } => "hrelay",
        Worker::HistoryRelay {
            ordered: true,
            positional: false,
        } => "hrelay#",
        Worker::HistoryRelay {
            positional: true, ..
        } => "hrelay@",
        Worker::HistoryExpiry {
            require_published: true,
        } => "hexp+",
        Worker::HistoryExpiry {
            require_published: false,
        } => "hexp!",
        Worker::Resolver {
            fence: true,
            ordered: false,
            ..
        } => "res+",
        Worker::Resolver {
            fence: true,
            ordered: true,
            ..
        } => "res+#",
        Worker::Resolver {
            fence: false,
            ordered: false,
            ..
        } => "res!",
        Worker::Resolver {
            fence: false,
            ordered: true,
            ..
        } => "res!#",
        Worker::JournalProjector => "jproj",
        Worker::JournalRelay {
            ordered: false,
            after_projection: false,
        } => "jrelay",
        Worker::JournalRelay {
            ordered: true,
            after_projection: false,
        } => "jrelay#",
        Worker::JournalRelay {
            ordered: false,
            after_projection: true,
        } => "jrelay.d",
        Worker::JournalRelay {
            ordered: true,
            after_projection: true,
        } => "jrelay#.d",
        Worker::JournalExpiry { require_done: true } => "jexp+",
        Worker::JournalExpiry {
            require_done: false,
        } => "jexp!",
    }
}

fn authority_code(a: Authority) -> &'static str {
    match a {
        Authority::Database => "db",
        Authority::Broker => "br",
        Authority::Journal => "jr",
    }
}

/// Stable structural identifier, e.g. `db:C.ceo|orelay|dedup`.
pub fn candidate_id(
    authority: Authority,
    steps: &[Step],
    workers: &[Worker],
    dedup: Dedup,
) -> String {
    let a = authority_code(authority);
    let s: Vec<String> = steps.iter().map(step_code).collect();
    let w: Vec<String> = workers.iter().map(worker_code).collect();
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
            (Authority::Database, Step::DbCommit { .. })
                | (Authority::Broker, Step::Append { .. })
                | (Authority::Journal, Step::Journal { .. })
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
                Authority::Journal => {
                    "journal authority needs a JOURNAL append to make the decision durable"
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
            (Authority::Journal, Step::Append { .. }) => {
                return prune(
                    "S03 append-without-broker-authority",
                    "APPEND records an authoritative decision; with journal authority the journal relay already publishes",
                );
            }
            (Authority::Database | Authority::Broker, Step::Journal { .. }) => {
                return prune(
                    "S11 journal-without-journal-authority",
                    "a journal append records an authoritative decision; under another authority it is a second, competing record",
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
            (Authority::Broker | Authority::Journal, Step::DbCommit { check: true, .. }) => {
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
                    Step::Append { guard } | Step::Journal { guard } => guard,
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

/// Data-flow rules on workers: a worker needs its input to exist, durable recovery data
/// needs a reader, ordered variants only matter when ordering is required, and replay
/// from a recorded position only when convergence is.
pub fn check_workers(
    steps: &[Step],
    workers: &[Worker],
    ordering: bool,
    convergence: bool,
) -> Result<(), Prune> {
    let writes = |f: fn(&Step) -> bool| steps.iter().any(f);
    let outbox = writes_input(steps, Input::Outbox);
    let history = writes_input(steps, Input::History);
    let journal = writes_input(steps, Input::Journal);
    let staged = writes_input(steps, Input::Staged);
    let released_in_path = writes(|s| matches!(s, Step::Release));
    let sync_effect = writes(|s| matches!(s, Step::DbCommit { effect: true, .. }));
    let has = |pred: fn(&Worker) -> bool| workers.iter().any(pred);

    for w in workers {
        let input = match w {
            Worker::OutboxRelay { .. } | Worker::OutboxCleanup { .. } => outbox,
            Worker::Projector | Worker::LogExpiry { .. } => writes_input(steps, Input::Log),
            Worker::HistoryRelay { .. } | Worker::HistoryExpiry { .. } => history,
            Worker::Resolver { .. } => staged,
            Worker::JournalProjector
            | Worker::JournalRelay { .. }
            | Worker::JournalExpiry { .. } => journal,
        };
        if !input {
            return prune(
                "W1 worker-without-input",
                "a worker has nothing to process: no request-path step writes its input",
            );
        }
    }
    if !ordering && workers.iter().any(Worker::is_ordered) {
        return prune(
            "W5 ordering-not-required",
            "an ordered (head-of-line) worker only matters when per-aggregate ordering is required",
        );
    }
    // Under per-aggregate order alone, a positional relay behaves like the ordered one with
    // dedup, and is rejected by INV-10 without it; it only differs where LIV-04 is checked.
    if !convergence && workers.iter().any(Worker::is_positional) {
        return prune(
            "W7 convergence-not-required",
            "replay from a recorded position only matters when per-aggregate convergence is required",
        );
    }
    if outbox && !has(|w| matches!(w, Worker::OutboxRelay { .. })) {
        return prune(
            "W2 unread-record",
            "a durable event record is written but nothing ever reads it",
        );
    }
    if history && !has(|w| matches!(w, Worker::HistoryRelay { .. })) {
        return prune(
            "W2 unread-record",
            "change history is retained but nothing ever reads it",
        );
    }
    if journal && !has(|w| matches!(w, Worker::JournalProjector | Worker::JournalRelay { .. })) {
        return prune(
            "W2 unread-record",
            "journal entries are written but nothing ever reads them",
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
    if has(|w| matches!(w, Worker::JournalExpiry { require_done: true }))
        && (!has(|w| matches!(w, Worker::JournalRelay { .. }))
            || (!has(|w| matches!(w, Worker::JournalProjector)) && !sync_effect))
    {
        return prune(
            "W3 expiry-never-fires",
            "journal expiry waits for a projection and a publication checkpoint that nothing records",
        );
    }
    if has(|w| {
        matches!(
            w,
            Worker::JournalRelay {
                after_projection: true,
                ..
            }
        )
    }) && !has(|w| matches!(w, Worker::JournalProjector))
        && !sync_effect
    {
        return prune(
            "W6 relay-waits-forever",
            "the journal relay waits for a database effect that nothing writes",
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
    // Every worker set has at most one variant per kind (or none of that kind).
    let all_sets: usize = kinds.iter().map(|(_, v)| v.len() + 1).product();
    let ordering = p.requirements.tracks_order();
    let convergence = p.requirements.per_key_convergence;

    'outer: for &authority in authorities {
        for steps in &sequences {
            sequences_considered += 1;
            if let Err(pr) = check_steps(authority, steps) {
                sequences_pruned += 1;
                let code: Vec<String> = steps.iter().map(step_code).collect();
                add_stat(
                    &mut stats,
                    pr,
                    format!("{}:{}", authority_code(authority), code.join(">")),
                    1,
                );
                continue;
            }
            // Sets drawn only from kinds whose input this path writes are built; every
            // other set contains a worker without input (W1) and is counted, not built.
            let relevant: Vec<&Vec<Worker>> = kinds
                .iter()
                .filter(|(i, _)| writes_input(steps, *i))
                .map(|(_, v)| v)
                .collect();
            let mut worker_sets: Vec<Vec<Worker>> = vec![Vec::new()];
            for kind in &relevant {
                let mut next = Vec::new();
                for set in &worker_sets {
                    next.push(set.clone());
                    for w in kind.iter() {
                        let mut n = set.clone();
                        n.push(*w);
                        next.push(n);
                    }
                }
                worker_sets = next;
            }
            let without_input = all_sets - worker_sets.len();
            if without_input > 0 {
                combinations_considered += 2 * without_input;
                let (_, first) = kinds
                    .iter()
                    .find(|(i, _)| !writes_input(steps, *i))
                    .expect("some kind lacks input");
                add_stat(
                    &mut stats,
                    Prune {
                        rule: "W1 worker-without-input",
                        reason:
                            "a worker has nothing to process: no request-path step writes its input"
                                .into(),
                    },
                    candidate_id(authority, steps, &[first[0]], Dedup::None),
                    2 * without_input,
                );
            }
            for workers in &worker_sets {
                for dedup in [Dedup::None, Dedup::Atomic] {
                    combinations_considered += 1;
                    let id = candidate_id(authority, steps, workers, dedup);
                    if let Err(pr) = check_workers(steps, workers, ordering, convergence) {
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
                        acks_failures: false,
                        batched: Vec::new(),
                        outside_model: Vec::new(),
                        description:
                            "Composed by bounded enumeration over the primitive vocabulary.".into(),
                        evidence: Default::default(),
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
    if !a
        .workers
        .iter()
        .all(|w| b.workers.iter().any(|x| worker_le(w, x)))
    {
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
                swallows_errors: s1,
            },
            Step::DbCommit {
                check: c2,
                effect: e2,
                outbox: o2,
                history: h2,
                swallows_errors: s2,
            },
        ) => s1 == s2 && (!c1 || c2) && (!e1 || e2) && (!o1 || o2) && (!h1 || h2),
        (Step::Append { guard: g1 }, Step::Append { guard: g2 })
        | (Step::Journal { guard: g1 }, Step::Journal { guard: g2 }) => !g1 || g2,
        (x, y) => x == y,
    }
}

/// unordered < ordered < ordered with replay from a recorded position.
fn relay_rank(w: &Worker) -> u8 {
    if w.is_positional() {
        2
    } else {
        w.is_ordered() as u8
    }
}

/// `a` is `b` or a weaker variant of it (unordered vs ordered, publishing before vs
/// after projection).
fn worker_le(a: &Worker, b: &Worker) -> bool {
    match (*a, *b) {
        (
            Worker::OutboxRelay {
                unconfirmed: u1,
                gives_up: g1,
                skips_aged: s1,
                ..
            },
            Worker::OutboxRelay {
                unconfirmed: u2,
                gives_up: g2,
                skips_aged: s2,
                ..
            },
        ) => u1 == u2 && g1 == g2 && s1 == s2 && relay_rank(a) <= relay_rank(b),
        (Worker::HistoryRelay { .. }, Worker::HistoryRelay { .. }) => {
            relay_rank(a) <= relay_rank(b)
        }
        (
            Worker::Resolver {
                fence: f1,
                ordered: o1,
                wait: w1,
                cleanup: c1,
            },
            Worker::Resolver {
                fence: f2,
                ordered: o2,
                wait: w2,
                cleanup: c2,
            },
        ) => f1 == f2 && w1 == w2 && c1 == c2 && (!o1 || o2),
        (
            Worker::JournalRelay {
                ordered: o1,
                after_projection: a1,
            },
            Worker::JournalRelay {
                ordered: o2,
                after_projection: a2,
            },
        ) => (!o1 || o2) && (!a1 || a2),
        (x, y) => x == y,
    }
}

/// Canonical position of a worker kind (the order used in candidate ids).
pub fn worker_rank(w: &Worker) -> usize {
    match w {
        Worker::OutboxRelay { .. } => 0,
        Worker::OutboxCleanup { .. } => 1,
        Worker::Projector => 2,
        Worker::LogExpiry { .. } => 3,
        Worker::HistoryRelay { .. } => 4,
        Worker::HistoryExpiry { .. } => 5,
        Worker::Resolver { .. } => 6,
        Worker::JournalProjector => 7,
        Worker::JournalRelay { .. } => 8,
        Worker::JournalExpiry { .. } => 9,
    }
}
