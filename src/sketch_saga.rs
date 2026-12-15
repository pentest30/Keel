//! Sketch synthesis, saga variant (`keel sketch --saga`): an experiment apart from the
//! catalogue, like `sketch.rs`, on another case.
//!
//! The case, described generically: a contract creation calls external system L, then
//! external system P, then commits the contract locally. When an attempt fails, its catch
//! block compensates. A retry job scans the transactions still Planned, makes at most N
//! attempts, then marks them Failed.
//!
//! Fixed: one transaction, already recorded Planned; the attempt `call(L); call(P); tx(B)`,
//! where `tx(B)` commits the contract with the ids of its two resources and marks the
//! transaction Complete, in one transaction; the retry job. The holes:
//!
//! - whether each call carries a key chosen by the caller (`call(L,key)`): the creation
//!   is then idempotent, and the resource can be found again by its key;
//! - whether the attempt records each resource's id in its own transaction right after
//!   the call (`tx(S:L)`): a later attempt resumes past a recorded call;
//! - which resources are compensated (`comp(L)`, `comp(P)`: a deletion), where (in the
//!   catch of a failed attempt, and/or by the retry job when it gives up), and whether
//!   the compensation owed is recorded (`tx(S:owe ...)`) and retried by the job until it
//!   succeeds, or tried once with its failure swallowed;
//! - whether a reconciliation runs: once the transaction is final, it compares L and P
//!   with the local state and deletes what no active contract holds.
//!
//! Faults, each at most `budget` times (2 by default): a crash of the service between any
//! two operations of an attempt (its catch does not run); a call refused (nothing
//! created); a call whose reply is lost (the resource is created, the caller sees an error
//! and gets no id); a deletion that fails (the resource stays).
//!
//! Attempts never overlap: the job picks a transaction only when no attempt runs on it.
//!
//! Every design's state graph is acyclic: attempts, faults and resources are bounded,
//! and every step moves one of them one way. Every run therefore ends, and the liveness
//! properties are checked on the states where runs end; `check` asserts the acyclicity.
//!
//! The outbox sketch's search (`sketch::search`) is not reused: its model, its stored
//! counterexamples and its fairness analysis are written for that sketch's components
//! (handler, scan, broker, consumer). The saga space is small, so the search here is
//! plain: smallest first, every design not skipped is checked in full.

use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::time::Instant;

/// The two external systems.
pub const L: usize = 0;
pub const P: usize = 1;
const SYS: [&str; 2] = ["L", "P"];
/// Compensations run in the reverse order of the calls.
const REVERSE: [usize; 2] = [P, L];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub struct Design {
    /// The call carries a key chosen by the caller: the creation is idempotent, and the
    /// resource can be found again by its key.
    pub key: [bool; 2],
    /// `tx(S:X)` right after the call: the resource's id is recorded locally, and a
    /// later attempt resumes past the call.
    pub record: [bool; 2],
    /// `comp(X)`: the resource is deleted when the creation fails.
    pub comp: [bool; 2],
    /// The compensation runs in the catch of each failed attempt.
    pub in_catch: bool,
    /// The compensation runs when the retry job gives up.
    pub at_give_up: bool,
    /// The compensation owed is recorded (`tx(S:owe ...)`) and the job retries it until
    /// it succeeds; otherwise it is tried once and its failure swallowed.
    pub persisted: bool,
    /// Once the transaction is final, a reconciliation compares L and P with the local
    /// state and deletes what no active contract holds.
    pub reconcile: bool,
}

impl Design {
    /// The design as described: calls before the commit, compensation in the catch,
    /// retry by scan, with the keys given.
    pub fn current(key: [bool; 2]) -> Design {
        Design {
            key,
            comp: [true, true],
            in_catch: true,
            ..Design::default()
        }
    }

    pub fn compensates(&self) -> bool {
        self.comp[L] || self.comp[P]
    }

    /// The number of primitive operations: `call(L)`, `call(P)` and `tx(B)`, plus each
    /// key, record, compensation, place a compensation runs, owed record and the
    /// reconciliation.
    pub fn size(&self) -> usize {
        let n = |b: bool| b as usize;
        let c = self.compensates();
        3 + n(self.key[L])
            + n(self.key[P])
            + n(self.record[L])
            + n(self.record[P])
            + n(self.comp[L])
            + n(self.comp[P])
            + n(c && self.in_catch)
            + n(c && self.at_give_up)
            + n(self.persisted)
            + n(self.reconcile)
    }

    pub fn code(&self) -> String {
        let mut attempt = Vec::new();
        for x in [L, P] {
            attempt.push(if self.key[x] {
                format!("call({},key)", SYS[x])
            } else {
                format!("call({})", SYS[x])
            });
            if self.record[x] {
                attempt.push(format!("tx(S:{})", SYS[x]));
            }
        }
        attempt.push("tx(B)".to_string());
        let comps: Vec<String> = REVERSE
            .iter()
            .filter(|&&x| self.comp[x])
            .map(|&x| format!("comp({})", SYS[x]))
            .collect();
        let comp = if self.persisted {
            format!("tx(S:owe {})", comps.join(", "))
        } else {
            comps.join("; ")
        };
        let catch = if self.compensates() && self.in_catch {
            comp.clone()
        } else {
            "-".to_string()
        };
        let give_up = if self.compensates() && self.at_give_up {
            format!("{comp}; tx(Failed)")
        } else {
            "tx(Failed)".to_string()
        };
        let mut s = format!(
            "attempt: {} | catch: {catch} | give-up: {give_up}",
            attempt.join("; ")
        );
        if self.reconcile {
            s.push_str(" | reconcile(L,P)");
        }
        s
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum Prop {
    /// Every resource created at L or P ends attached to an active contract, or deleted.
    NoOrphan,
    /// Every transaction ends Complete, its contract holding a live resource at L and at
    /// P, or Failed with no resource left at either.
    NoLoss,
    /// In every state, at most one live resource of the transaction at each system.
    AtMostOnce,
    /// A stricter reading of at-most-once, not checked by default: each system creates
    /// at most one resource for the transaction, even one deleted before the next.
    CreatedOnce,
}

impl Prop {
    pub fn code(self) -> &'static str {
        match self {
            Prop::NoOrphan => "no-orphan",
            Prop::NoLoss => "no-loss",
            Prop::AtMostOnce => "at-most-once",
            Prop::CreatedOnce => "created-once",
        }
    }

    pub fn parse(s: &str) -> Option<Prop> {
        ALL.into_iter()
            .chain([Prop::CreatedOnce])
            .find(|p| p.code() == s)
    }

    pub fn statement(self) -> &'static str {
        match self {
            Prop::NoOrphan => {
                "every resource created at L or P ends attached to an active contract, or deleted"
            }
            Prop::NoLoss => {
                "every transaction ends Complete, its contract holding a live resource at L and at P, or Failed with no resource left at either"
            }
            Prop::AtMostOnce => {
                "in every state, at most one live resource of the transaction at each external system"
            }
            Prop::CreatedOnce => {
                "each external system creates at most one resource for the transaction"
            }
        }
    }
}

pub const ALL: [Prop; 3] = [Prop::NoOrphan, Prop::NoLoss, Prop::AtMostOnce];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum Fault {
    /// The service crashes between two operations of an attempt; its catch does not run.
    Crash,
    /// A call is refused: nothing is created, the attempt fails.
    Refusal,
    /// A call's reply is lost: the resource is created, the attempt fails without its id.
    LostReply,
    /// A deletion fails: the resource stays.
    DeleteFails,
}

impl Fault {
    pub fn code(self) -> &'static str {
        match self {
            Fault::Crash => "crash",
            Fault::Refusal => "refusal",
            Fault::LostReply => "lost-reply",
            Fault::DeleteFails => "delete-fails",
        }
    }

    pub fn parse(s: &str) -> Option<Fault> {
        FAULTS.into_iter().find(|f| f.code() == s)
    }
}

pub const FAULTS: [Fault; 4] = [
    Fault::Crash,
    Fault::Refusal,
    Fault::LostReply,
    Fault::DeleteFails,
];

#[derive(Clone, Debug, Serialize)]
pub struct Config {
    /// N: the attempts the job makes before it gives up.
    pub attempts: u8,
    /// How many times each fault may happen in one run.
    pub budget: u8,
    pub faults: Vec<Fault>,
    /// Reading: the catch counts the attempt, last, so a crashed attempt is not counted.
    /// Otherwise the job counts an attempt when it starts it.
    pub count_in_catch: bool,
    /// Reading: a compensation deletes only a resource whose id it holds (from a reply or
    /// a record), even when the call has a key. Otherwise it finds a keyed resource by
    /// its key.
    pub comp_by_id: bool,
    /// The external systems accept a key on the call.
    pub keys: bool,
    pub props: Vec<Prop>,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            attempts: 2,
            // Two of each: with one, a deletion tried twice (in the catch, then at give-up)
            // always succeeds, and two attempts never both fail on refusals alone.
            budget: 2,
            faults: FAULTS.to_vec(),
            count_in_catch: false,
            comp_by_id: false,
            keys: true,
            props: ALL.to_vec(),
        }
    }
}

// ---------------------------------------------------------------------------
// Enumeration

fn pairs() -> [[bool; 2]; 4] {
    [[false, false], [true, false], [false, true], [true, true]]
}

/// No compensation, or a non-empty set of compensations, the places they run, and
/// whether what they owe is recorded.
fn compensations() -> Vec<Design> {
    let mut out = vec![Design::default()];
    for comp in [[true, false], [false, true], [true, true]] {
        for (in_catch, at_give_up) in [(true, false), (false, true), (true, true)] {
            for persisted in [false, true] {
                out.push(Design {
                    comp,
                    in_catch,
                    at_give_up,
                    persisted,
                    ..Design::default()
                });
            }
        }
    }
    out
}

/// Every design of the sketch under this configuration.
pub fn space(cfg: &Config) -> Vec<Design> {
    let keys: Vec<[bool; 2]> = if cfg.keys {
        pairs().to_vec()
    } else {
        vec![[false, false]]
    };
    let mut out = Vec::new();
    for &key in &keys {
        for record in pairs() {
            for c in compensations() {
                for reconcile in [false, true] {
                    out.push(Design {
                        key,
                        record,
                        reconcile,
                        ..c
                    });
                }
            }
        }
    }
    out
}

/// The designs one operation smaller, with what was removed. The calls and `tx(B)` stay.
pub fn deletions(d: &Design) -> Vec<(String, Design)> {
    let mut out = Vec::new();
    for x in [L, P] {
        if d.key[x] {
            let mut e = *d;
            e.key[x] = false;
            out.push((format!("the key on call({})", SYS[x]), e));
        }
    }
    for x in [L, P] {
        if d.record[x] {
            let mut e = *d;
            e.record[x] = false;
            out.push((format!("tx(S:{}), the record of its id", SYS[x]), e));
        }
    }
    for x in REVERSE {
        if d.comp[x] {
            let mut e = *d;
            e.comp[x] = false;
            if !e.compensates() {
                e.in_catch = false;
                e.at_give_up = false;
                e.persisted = false;
                out.push((format!("comp({}), the only compensation", SYS[x]), e));
            } else {
                out.push((format!("comp({})", SYS[x]), e));
            }
        }
    }
    if d.compensates() && d.in_catch && d.at_give_up {
        out.push((
            "the compensation in the catch".to_string(),
            Design {
                in_catch: false,
                ..*d
            },
        ));
        out.push((
            "the compensation at give-up".to_string(),
            Design {
                at_give_up: false,
                ..*d
            },
        ));
    }
    if d.persisted {
        out.push((
            "the owed record (compensations tried once)".to_string(),
            Design {
                persisted: false,
                ..*d
            },
        ));
    }
    if d.reconcile {
        out.push((
            "the reconciliation".to_string(),
            Design {
                reconcile: false,
                ..*d
            },
        ));
    }
    out
}

// ---------------------------------------------------------------------------
// Model

const IDLE: u8 = u8::MAX;
const NONE: u8 = u8::MAX;
/// An owed compensation that finds its resource by the key.
const BY_KEY: u8 = u8::MAX - 1;
/// Program counters from here on are steps of the catch.
const CATCH: u8 = 64;
/// Resources one system can see created: at most one per attempt, and one more per
/// crash when crashed attempts are not counted.
const MAXR: usize = 8;
const LIVE: u8 = 1;
const DELETED: u8 = 2;

const CRASH: usize = 0;
const REFUSAL: usize = 1;
const LOST: usize = 2;
const DELFAIL: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Phase {
    Planned,
    /// The job owes compensations before it marks the transaction Failed.
    Compensating,
    Complete,
    Failed,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct St {
    phase: Phase,
    /// Attempts counted.
    attempts: u8,
    /// The attempt in progress: IDLE, a step of its body, or CATCH + a step of its catch.
    pc: u8,
    /// In the attempt's memory: the resource it holds an id for, per system.
    held: [u8; 2],
    /// Recorded by `tx(S:X)`.
    recorded: [u8; 2],
    /// Compensations owed, per system: NONE, BY_KEY or a resource.
    owed: [u8; 2],
    /// Per system, per resource created: LIVE or DELETED.
    res: [[u8; MAXR]; 2],
    made: [u8; 2],
    /// The resources the committed contract holds.
    attached: [u8; 2],
    /// Faults left: crash, refusal, lost reply, failed deletion.
    left: [u8; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Call(usize),
    Record(usize),
    Commit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CStep {
    Comp(usize),
    Owe,
    Count,
}

/// What the model needs of a design and a configuration.
struct Model {
    n: u8,
    count_in_catch: bool,
    by_id: bool,
    left: [u8; 4],
    body: Vec<Step>,
    catch: Vec<CStep>,
}

impl Model {
    fn of(d: &Design, cfg: &Config) -> Model {
        let mut body = Vec::new();
        for x in [L, P] {
            body.push(Step::Call(x));
            if d.record[x] {
                body.push(Step::Record(x));
            }
        }
        body.push(Step::Commit);
        let mut catch = Vec::new();
        if d.compensates() && d.in_catch {
            if d.persisted {
                catch.push(CStep::Owe);
            } else {
                for x in REVERSE {
                    if d.comp[x] {
                        catch.push(CStep::Comp(x));
                    }
                }
            }
        }
        if cfg.count_in_catch {
            catch.push(CStep::Count);
        }
        let mut left = [0u8; 4];
        for f in &cfg.faults {
            left[*f as usize] = cfg.budget;
        }
        Model {
            n: cfg.attempts,
            count_in_catch: cfg.count_in_catch,
            by_id: cfg.comp_by_id,
            left,
            body,
            catch,
        }
    }

    fn initial(&self) -> St {
        St {
            phase: Phase::Planned,
            attempts: 0,
            pc: IDLE,
            held: [NONE; 2],
            recorded: [NONE; 2],
            owed: [NONE; 2],
            res: [[0; MAXR]; 2],
            made: [0; 2],
            attached: [NONE; 2],
            left: self.left,
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum CallOut {
    Created,
    /// A keyed call finds the resource created earlier.
    Existing,
    /// The id is recorded: the call is not made again.
    Resumed,
    Refused,
    /// Created, reply lost.
    Lost,
    /// A keyed call finds the resource, reply lost.
    LostExisting,
}

#[derive(Clone, Copy, Debug)]
enum Del {
    Deleted,
    Fails,
    /// No id, no key: nothing it can address.
    NoId,
    /// Nothing live to delete.
    Nothing,
}

#[derive(Clone, Copy, Debug)]
enum Act {
    Start(u8),
    Call(usize, CallOut, u8),
    Record(usize, u8),
    Commit([u8; 2]),
    CatchComp(usize, Del, u8),
    Owe([u8; 2]),
    Count(u8),
    Crash,
    /// The job runs an owed compensation; true when a failure stays owed.
    Owed(usize, Del, u8, bool),
    /// What the job owes when it gives up; whether it is recorded; whether the design
    /// compensates at give-up at all.
    GiveUp([u8; 2], bool, bool),
    MarkFailed,
    Reconcile(usize, Del, u8),
}

fn rname(x: usize, r: u8) -> String {
    format!("{}#{}", SYS[x], r + 1)
}

fn owed_text(owed: [u8; 2]) -> String {
    let parts: Vec<String> = REVERSE
        .iter()
        .filter(|&&x| owed[x] != NONE)
        .map(|&x| {
            if owed[x] == BY_KEY {
                format!("comp({}) by key", SYS[x])
            } else {
                format!("comp({})", rname(x, owed[x]))
            }
        })
        .collect();
    parts.join(", ")
}

impl Act {
    fn describe(self, d: &Design, m: &Model) -> String {
        match self {
            Act::Start(k) => {
                if m.count_in_catch {
                    format!(
                        "an attempt starts ({k} of {} counted so far, by the catches)",
                        m.n
                    )
                } else if k == 1 {
                    format!("the handler starts attempt 1 of {}", m.n)
                } else {
                    format!("the retry job starts attempt {k} of {}", m.n)
                }
            }
            Act::Call(x, out, r) => {
                let s = if d.key[x] {
                    format!("{},key", SYS[x])
                } else {
                    SYS[x].to_string()
                };
                match out {
                    CallOut::Created => format!("call({s}) creates {}", rname(x, r)),
                    CallOut::Existing => {
                        format!("call({s}) returns {}, created earlier", rname(x, r))
                    }
                    CallOut::Resumed => {
                        format!("call({s}) not made: {} is recorded", rname(x, r))
                    }
                    CallOut::Refused => {
                        format!("call({s}) REFUSED: nothing created, the attempt fails")
                    }
                    CallOut::Lost => format!(
                        "call({s}) creates {}, but the reply is LOST: the attempt fails without its id",
                        rname(x, r)
                    ),
                    CallOut::LostExisting => format!(
                        "call({s}) finds {}, but the reply is LOST: the attempt fails",
                        rname(x, r)
                    ),
                }
            }
            Act::Record(x, r) => format!("tx(S:{}) records {}", SYS[x], rname(x, r)),
            Act::Commit(a) => format!(
                "tx(B): the contract commits with {} and {}; the transaction is Complete",
                rname(L, a[L]),
                rname(P, a[P])
            ),
            Act::CatchComp(x, del, r) => {
                let s = SYS[x];
                match del {
                    Del::Deleted => format!("catch: comp({s}) deletes {}", rname(x, r)),
                    Del::Fails => format!(
                        "catch: comp({s}) FAILS: {} stays, the error is swallowed",
                        rname(x, r)
                    ),
                    Del::NoId => format!("catch: comp({s}): no id for {s}, deletes nothing"),
                    Del::Nothing => format!("catch: comp({s}): nothing live to delete"),
                }
            }
            Act::Owe(o) => {
                if o == [NONE; 2] {
                    "catch: tx(S:owe): no id to owe, records nothing".to_string()
                } else {
                    format!("catch: tx(S:owe) records {}", owed_text(o))
                }
            }
            Act::Count(k) => format!("catch: counts the attempt ({k} of {})", m.n),
            Act::Crash => {
                "CRASH of the service: the attempt stops, its catch does not run".to_string()
            }
            Act::Owed(x, del, r, keep) => {
                let s = SYS[x];
                let owed = if keep { "owed " } else { "" };
                match del {
                    Del::Deleted => format!("retry job: {owed}comp({s}) deletes {}", rname(x, r)),
                    Del::Fails if keep => format!(
                        "retry job: owed comp({s}) FAILS: {} stays, still owed",
                        rname(x, r)
                    ),
                    Del::Fails => format!(
                        "retry job: comp({s}) FAILS: {} stays, the error is swallowed",
                        rname(x, r)
                    ),
                    Del::NoId | Del::Nothing => {
                        format!("retry job: {owed}comp({s}): nothing live to delete")
                    }
                }
            }
            Act::GiveUp(o, persisted, wanted) => {
                let used = format!("retry job: {} of {} attempts used, gives up", m.n, m.n);
                if o != [NONE; 2] && persisted {
                    format!("{used}: tx(S:owe) records {}", owed_text(o))
                } else if o != [NONE; 2] {
                    format!("{used}: compensates once: {}", owed_text(o))
                } else if wanted {
                    format!(
                        "{used}: no key and no recorded id to compensate with: marks the transaction Failed"
                    )
                } else {
                    format!("{used}: marks the transaction Failed")
                }
            }
            Act::MarkFailed => "retry job: nothing owed: marks the transaction Failed".to_string(),
            Act::Reconcile(x, del, r) => match del {
                Del::Fails => format!(
                    "reconciliation: {} is held by no active contract; its deletion FAILS",
                    rname(x, r)
                ),
                _ => format!(
                    "reconciliation: {} is held by no active contract: deletes it",
                    rname(x, r)
                ),
            },
        }
    }
}

fn live(s: &St, x: usize) -> Option<u8> {
    (0..s.made[x]).find(|&r| s.res[x][r as usize] == LIVE)
}

fn lives(s: &St, x: usize) -> Vec<u8> {
    (0..s.made[x])
        .filter(|&r| s.res[x][r as usize] == LIVE)
        .collect()
}

fn create(t: &mut St, x: usize) -> u8 {
    let r = t.made[x];
    assert!(
        (r as usize) < MAXR,
        "more resources than the model holds at {}",
        SYS[x]
    );
    t.res[x][r as usize] = LIVE;
    t.made[x] += 1;
    r
}

fn delete(t: &mut St, x: usize, r: u8) {
    t.res[x][r as usize] = DELETED;
    if t.recorded[x] == r {
        t.recorded[x] = NONE;
    }
}

fn stop_attempt(t: &mut St) {
    t.pc = IDLE;
    t.held = [NONE; 2];
}

fn fail_attempt(t: &mut St, m: &Model) {
    if m.catch.is_empty() {
        stop_attempt(t);
    } else {
        t.pc = CATCH;
    }
}

fn after_catch_step(t: &mut St, m: &Model, i: usize) {
    if i + 1 == m.catch.len() {
        stop_attempt(t);
    } else {
        t.pc += 1;
    }
}

/// What a compensation in the catch can delete: the resource the attempt holds an id
/// for, or the one under the key.
fn catch_target(d: &Design, m: &Model, s: &St, x: usize) -> Result<u8, Del> {
    if s.held[x] != NONE {
        if s.res[x][s.held[x] as usize] == LIVE {
            Ok(s.held[x])
        } else {
            Err(Del::Nothing)
        }
    } else if d.key[x] && !m.by_id {
        live(s, x).ok_or(Del::Nothing)
    } else {
        Err(Del::NoId)
    }
}

fn delete_steps(
    s: &St,
    x: usize,
    target: Result<u8, Del>,
    keep_on_failure: bool,
    mk: &dyn Fn(Del, u8) -> Act,
    then: &dyn Fn(&mut St),
    out: &mut Vec<(Act, St)>,
) {
    match target {
        Ok(r) => {
            let mut t = s.clone();
            delete(&mut t, x, r);
            then(&mut t);
            out.push((mk(Del::Deleted, r), t));
            if s.left[DELFAIL] > 0 {
                let mut t = s.clone();
                t.left[DELFAIL] -= 1;
                if !keep_on_failure {
                    then(&mut t);
                }
                out.push((mk(Del::Fails, r), t));
            }
        }
        Err(why) => {
            let mut t = s.clone();
            then(&mut t);
            out.push((mk(why, NONE), t));
        }
    }
}

fn successors(d: &Design, m: &Model, s: &St, out: &mut Vec<(Act, St)>) {
    if s.pc != IDLE {
        if s.left[CRASH] > 0 {
            let mut t = s.clone();
            t.left[CRASH] -= 1;
            stop_attempt(&mut t);
            out.push((Act::Crash, t));
        }
        if s.pc < CATCH {
            body_step(d, m, s, out);
        } else {
            catch_step(d, m, s, out);
        }
        return;
    }
    match s.phase {
        Phase::Planned => {
            if let Some(x) = REVERSE.into_iter().find(|&x| s.owed[x] != NONE) {
                owed_step(d, s, x, out);
            } else if s.attempts < m.n {
                let mut t = s.clone();
                t.pc = 0;
                if !m.count_in_catch {
                    t.attempts += 1;
                }
                out.push((Act::Start(t.attempts), t));
            } else {
                let mut t = s.clone();
                if d.compensates() && d.at_give_up {
                    for x in [L, P] {
                        if d.comp[x] {
                            t.owed[x] = if d.key[x] && !m.by_id {
                                BY_KEY
                            } else if d.record[x] {
                                s.recorded[x]
                            } else {
                                NONE
                            };
                        }
                    }
                }
                t.phase = if t.owed == [NONE; 2] {
                    Phase::Failed
                } else {
                    Phase::Compensating
                };
                let wanted = d.compensates() && d.at_give_up;
                out.push((Act::GiveUp(t.owed, d.persisted, wanted), t));
            }
        }
        Phase::Compensating => {
            if let Some(x) = REVERSE.into_iter().find(|&x| s.owed[x] != NONE) {
                owed_step(d, s, x, out);
            } else {
                let mut t = s.clone();
                t.phase = Phase::Failed;
                out.push((Act::MarkFailed, t));
            }
        }
        Phase::Complete | Phase::Failed => {
            if !d.reconcile {
                return;
            }
            let held = |x: usize, r: u8| s.phase == Phase::Complete && s.attached[x] == r;
            let target = [L, P].into_iter().find_map(|x| {
                lives(s, x)
                    .into_iter()
                    .find(|&r| !held(x, r))
                    .map(|r| (x, r))
            });
            if let Some((x, r)) = target {
                delete_steps(
                    s,
                    x,
                    Ok(r),
                    true,
                    &|del, r| Act::Reconcile(x, del, r),
                    &|_| {},
                    out,
                );
            }
        }
    }
}

fn owed_step(d: &Design, s: &St, x: usize, out: &mut Vec<(Act, St)>) {
    let a = s.owed[x];
    let target = if a == BY_KEY {
        live(s, x).ok_or(Del::Nothing)
    } else if s.res[x][a as usize] == LIVE {
        Ok(a)
    } else {
        Err(Del::Nothing)
    };
    let keep = d.persisted;
    delete_steps(
        s,
        x,
        target,
        keep,
        &|del, r| Act::Owed(x, del, r, keep),
        &|t| t.owed[x] = NONE,
        out,
    );
}

fn body_step(d: &Design, m: &Model, s: &St, out: &mut Vec<(Act, St)>) {
    let i = s.pc as usize;
    match m.body[i] {
        Step::Call(x) => {
            if d.record[x] && s.recorded[x] != NONE {
                let mut t = s.clone();
                t.held[x] = s.recorded[x];
                t.pc += 1;
                out.push((Act::Call(x, CallOut::Resumed, s.recorded[x]), t));
                return;
            }
            let existing = if d.key[x] { live(s, x) } else { None };
            let mut t = s.clone();
            let (r, how) = match existing {
                Some(r) => (r, CallOut::Existing),
                None => (create(&mut t, x), CallOut::Created),
            };
            t.held[x] = r;
            t.pc += 1;
            out.push((Act::Call(x, how, r), t));
            if s.left[REFUSAL] > 0 {
                let mut t = s.clone();
                t.left[REFUSAL] -= 1;
                fail_attempt(&mut t, m);
                out.push((Act::Call(x, CallOut::Refused, NONE), t));
            }
            if s.left[LOST] > 0 {
                let mut t = s.clone();
                t.left[LOST] -= 1;
                let (r, how) = match existing {
                    Some(r) => (r, CallOut::LostExisting),
                    None => (create(&mut t, x), CallOut::Lost),
                };
                fail_attempt(&mut t, m);
                out.push((Act::Call(x, how, r), t));
            }
        }
        Step::Record(x) => {
            let mut t = s.clone();
            t.recorded[x] = s.held[x];
            t.pc += 1;
            out.push((Act::Record(x, s.held[x]), t));
        }
        Step::Commit => {
            let mut t = s.clone();
            t.attached = s.held;
            t.phase = Phase::Complete;
            stop_attempt(&mut t);
            out.push((Act::Commit(s.held), t));
        }
    }
}

fn catch_step(d: &Design, m: &Model, s: &St, out: &mut Vec<(Act, St)>) {
    let i = (s.pc - CATCH) as usize;
    match m.catch[i] {
        CStep::Comp(x) => {
            delete_steps(
                s,
                x,
                catch_target(d, m, s, x),
                false,
                &|del, r| Act::CatchComp(x, del, r),
                &|t| after_catch_step(t, m, i),
                out,
            );
        }
        CStep::Owe => {
            let mut t = s.clone();
            for x in [L, P] {
                if d.comp[x] {
                    t.owed[x] = if d.key[x] && !m.by_id {
                        BY_KEY
                    } else {
                        s.held[x]
                    };
                }
            }
            after_catch_step(&mut t, m, i);
            out.push((Act::Owe(t.owed), t));
        }
        CStep::Count => {
            let mut t = s.clone();
            t.attempts += 1;
            after_catch_step(&mut t, m, i);
            out.push((Act::Count(t.attempts), t));
        }
    }
}

// ---------------------------------------------------------------------------
// Checking

struct Graph {
    states: Vec<St>,
    parent: Vec<Option<(u32, Act)>>,
    edges: Vec<Vec<u32>>,
}

fn explore(d: &Design, m: &Model) -> Graph {
    let init = m.initial();
    let mut index: HashMap<St, u32> = HashMap::new();
    index.insert(init.clone(), 0);
    let mut g = Graph {
        states: vec![init],
        parent: vec![None],
        edges: Vec::new(),
    };
    let mut buf = Vec::new();
    let mut i = 0;
    while i < g.states.len() {
        buf.clear();
        successors(d, m, &g.states[i], &mut buf);
        let mut out = Vec::with_capacity(buf.len());
        for (a, t) in buf.drain(..) {
            let j = match index.get(&t) {
                Some(&j) => j,
                None => {
                    let j = g.states.len() as u32;
                    index.insert(t.clone(), j);
                    g.states.push(t);
                    g.parent.push(Some((i as u32, a)));
                    j
                }
            };
            out.push(j);
        }
        g.edges.push(out);
        i += 1;
    }
    g
}

/// Whether the graph has no cycle (Kahn's algorithm).
fn acyclic(g: &Graph) -> bool {
    let n = g.states.len();
    let mut indeg = vec![0u32; n];
    for es in &g.edges {
        for &j in es {
            indeg[j as usize] += 1;
        }
    }
    let mut ready: Vec<usize> = (0..n).filter(|&i| indeg[i] == 0).collect();
    let mut seen = 0;
    while let Some(i) = ready.pop() {
        seen += 1;
        for &j in &g.edges[i] {
            indeg[j as usize] -= 1;
            if indeg[j as usize] == 0 {
                ready.push(j as usize);
            }
        }
    }
    seen == n
}

fn trace_to(g: &Graph, d: &Design, m: &Model, mut i: u32) -> Vec<String> {
    let mut out = Vec::new();
    while let Some((p, a)) = g.parent[i as usize] {
        out.push(a.describe(d, m));
        i = p;
    }
    out.reverse();
    out
}

fn orphans(s: &St) -> Vec<String> {
    let mut out = Vec::new();
    for x in [L, P] {
        for r in lives(s, x) {
            if !(s.phase == Phase::Complete && s.attached[x] == r) {
                out.push(rname(x, r));
            }
        }
    }
    out
}

fn no_loss(s: &St) -> bool {
    match s.phase {
        Phase::Complete => [L, P]
            .into_iter()
            .all(|x| s.attached[x] != NONE && s.res[x][s.attached[x] as usize] == LIVE),
        Phase::Failed => lives(s, L).is_empty() && lives(s, P).is_empty(),
        Phase::Planned | Phase::Compensating => false,
    }
}

fn duplicated(s: &St) -> Option<usize> {
    [L, P].into_iter().find(|&x| lives(s, x).len() >= 2)
}

/// How a run ends, or the duplicate it reached.
fn summary(s: &St, p: Prop) -> String {
    if p == Prop::AtMostOnce {
        let x = duplicated(s).expect("a state with a duplicate");
        let names: Vec<String> = lives(s, x).into_iter().map(|r| rname(x, r)).collect();
        return format!("now live at {}: {}", SYS[x], names.join(", "));
    }
    if p == Prop::CreatedOnce {
        let x = [L, P]
            .into_iter()
            .find(|&x| s.made[x] >= 2)
            .expect("a state with a second creation");
        return format!("{} has now created {} resources", SYS[x], s.made[x]);
    }
    let phase = match s.phase {
        Phase::Complete => format!(
            "Complete, its contract holding {} and {}",
            rname(L, s.attached[L]),
            rname(P, s.attached[P])
        ),
        Phase::Failed => "Failed".to_string(),
        Phase::Planned => "still Planned".to_string(),
        Phase::Compensating => "still compensating".to_string(),
    };
    let o = orphans(s);
    if o.is_empty() {
        format!("end: the transaction is {phase}; no resource left over")
    } else {
        format!(
            "end: the transaction is {phase}; still live, held by no active contract: {}",
            o.join(", ")
        )
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Verdict {
    pub property: Prop,
    pub holds: bool,
    /// A shortest run to the violation: for no-orphan and no-loss, a run that ends there.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub trace: Vec<String>,
    /// The state the run reaches.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub end: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct CheckReport {
    pub design: String,
    pub size: usize,
    pub states: usize,
    pub transitions: usize,
    pub verdicts: Vec<Verdict>,
}

impl CheckReport {
    pub fn valid(&self) -> bool {
        self.verdicts.iter().all(|v| v.holds)
    }

    pub fn broken(&self) -> Vec<Prop> {
        self.verdicts
            .iter()
            .filter(|v| !v.holds)
            .map(|v| v.property)
            .collect()
    }

    pub fn verdict(&self, p: Prop) -> Option<&Verdict> {
        self.verdicts.iter().find(|v| v.property == p)
    }

    pub fn first_failure(&self) -> Option<&Verdict> {
        self.verdicts.iter().find(|v| !v.holds)
    }
}

/// Model checks `d` against every property of `cfg`.
pub fn check(d: &Design, cfg: &Config) -> CheckReport {
    let m = Model::of(d, cfg);
    let g = explore(d, &m);
    assert!(
        acyclic(&g),
        "the saga model has a cycle for {}: checking liveness where runs end would not do",
        d.code()
    );
    let ends: Vec<usize> = (0..g.states.len())
        .filter(|&i| g.edges[i].is_empty())
        .collect();
    let verdicts = cfg
        .props
        .iter()
        .map(|&p| {
            let bad = match p {
                Prop::AtMostOnce => g.states.iter().position(|s| duplicated(s).is_some()),
                Prop::CreatedOnce => g.states.iter().position(|s| s.made.iter().any(|&m| m >= 2)),
                Prop::NoOrphan => ends
                    .iter()
                    .copied()
                    .find(|&i| !orphans(&g.states[i]).is_empty()),
                Prop::NoLoss => ends.iter().copied().find(|&i| !no_loss(&g.states[i])),
            };
            match bad {
                None => Verdict {
                    property: p,
                    holds: true,
                    trace: vec![],
                    end: String::new(),
                },
                Some(i) => Verdict {
                    property: p,
                    holds: false,
                    trace: trace_to(&g, d, &m, i as u32),
                    end: summary(&g.states[i], p),
                },
            }
        })
        .collect();
    CheckReport {
        design: d.code(),
        size: d.size(),
        states: g.states.len(),
        transitions: g.edges.iter().map(Vec::len).sum(),
        verdicts,
    }
}

// ---------------------------------------------------------------------------
// Recognition, after the search

#[derive(Clone, Debug, Serialize)]
pub struct Recognition {
    pub calls: String,
    pub cleanup: String,
    pub names: Vec<String>,
}

pub fn recognize(d: &Design) -> Recognition {
    let mut names = Vec::new();
    let calls = match d.key {
        [true, true] => {
            names.push("idempotent calls (keyed by the transaction)".to_string());
            "both calls carry the transaction's key".to_string()
        }
        [false, false] => "neither call carries a key".to_string(),
        [l, _] => format!("only call({}) carries a key", if l { "L" } else { "P" }),
    };
    let calls = match d.record {
        [false, false] => calls,
        [true, true] => format!("{calls}; both ids recorded after their call"),
        [l, _] => format!(
            "{calls}; {}'s id recorded after its call",
            if l { "L" } else { "P" }
        ),
    };
    let mut cleanup = Vec::new();
    if d.compensates() {
        let which: Vec<&str> = REVERSE
            .iter()
            .filter(|&&x| d.comp[x])
            .map(|&x| SYS[x])
            .collect();
        let place = match (d.in_catch, d.at_give_up) {
            (true, false) => "in the catch of each failed attempt",
            (false, true) => "by the retry job when it gives up",
            _ => "in the catch, and by the retry job when it gives up",
        };
        let how = if d.persisted {
            "recorded as owed and retried until done"
        } else {
            "tried once, a failure swallowed"
        };
        cleanup.push(format!(
            "compensates {} {place}, {how}",
            which.join(" and ")
        ));
        match (d.in_catch, d.at_give_up, d.persisted) {
            (_, true, true) => names.push(
                "compensation driven by durable state (the job owes it when it gives up)"
                    .to_string(),
            ),
            (true, false, true) => {
                names.push("compensation recorded by the catch, retried by the job".to_string())
            }
            (true, false, false) => names.push("compensation in the catch block".to_string()),
            _ => {}
        }
    }
    if d.reconcile {
        cleanup.push("reconciles L and P with the local state once final".to_string());
        names.push("reconciliation against the external systems".to_string());
    }
    if cleanup.is_empty() {
        cleanup.push("nothing deletes a resource".to_string());
    }
    Recognition {
        calls,
        cleanup: cleanup.join("; "),
        names,
    }
}

// ---------------------------------------------------------------------------
// Search

#[derive(Clone, Debug, Serialize)]
pub struct SizeRow {
    pub size: usize,
    pub designs: usize,
    pub checked: usize,
    pub skipped: usize,
    pub valid: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct Need {
    /// What was removed from the solution.
    pub without: String,
    pub design: String,
    /// Every property the smaller design breaks; the trace is for the first.
    pub breaks: Vec<Prop>,
    pub trace: Vec<String>,
    pub end: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Solution {
    pub design: String,
    pub size: usize,
    pub states: usize,
    pub transitions: usize,
    pub recognition: Recognition,
    pub needs: Vec<Need>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SearchReport {
    pub config: Config,
    pub space: usize,
    pub checked: usize,
    pub skipped: usize,
    pub states: u64,
    pub transitions: u64,
    pub elapsed_ms: u128,
    pub by_size: Vec<SizeRow>,
    /// The design as described, with each combination of keys the space allows.
    pub current: Vec<Current>,
    pub solutions: Vec<Solution>,
}

/// A smallest set of faults, among the configuration's, under which a design breaks a
/// property: removing any one of them, it holds every property.
#[derive(Clone, Debug, Serialize)]
pub struct Cause {
    pub faults: Vec<Fault>,
    /// Every property it breaks under these faults; the trace is for the first.
    pub breaks: Vec<Prop>,
    pub trace: Vec<String>,
    pub end: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Current {
    /// The verdicts under every fault of the configuration.
    pub check: CheckReport,
    pub causes: Vec<Cause>,
}

/// The smallest sets of faults that break `d`, smallest first.
pub fn causes(d: &Design, cfg: &Config) -> Vec<Cause> {
    let fs = &cfg.faults;
    let mut subsets: Vec<Vec<Fault>> = (0..1u32 << fs.len())
        .map(|mask| {
            fs.iter()
                .enumerate()
                .filter(|(i, _)| mask >> i & 1 == 1)
                .map(|(_, f)| *f)
                .collect()
        })
        .collect();
    subsets.sort_by_key(Vec::len);
    let mut out: Vec<Cause> = Vec::new();
    for s in subsets {
        if out.iter().any(|c| c.faults.iter().all(|f| s.contains(f))) {
            continue;
        }
        let r = check(
            d,
            &Config {
                faults: s.clone(),
                ..cfg.clone()
            },
        );
        if let Some(f) = r.first_failure() {
            out.push(Cause {
                faults: s,
                breaks: r.broken(),
                trace: f.trace.clone(),
                end: f.end.clone(),
            });
        }
    }
    out
}

/// Every minimal design that satisfies `cfg.props`, smallest first.
pub fn search(cfg: &Config) -> SearchReport {
    let start = Instant::now();
    let mut all = space(cfg);
    all.sort_by_key(|d| (d.size(), *d));
    let total = all.len();
    let mut dominated: HashSet<Design> = HashSet::new();
    let mut found: Vec<(Design, CheckReport)> = Vec::new();
    let mut by_size = Vec::new();
    let (mut checked, mut skipped, mut states, mut transitions) = (0, 0, 0u64, 0u64);
    let mut i = 0;
    while i < all.len() {
        let size = all[i].size();
        let j = i + all[i..].iter().take_while(|d| d.size() == size).count();
        let (mut c, mut s, mut v) = (0, 0, 0);
        let mut newly = Vec::new();
        for d in &all[i..j] {
            if deletions(d).iter().any(|(_, e)| dominated.contains(e)) {
                s += 1;
                newly.push(*d);
                continue;
            }
            c += 1;
            let r = check(d, cfg);
            states += r.states as u64;
            transitions += r.transitions as u64;
            if r.valid() {
                v += 1;
                newly.push(*d);
                found.push((*d, r));
            }
        }
        dominated.extend(newly);
        checked += c;
        skipped += s;
        by_size.push(SizeRow {
            size,
            designs: j - i,
            checked: c,
            skipped: s,
            valid: v,
        });
        i = j;
    }
    let elapsed_ms = start.elapsed().as_millis();
    let solutions = found
        .into_iter()
        .map(|(d, r)| Solution {
            design: d.code(),
            size: d.size(),
            states: r.states,
            transitions: r.transitions,
            recognition: recognize(&d),
            needs: deletions(&d)
                .into_iter()
                .map(|(without, smaller)| {
                    let c = check(&smaller, cfg);
                    let f = c
                        .first_failure()
                        .expect("a solution is minimal: removing any operation breaks it");
                    Need {
                        without,
                        design: smaller.code(),
                        breaks: c.broken(),
                        trace: f.trace.clone(),
                        end: f.end.clone(),
                    }
                })
                .collect(),
        })
        .collect();
    let keys: Vec<[bool; 2]> = if cfg.keys {
        pairs().to_vec()
    } else {
        vec![[false, false]]
    };
    let current = keys
        .into_iter()
        .map(|k| {
            let d = Design::current(k);
            Current {
                check: check(&d, cfg),
                causes: causes(&d, cfg),
            }
        })
        .collect();
    SearchReport {
        config: cfg.clone(),
        space: total,
        checked,
        skipped,
        states,
        transitions,
        elapsed_ms,
        by_size,
        current,
        solutions,
    }
}

fn props_text(ps: &[Prop]) -> String {
    ps.iter().map(|p| p.code()).collect::<Vec<_>>().join(", ")
}

fn keys_text(d: &str) -> &'static str {
    match (d.contains("call(L,key)"), d.contains("call(P,key)")) {
        (false, false) => "no key",
        (true, false) => "a key on L only",
        (false, true) => "a key on P only",
        (true, true) => "keys on L and P",
    }
}

pub fn render_text(r: &SearchReport) -> String {
    use std::fmt::Write;
    let cfg = &r.config;
    let mut o = String::new();
    let faults: Vec<&str> = cfg.faults.iter().map(|f| f.code()).collect();
    let _ = writeln!(
        o,
        "Saga sketch: one transaction, {} attempt(s); faults: {} (each at most {} time(s)); properties: {}",
        cfg.attempts,
        if faults.is_empty() {
            "none".to_string()
        } else {
            faults.join(", ")
        },
        cfg.budget,
        props_text(&cfg.props)
    );
    let _ = writeln!(
        o,
        "Readings: {}; {}; {}",
        if cfg.count_in_catch {
            "the catch counts an attempt, last (a crashed attempt is not counted)"
        } else {
            "the job counts an attempt when it starts it (a crashed attempt is counted)"
        },
        if cfg.comp_by_id {
            "a compensation deletes only what it holds an id for"
        } else {
            "a compensation finds a keyed resource by its key"
        },
        if cfg.keys {
            "the external systems accept a key"
        } else {
            "the external systems accept no key"
        }
    );
    let _ = writeln!(
        o,
        "Space: {} designs; skipped {} (contain a smaller valid design); checked {}: {} states, {} transitions; {} ms",
        r.space, r.skipped, r.checked, r.states, r.transitions, r.elapsed_ms
    );
    let _ = writeln!(
        o,
        "\nThe current design: {}",
        r.current
            .first()
            .map(|c| c.check.design.as_str())
            .unwrap_or("")
    );
    for cur in &r.current {
        let c = &cur.check;
        let broken = c.broken();
        if broken.is_empty() {
            let _ = writeln!(
                o,
                "\n  with {}: holds {} ({} states)",
                keys_text(&c.design),
                props_text(&cfg.props),
                c.states
            );
            continue;
        }
        let _ = writeln!(
            o,
            "\n  with {}: breaks {}; the smallest sets of faults that break it:",
            keys_text(&c.design),
            props_text(&broken)
        );
        for cause in &cur.causes {
            let fs: Vec<&str> = cause.faults.iter().map(|f| f.code()).collect();
            let (first, rest) = cause
                .breaks
                .split_first()
                .expect("a cause breaks something");
            let also = if rest.is_empty() {
                String::new()
            } else {
                format!(" (also {})", props_text(rest))
            };
            let _ = writeln!(
                o,
                "    {{{}}}: breaks {}{also}",
                if fs.is_empty() {
                    "no fault".to_string()
                } else {
                    fs.join(", ")
                },
                first.code()
            );
            for t in &cause.trace {
                let _ = writeln!(o, "        {t}");
            }
            let _ = writeln!(o, "        {}", cause.end);
        }
    }
    let _ = writeln!(o, "\nsize  designs  checked  skipped  valid");
    for s in &r.by_size {
        let _ = writeln!(
            o,
            "{:>4}  {:>7}  {:>7}  {:>7}  {:>5}",
            s.size, s.designs, s.checked, s.skipped, s.valid
        );
    }
    let _ = writeln!(o, "\n{} minimal solution(s):", r.solutions.len());
    for (k, s) in r.solutions.iter().enumerate() {
        let _ = writeln!(o, "\n[{}] size {}: {}", k + 1, s.size, s.design);
        let _ = writeln!(
            o,
            "    verified: {} ({} states, {} transitions)",
            props_text(&cfg.props),
            s.states,
            s.transitions
        );
        let _ = writeln!(o, "    calls: {}", s.recognition.calls);
        let _ = writeln!(o, "    cleanup: {}", s.recognition.cleanup);
        if s.recognition.names.is_empty() {
            let _ = writeln!(o, "    recognized: no known pattern");
        } else {
            let _ = writeln!(o, "    recognized: {}", s.recognition.names.join(" + "));
        }
        for n in &s.needs {
            let (first, rest) = n.breaks.split_first().expect("a need breaks something");
            let also = if rest.is_empty() {
                String::new()
            } else {
                format!(" (also {})", props_text(rest))
            };
            let _ = writeln!(
                o,
                "    without {}: breaks {}{also}",
                n.without,
                first.code()
            );
            for t in &n.trace {
                let _ = writeln!(o, "        {t}");
            }
            let _ = writeln!(o, "        {}", n.end);
        }
    }
    o
}
