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
//! transaction Complete, in one transaction; the retry job. The holes, per system:
//!
//! - how a call creates under a key the caller chooses: plain (every call creates),
//!   create-or-return (a call returns the resource that lives under the key), or replace
//!   (a call deletes what lives under the key, then creates);
//! - whether a compensation or a reconciliation can find the resource without its id
//!   (find by key);
//! - whether the attempt records the resource's id in its own transaction right after the
//!   call (`tx(S:L)`): a later attempt resumes past a recorded call;
//! - whether the resource is compensated (`comp(L)`: a deletion);
//!
//! and for the compensations, where they run (in the catch of a failed attempt, and/or by
//! the retry job when it gives up) and whether what they owe is recorded (`tx(S:owe ...)`)
//! and retried by the job until done, or tried once with its failure swallowed; and
//! whether a reconciliation runs once the transaction is final.
//!
//! The design as built puts two conditions on its catch that the search does not
//! enumerate: `comp(L) if held` (only by the id the attempt holds) and `comp(P) if called`
//! (by the key, only when the attempt called P). `repair` changes them like the holes.
//!
//! Faults, each at most `budget` times (2 by default): a crash of the service between any
//! two operations of an attempt (its catch does not run); a call refused (nothing
//! happens); a call whose reply is lost (the call takes effect, the caller sees an error
//! and gets no id); a deletion that fails (the resource stays), or, with `delete_always`,
//! one resource whose every deletion fails; on request, a commit that fails, and a commit
//! whose outcome is unknown (committed, the caller sees an error).
//!
//! Attempts never overlap: the job picks a transaction only when no attempt runs on it.
//!
//! Runs end, or loop on one state: a retried deletion of the resource that can never be
//! deleted. Attempts, faults and resources are bounded and every other step moves one of
//! them one way, so the only cycles are such self-loops, with no other way out; `check`
//! asserts it. The liveness properties are checked on the states where runs end or loop.
//!
//! The outbox sketch's search (`sketch::search`) is not reused: its model, its stored
//! counterexamples and its fairness analysis are written for that sketch's components
//! (handler, scan, broker, consumer). The saga space is small, so the search here is
//! plain: smallest first, every design not skipped is checked in full.

use crate::explore::{self, System};
use crate::liveness::bottom_components;
use crate::sourcing::{Sources, StepKind};
use serde::Serialize;
use std::collections::HashSet;
use std::time::Instant;

/// The two external systems.
pub const L: usize = 0;
pub const P: usize = 1;
const SYS: [&str; 2] = ["L", "P"];
/// Compensations run in the reverse order of the calls.
const REVERSE: [usize; 2] = [P, L];

/// How an external system creates under the caller's key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Create {
    /// Every call creates a new resource.
    #[default]
    Plain,
    /// A call returns the resource that lives under the key, or creates one.
    OrReturn,
    /// A call deletes what lives under the key, then creates.
    Replace,
}

impl Create {
    pub const ALL: [Create; 3] = [Create::Plain, Create::OrReturn, Create::Replace];

    pub fn code(self) -> &'static str {
        match self {
            Create::Plain => "plain",
            Create::OrReturn => "create-or-return",
            Create::Replace => "replace",
        }
    }

    fn tag(self) -> Option<&'static str> {
        match self {
            Create::Plain => None,
            Create::OrReturn => Some("or-return"),
            Create::Replace => Some("replace"),
        }
    }
}

/// What a compensation in the catch addresses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Guard {
    /// What it can: by the key when the system has find, otherwise by the id it holds.
    #[default]
    Any,
    /// Only by the id the attempt holds (`if id > 0`).
    IfHeld,
    /// Only when the attempt called the system, then as `Any`.
    IfCalled,
}

impl Guard {
    pub const ALL: [Guard; 3] = [Guard::Any, Guard::IfHeld, Guard::IfCalled];

    fn suffix(self) -> &'static str {
        match self {
            Guard::Any => "",
            Guard::IfHeld => " if held",
            Guard::IfCalled => " if called",
        }
    }

    fn text(self) -> &'static str {
        match self {
            Guard::Any => "whatever it can address",
            Guard::IfHeld => "only by the id it holds",
            Guard::IfCalled => "only when the attempt called it",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub struct Design {
    /// How each call creates under the caller's key.
    pub create: [Create; 2],
    /// A compensation or a reconciliation can find the resource without its id, by the key
    /// (a full listing compared with the local state counts the same).
    pub find: [bool; 2],
    /// `tx(S:X)` right after the call: the resource's id is recorded locally, and a
    /// later attempt resumes past the call.
    pub record: [bool; 2],
    /// `comp(X)`: the resource is deleted when the creation fails.
    pub comp: [bool; 2],
    /// What `comp(X)` addresses in the catch. Not a hole of the search: the design as
    /// built sets it, and `repair` changes it.
    pub guard: [Guard; 2],
    /// The compensation runs in the catch of each failed attempt.
    pub in_catch: bool,
    /// The compensation runs when the retry job gives up.
    pub at_give_up: bool,
    /// The compensation owed is recorded (`tx(S:owe ...)`) and the job retries it until
    /// it succeeds; otherwise it is tried once and its failure swallowed.
    pub persisted: bool,
    /// Once the transaction is final, a reconciliation compares L and P with the local
    /// state and deletes what no active contract holds, among what it can address.
    pub reconcile: bool,
}

impl Design {
    /// The design as first described: calls before the commit, compensation in the
    /// catch, retry by scan; no key.
    pub fn described() -> Design {
        Design {
            comp: [true, true],
            in_catch: true,
            ..Design::default()
        }
    }

    /// The design as described, both calls create-or-return and found by key.
    pub fn described_keyed() -> Design {
        Design {
            create: [Create::OrReturn; 2],
            find: [true; 2],
            ..Design::described()
        }
    }

    /// The design as built: L replaces and P creates plain, both found by key; the
    /// catch deletes L only by the id it holds, and P by the key once the attempt called
    /// it; each deletion tried once; the job gives up with `tx(Failed)` alone. Its
    /// counting is the `count_in_catch` reading.
    pub fn real() -> Design {
        Design {
            create: [Create::Replace, Create::Plain],
            find: [true, true],
            comp: [true, true],
            guard: [Guard::IfHeld, Guard::IfCalled],
            in_catch: true,
            ..Design::default()
        }
    }

    pub fn compensates(&self) -> bool {
        self.comp[L] || self.comp[P]
    }

    /// The number of primitive operations: `call(L)`, `call(P)` and `tx(B)`, plus each
    /// keyed creation, find, record, compensation, place a compensation runs, owed record
    /// and the reconciliation. A guard is a condition, not an operation.
    pub fn size(&self) -> usize {
        let n = |b: bool| b as usize;
        let c = self.compensates();
        3 + n(self.create[L] != Create::Plain)
            + n(self.create[P] != Create::Plain)
            + n(self.find[L])
            + n(self.find[P])
            + n(self.record[L])
            + n(self.record[P])
            + n(self.comp[L])
            + n(self.comp[P])
            + n(c && self.in_catch)
            + n(c && self.at_give_up)
            + n(self.persisted)
            + n(self.reconcile)
    }

    /// The same design with what has no effect cleared, or None when it compensates
    /// nowhere.
    pub fn normalize(mut self) -> Option<Design> {
        if !self.compensates() {
            self.in_catch = false;
            self.at_give_up = false;
            self.persisted = false;
        } else if !self.in_catch && !self.at_give_up {
            return None;
        }
        for x in [L, P] {
            if !(self.comp[x] && self.in_catch) {
                self.guard[x] = Guard::Any;
            }
        }
        Some(self)
    }

    fn call_text(&self, x: usize) -> String {
        let mut tags = vec![SYS[x]];
        tags.extend(self.create[x].tag());
        if self.find[x] {
            tags.push("find");
        }
        format!("call({})", tags.join(","))
    }

    pub fn code(&self) -> String {
        let mut attempt = Vec::new();
        for x in [L, P] {
            attempt.push(self.call_text(x));
            if self.record[x] {
                attempt.push(format!("tx(S:{})", SYS[x]));
            }
        }
        attempt.push("tx(B)".to_string());
        let comps = |guards: bool| -> Vec<String> {
            REVERSE
                .iter()
                .filter(|&&x| self.comp[x])
                .map(|&x| {
                    let g = if guards { self.guard[x].suffix() } else { "" };
                    format!("comp({}){g}", SYS[x])
                })
                .collect()
        };
        let site = |guards: bool| {
            if self.persisted {
                format!("tx(S:owe {})", comps(guards).join(", "))
            } else {
                comps(guards).join("; ")
            }
        };
        let catch = if self.compensates() && self.in_catch {
            site(true)
        } else {
            "-".to_string()
        };
        let give_up = if self.compensates() && self.at_give_up {
            format!("{}; tx(Failed)", site(false))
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
    /// A stricter reading of at-most-once: each system creates at most one resource for
    /// the transaction, even one deleted before the next.
    CreatedOnce,
    /// A transaction is marked Failed only if nothing of it lives at L or P.
    FailedIsClean,
    /// Where runs end, every live resource that no active contract holds is named by an
    /// owed compensation still pending.
    NoSilentOrphan,
}

impl Prop {
    pub fn code(self) -> &'static str {
        match self {
            Prop::NoOrphan => "no-orphan",
            Prop::NoLoss => "no-loss",
            Prop::AtMostOnce => "at-most-once",
            Prop::CreatedOnce => "created-once",
            Prop::FailedIsClean => "failed-is-clean",
            Prop::NoSilentOrphan => "no-silent-orphan",
        }
    }

    pub fn parse(s: &str) -> Option<Prop> {
        PROPS.into_iter().find(|p| p.code() == s)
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
            Prop::FailedIsClean => {
                "a transaction is marked Failed only if nothing of it lives at L or P"
            }
            Prop::NoSilentOrphan => {
                "where runs end, every live resource that no active contract holds is named by an owed compensation still pending"
            }
        }
    }
}

/// The properties checked by default.
pub const ALL: [Prop; 3] = [Prop::NoOrphan, Prop::NoLoss, Prop::AtMostOnce];
/// Every property, the default ones first.
pub const PROPS: [Prop; 6] = [
    Prop::NoOrphan,
    Prop::NoLoss,
    Prop::AtMostOnce,
    Prop::CreatedOnce,
    Prop::FailedIsClean,
    Prop::NoSilentOrphan,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum Fault {
    /// The service crashes between two operations of an attempt; its catch does not run.
    Crash,
    /// A call is refused: nothing happens, the attempt fails.
    Refusal,
    /// A call's reply is lost: the call takes effect, the attempt fails without the id.
    LostReply,
    /// A deletion fails: the resource stays.
    DeleteFails,
    /// `tx(B)` fails: nothing is committed, the attempt fails.
    CommitFails,
    /// `tx(B)` commits, but the caller sees an error: the attempt fails.
    CommitUnknown,
}

impl Fault {
    pub fn code(self) -> &'static str {
        match self {
            Fault::Crash => "crash",
            Fault::Refusal => "refusal",
            Fault::LostReply => "lost-reply",
            Fault::DeleteFails => "delete-fails",
            Fault::CommitFails => "commit-fails",
            Fault::CommitUnknown => "commit-unknown",
        }
    }

    pub fn parse(s: &str) -> Option<Fault> {
        FAULTS.into_iter().find(|f| f.code() == s)
    }
}

/// Every fault; the first four are on by default.
pub const FAULTS: [Fault; 6] = [
    Fault::Crash,
    Fault::Refusal,
    Fault::LostReply,
    Fault::DeleteFails,
    Fault::CommitFails,
    Fault::CommitUnknown,
];

#[derive(Clone, Debug, Serialize)]
pub struct Config {
    /// N: the attempts the job makes before it gives up.
    pub attempts: u8,
    /// How many times each fault may happen in one run.
    pub budget: u8,
    pub faults: Vec<Fault>,
    /// With `DeleteFails`: instead of `budget` failed deletions, one resource whose every
    /// deletion fails, chosen by the run among those it tries to delete.
    pub delete_always: bool,
    /// Reading: the catch counts the attempt, last, so a crashed attempt is not counted.
    /// Otherwise the job counts an attempt when it starts it.
    pub count_in_catch: bool,
    /// The external systems accept a key: create-or-return, replace and find exist.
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
            faults: FAULTS[..4].to_vec(),
            delete_always: false,
            count_in_catch: false,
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

/// What one system can do with a key: how it creates, and whether it finds.
fn capabilities(cfg: &Config) -> Vec<(Create, bool)> {
    if !cfg.keys {
        return vec![(Create::Plain, false)];
    }
    Create::ALL
        .into_iter()
        .flat_map(|c| [(c, false), (c, true)])
        .collect()
}

/// Every design of the sketch under this configuration. Guards are not enumerated.
pub fn space(cfg: &Config) -> Vec<Design> {
    let caps = capabilities(cfg);
    let mut out = Vec::new();
    for &(cl, fl) in &caps {
        for &(cp, fp) in &caps {
            for record in pairs() {
                for c in compensations() {
                    for reconcile in [false, true] {
                        out.push(Design {
                            create: [cl, cp],
                            find: [fl, fp],
                            record,
                            reconcile,
                            ..c
                        });
                    }
                }
            }
        }
    }
    out
}

/// The designs one operation smaller, with what was removed. The calls and `tx(B)` stay.
pub fn deletions(d: &Design) -> Vec<(String, Design)> {
    let mut out = Vec::new();
    let mut push = |label: String, e: Design| {
        if let Some(e) = e.normalize() {
            out.push((label, e));
        }
    };
    for x in [L, P] {
        if d.create[x] != Create::Plain {
            let mut e = *d;
            e.create[x] = Create::Plain;
            push(format!("{} on call({})", d.create[x].code(), SYS[x]), e);
        }
    }
    for x in [L, P] {
        if d.find[x] {
            let mut e = *d;
            e.find[x] = false;
            push(format!("find by key at {}", SYS[x]), e);
        }
    }
    for x in [L, P] {
        if d.record[x] {
            let mut e = *d;
            e.record[x] = false;
            push(format!("tx(S:{}), the record of its id", SYS[x]), e);
        }
    }
    for x in REVERSE {
        if d.comp[x] {
            let mut e = *d;
            e.comp[x] = false;
            if e.compensates() {
                push(format!("comp({})", SYS[x]), e);
            } else {
                push(format!("comp({}), the only compensation", SYS[x]), e);
            }
        }
    }
    if d.compensates() && d.in_catch && d.at_give_up {
        push(
            "the compensation in the catch".to_string(),
            Design {
                in_catch: false,
                ..*d
            },
        );
        push(
            "the compensation at give-up".to_string(),
            Design {
                at_give_up: false,
                ..*d
            },
        );
    }
    if d.persisted {
        push(
            "the owed record (compensations tried once)".to_string(),
            Design {
                persisted: false,
                ..*d
            },
        );
    }
    if d.reconcile {
        push(
            "the reconciliation".to_string(),
            Design {
                reconcile: false,
                ..*d
            },
        );
    }
    out
}

// ---------------------------------------------------------------------------
// Model

const IDLE: u8 = u8::MAX;
const NONE: u8 = u8::MAX;
/// An owed compensation that finds its resources by the key.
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
const CFAILS: usize = 4;
const CUNKNOWN: usize = 5;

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
    /// The systems the attempt in progress has called, as bits.
    called: u8,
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
    /// With `delete_always`: the resource whose every deletion fails, once a run has
    /// chosen it, as `x * MAXR + r`.
    cursed: u8,
    /// Faults left, indexed like `Fault`.
    left: [u8; 6],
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
    always: bool,
    left: [u8; 6],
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
        let always = cfg.delete_always && cfg.faults.contains(&Fault::DeleteFails);
        let mut left = [0u8; 6];
        for f in &cfg.faults {
            left[*f as usize] = cfg.budget;
        }
        if always {
            left[DELFAIL] = 0;
        }
        Model {
            n: cfg.attempts,
            count_in_catch: cfg.count_in_catch,
            always,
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
            called: 0,
            held: [NONE; 2],
            recorded: [NONE; 2],
            owed: [NONE; 2],
            res: [[0; MAXR]; 2],
            made: [0; 2],
            attached: [NONE; 2],
            cursed: NONE,
            left: self.left,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum CallOut {
    Created,
    /// A create-or-return call finds the resource that lives under the key.
    Existing,
    /// A replace deletes these resources (bits), then creates.
    Replaced(u8),
    /// The id is recorded: the call is not made again.
    Resumed,
    Refused,
    /// A replace cannot delete what lives under the key: nothing is created.
    Blocked,
}

/// Why a compensation deletes nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Why {
    NoId,
    Nothing,
    NotCalled,
}

/// One deletion step: what it deleted and what it failed to delete, per system as bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Gone {
    deleted: [u8; 2],
    failed: [u8; 2],
}

impl Gone {
    fn failed(&self) -> bool {
        self.failed != [0, 0]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Act {
    Start(u8),
    /// The call, its outcome, the resource, whether the reply was lost.
    Call(usize, CallOut, u8, bool),
    Record(usize, u8),
    Commit([u8; 2]),
    CommitFails,
    CommitUnknown([u8; 2]),
    CatchComp(usize, Result<Gone, Why>),
    Owe([u8; 2]),
    Count(u8),
    Crash,
    /// The job runs the compensations owed, as owed then; true when a failure stays owed.
    Owed([u8; 2], Gone, bool),
    /// What the job owes when it gives up; whether it is recorded; whether the design
    /// compensates at give-up at all.
    GiveUp([u8; 2], bool, bool),
    MarkFailed,
    Reconcile(Gone),
}

/// The kinds of step, cited in a sources file as `step.<key>`: what each models in the
/// code base. A kind that only a proposed design takes has no code yet.
pub const STEPS: [StepKind; 15] = [
    kind(
        "attempt.start",
        "the job (or the handler) starts an attempt",
    ),
    kind(
        "call.L",
        "the attempt calls L: creates the resource, or finds or replaces it under the key",
    ),
    kind(
        "call.P",
        "the attempt calls P: creates the resource, or finds or replaces it under the key",
    ),
    kind("record.L", "tx(S) records the id L returned"),
    kind("record.P", "tx(S) records the id P returned"),
    kind(
        "commit",
        "tx(B) commits the contract with both ids; the transaction is Complete",
    ),
    kind("catch.delete.L", "the catch deletes L's resource"),
    kind("catch.delete.P", "the catch deletes P's resource"),
    kind(
        "catch.owe",
        "the catch records the compensations owed, tx(S:owe)",
    ),
    kind(
        "catch.count",
        "an attempt that failed is counted, after its catch",
    ),
    kind("job.owed", "the retry job runs the compensations owed"),
    kind(
        "job.give_up",
        "the retry job uses the last attempt and gives up",
    ),
    kind(
        "job.mark_failed",
        "the retry job marks the transaction Failed",
    ),
    kind(
        "reconcile",
        "the reconciliation deletes what no active contract holds",
    ),
    kind(
        "fault.crash",
        "the service stops during an attempt: its catch does not run",
    ),
];

const fn kind(key: &'static str, text: &'static str) -> StepKind {
    StepKind { key, text }
}

fn rname(x: usize, r: u8) -> String {
    format!("{}#{}", SYS[x], r + 1)
}

fn names(x: usize, bits: u8) -> Vec<String> {
    (0..MAXR as u8)
        .filter(|r| bits >> r & 1 == 1)
        .map(|r| rname(x, r))
        .collect()
}

fn split(id: u8) -> (usize, u8) {
    (id as usize / MAXR, id % MAXR as u8)
}

fn at(x: usize, bits: u8) -> [u8; 2] {
    let mut m = [0; 2];
    m[x] = bits;
    m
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

fn gone_text(g: Gone, always: bool) -> String {
    let deleted: Vec<String> = [L, P]
        .into_iter()
        .flat_map(|x| names(x, g.deleted[x]))
        .collect();
    let mut parts = Vec::new();
    if !deleted.is_empty() {
        parts.push(format!("deletes {}", deleted.join(", ")));
    }
    let failed: Vec<String> = [L, P]
        .into_iter()
        .flat_map(|x| names(x, g.failed[x]))
        .collect();
    if !failed.is_empty() {
        parts.push(format!(
            "deleting {} FAILS{}",
            failed.join(", "),
            if always {
                ", as every deletion of it will"
            } else {
                ""
            }
        ));
    }
    if parts.is_empty() {
        parts.push("nothing live to delete".to_string());
    }
    parts.join("; ")
}

/// How the catch's `comp(X)` reads in a trace.
fn catch_head(d: &Design, x: usize) -> String {
    let by_key = d.find[x] && d.guard[x] != Guard::IfHeld;
    format!(
        "comp({}){}{}",
        SYS[x],
        d.guard[x].suffix(),
        match (by_key, d.guard[x]) {
            (true, Guard::IfCalled) => ", by key",
            (true, _) => " by key",
            _ => "",
        }
    )
}

impl Act {
    /// Its kind (`STEPS`).
    fn kind(self) -> &'static str {
        match self {
            Act::Start(_) => "attempt.start",
            Act::Call(x, ..) => ["call.L", "call.P"][x],
            Act::Record(x, _) => ["record.L", "record.P"][x],
            Act::Commit(_) | Act::CommitFails | Act::CommitUnknown(_) => "commit",
            Act::CatchComp(x, _) => ["catch.delete.L", "catch.delete.P"][x],
            Act::Owe(_) => "catch.owe",
            Act::Count(_) => "catch.count",
            Act::Crash => "fault.crash",
            Act::Owed(..) => "job.owed",
            Act::GiveUp(..) => "job.give_up",
            Act::MarkFailed => "job.mark_failed",
            Act::Reconcile(_) => "reconcile",
        }
    }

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
            Act::Call(x, out, r, lost) => {
                let s = d.call_text(x);
                let what = match out {
                    CallOut::Created => format!("{s} creates {}", rname(x, r)),
                    CallOut::Existing => {
                        format!("{s} returns {}, created earlier", rname(x, r))
                    }
                    CallOut::Replaced(old) => format!(
                        "{s} deletes {} and creates {}",
                        names(x, old).join(", "),
                        rname(x, r)
                    ),
                    CallOut::Resumed => {
                        return format!("{s} not made: {} is recorded", rname(x, r));
                    }
                    CallOut::Refused => {
                        return format!("{s} REFUSED: nothing happens, the attempt fails");
                    }
                    CallOut::Blocked => {
                        return format!(
                            "{s} FAILS: it cannot delete {} under the key; nothing created, the attempt fails",
                            rname(x, r)
                        );
                    }
                };
                if lost {
                    format!("{what}, but the reply is LOST: the attempt fails without its id")
                } else {
                    what
                }
            }
            Act::Record(x, r) => format!("tx(S:{}) records {}", SYS[x], rname(x, r)),
            Act::Commit(a) => format!(
                "tx(B): the contract commits with {} and {}; the transaction is Complete",
                rname(L, a[L]),
                rname(P, a[P])
            ),
            Act::CommitFails => "tx(B) FAILS: nothing committed, the attempt fails".to_string(),
            Act::CommitUnknown(a) => format!(
                "tx(B) commits the contract with {} and {} (the transaction is Complete), but the caller sees an ERROR: the catch runs",
                rname(L, a[L]),
                rname(P, a[P])
            ),
            Act::CatchComp(x, res) => {
                let head = catch_head(d, x);
                match res {
                    Ok(g) if g.failed() => format!(
                        "catch: {head}: {}: it stays, the error is swallowed",
                        gone_text(g, m.always)
                    ),
                    Ok(g) => format!("catch: {head} {}", gone_text(g, m.always)),
                    Err(Why::NoId) => {
                        format!("catch: {head}: holds no id for {}, deletes nothing", SYS[x])
                    }
                    Err(Why::Nothing) => format!("catch: {head}: nothing live to delete"),
                    Err(Why::NotCalled) => format!(
                        "catch: {head}: the attempt did not call {}, deletes nothing",
                        SYS[x]
                    ),
                }
            }
            Act::Owe(o) => {
                if o == [NONE; 2] {
                    "catch: tx(S:owe): nothing it can address, records nothing".to_string()
                } else {
                    format!("catch: tx(S:owe) records {}", owed_text(o))
                }
            }
            Act::Count(k) => format!("catch: counts the attempt ({k} of {})", m.n),
            Act::Crash => {
                "CRASH of the service: the attempt stops, its catch does not run".to_string()
            }
            Act::Owed(o, g, keep) => {
                let head = format!(
                    "retry job: {}{}",
                    if keep { "owed " } else { "" },
                    owed_text(o)
                );
                if g.failed() {
                    format!(
                        "{head}: {}: {}",
                        gone_text(g, m.always),
                        if keep {
                            "still owed"
                        } else {
                            "it stays, the error is swallowed"
                        }
                    )
                } else {
                    format!("{head}: {}", gone_text(g, m.always))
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
                        "{used}: no find and no recorded id to compensate with: marks the transaction Failed"
                    )
                } else {
                    format!("{used}: marks the transaction Failed")
                }
            }
            Act::MarkFailed => "retry job: nothing owed: marks the transaction Failed".to_string(),
            Act::Reconcile(g) => format!(
                "reconciliation, against what no active contract holds: {}",
                gone_text(g, m.always)
            ),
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

fn live_bits(s: &St, x: usize) -> u8 {
    let mut b = 0;
    for r in 0..s.made[x] {
        if s.res[x][r as usize] == LIVE {
            b |= 1 << r;
        }
    }
    b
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

/// The outcomes of one step that deletes these resources (bits, per system), each by its
/// own deletion: any of them may fail, within the budget; with `always`, only the cursed
/// resource fails, and the first resource a run tries to delete may become it.
fn delete_outcomes(s: &St, m: &Model, bits: [u8; 2]) -> Vec<(St, Gone)> {
    let members: Vec<u8> = [L, P]
        .into_iter()
        .flat_map(|x| {
            (0..MAXR as u8)
                .filter(move |&r| bits[x] >> r & 1 == 1)
                .map(move |r| (x * MAXR) as u8 + r)
        })
        .collect();
    // `fails`: the members whose deletion fails, as bits over `members`.
    let apply = |fails: u32, curse: bool| {
        let mut t = s.clone();
        let mut g = Gone {
            deleted: [0; 2],
            failed: [0; 2],
        };
        for (k, &id) in members.iter().enumerate() {
            let (x, r) = split(id);
            if fails >> k & 1 == 1 {
                g.failed[x] |= 1 << r;
                if curse {
                    t.cursed = id;
                }
            } else {
                delete(&mut t, x, r);
                g.deleted[x] |= 1 << r;
            }
        }
        if !m.always {
            t.left[DELFAIL] -= fails.count_ones() as u8;
        }
        (t, g)
    };
    let one = |id: u8| 1u32 << members.iter().position(|&i| i == id).expect("a member");
    if m.always {
        if members.contains(&s.cursed) {
            return vec![apply(one(s.cursed), false)];
        }
        let mut out = vec![apply(0, false)];
        if s.cursed == NONE {
            out.extend(members.iter().map(|&id| apply(one(id), true)));
        }
        return out;
    }
    (0..1u32 << members.len())
        .filter(|f| f.count_ones() <= s.left[DELFAIL] as u32)
        .map(|f| apply(f, false))
        .collect()
}

fn stop_attempt(t: &mut St) {
    t.pc = IDLE;
    t.called = 0;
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

fn by_id(s: &St, x: usize) -> Result<u8, Why> {
    match s.held[x] {
        NONE => Err(Why::NoId),
        r if s.res[x][r as usize] == LIVE => Ok(1 << r),
        _ => Err(Why::Nothing),
    }
}

fn by_key(s: &St, x: usize) -> Result<u8, Why> {
    match live_bits(s, x) {
        0 => Err(Why::Nothing),
        b => Ok(b),
    }
}

/// What a compensation in the catch deletes, as bits.
fn catch_target(d: &Design, s: &St, x: usize) -> Result<u8, Why> {
    match d.guard[x] {
        Guard::IfCalled if s.called >> x & 1 == 0 => Err(Why::NotCalled),
        Guard::IfHeld => by_id(s, x),
        _ if d.find[x] => by_key(s, x),
        _ => by_id(s, x),
    }
}

/// What the catch records as owed for X.
fn catch_owed(d: &Design, s: &St, x: usize) -> u8 {
    match d.guard[x] {
        Guard::IfCalled if s.called >> x & 1 == 0 => NONE,
        Guard::IfHeld => s.held[x],
        _ if d.find[x] => BY_KEY,
        _ => s.held[x],
    }
}

/// What a reconciliation can delete at X: what no active contract holds, among what it
/// finds by the key, or else among the ids recorded locally.
fn reconcilable(d: &Design, s: &St, x: usize) -> u8 {
    let free = |r: u8| !(s.phase == Phase::Complete && s.attached[x] == r);
    if d.find[x] {
        lives(s, x)
            .into_iter()
            .filter(|&r| free(r))
            .fold(0, |m, r| m | 1 << r)
    } else {
        match s.recorded[x] {
            NONE => 0,
            r if s.res[x][r as usize] == LIVE && free(r) => 1 << r,
            _ => 0,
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
            if s.owed != [NONE; 2] {
                owed_pass(d, m, s, out);
            } else if s.attempts < m.n {
                let mut t = s.clone();
                t.pc = 0;
                if !m.count_in_catch {
                    t.attempts += 1;
                }
                out.push((Act::Start(t.attempts), t));
            } else {
                let mut t = s.clone();
                let wanted = d.compensates() && d.at_give_up;
                if wanted {
                    for x in [L, P] {
                        if d.comp[x] {
                            t.owed[x] = if d.find[x] {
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
                out.push((Act::GiveUp(t.owed, d.persisted, wanted), t));
            }
        }
        Phase::Compensating => {
            if s.owed != [NONE; 2] {
                owed_pass(d, m, s, out);
            } else {
                let mut t = s.clone();
                t.phase = Phase::Failed;
                out.push((Act::MarkFailed, t));
            }
        }
        // The job scans Planned transactions only: an owed compensation recorded on a
        // Complete one (after a commit whose outcome was unknown) is never run.
        Phase::Complete | Phase::Failed => {
            if !d.reconcile {
                return;
            }
            let bits = [reconcilable(d, s, L), reconcilable(d, s, P)];
            if bits != [0, 0] {
                for (t, g) in delete_outcomes(s, m, bits) {
                    out.push((Act::Reconcile(g), t));
                }
            }
        }
    }
}

/// One pass of the job over the compensations owed, each by its own deletion. A failure
/// stays owed when the design records what it owes, and is dropped otherwise.
fn owed_pass(d: &Design, m: &Model, s: &St, out: &mut Vec<(Act, St)>) {
    let target = |x: usize| match s.owed[x] {
        NONE => 0,
        BY_KEY => live_bits(s, x),
        r if s.res[x][r as usize] == LIVE => 1 << r,
        _ => 0,
    };
    let keep = d.persisted;
    for (mut t, g) in delete_outcomes(s, m, [target(L), target(P)]) {
        for x in [L, P] {
            if g.failed[x] == 0 || !keep {
                t.owed[x] = NONE;
            }
        }
        out.push((Act::Owed(s.owed, g, keep), t));
    }
}

fn body_step(d: &Design, m: &Model, s: &St, out: &mut Vec<(Act, St)>) {
    let i = s.pc as usize;
    match m.body[i] {
        Step::Call(x) => {
            if d.record[x] && s.recorded[x] != NONE {
                let mut t = s.clone();
                t.called |= 1 << x;
                t.held[x] = s.recorded[x];
                t.pc += 1;
                out.push((Act::Call(x, CallOut::Resumed, s.recorded[x], false), t));
                return;
            }
            let mut base = s.clone();
            base.called |= 1 << x;
            // What the external system does when the call goes through.
            let mut effects: Vec<(St, CallOut, u8)> = Vec::new();
            let old = live_bits(&base, x);
            match d.create[x] {
                Create::OrReturn if old != 0 => {
                    let r = live(&base, x).expect("a live resource");
                    effects.push((base.clone(), CallOut::Existing, r));
                }
                Create::Replace if old != 0 => {
                    for (mut t, g) in delete_outcomes(&base, m, at(x, old)) {
                        if g.failed() {
                            let r = g.failed[x].trailing_zeros() as u8;
                            effects.push((t, CallOut::Blocked, r));
                        } else {
                            let r = create(&mut t, x);
                            effects.push((t, CallOut::Replaced(old), r));
                        }
                    }
                }
                _ => {
                    let mut t = base.clone();
                    let r = create(&mut t, x);
                    effects.push((t, CallOut::Created, r));
                }
            }
            for (t, how, r) in effects {
                if let CallOut::Blocked = how {
                    let mut t = t;
                    fail_attempt(&mut t, m);
                    out.push((Act::Call(x, how, r, false), t));
                    continue;
                }
                let mut ok = t.clone();
                ok.held[x] = r;
                ok.pc += 1;
                out.push((Act::Call(x, how, r, false), ok));
                if s.left[LOST] > 0 {
                    let mut lost = t;
                    lost.left[LOST] -= 1;
                    fail_attempt(&mut lost, m);
                    out.push((Act::Call(x, how, r, true), lost));
                }
            }
            if s.left[REFUSAL] > 0 {
                let mut t = base;
                t.left[REFUSAL] -= 1;
                fail_attempt(&mut t, m);
                out.push((Act::Call(x, CallOut::Refused, NONE, false), t));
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
            if s.left[CFAILS] > 0 {
                let mut t = s.clone();
                t.left[CFAILS] -= 1;
                fail_attempt(&mut t, m);
                out.push((Act::CommitFails, t));
            }
            if s.left[CUNKNOWN] > 0 {
                let mut t = s.clone();
                t.left[CUNKNOWN] -= 1;
                t.attached = s.held;
                t.phase = Phase::Complete;
                fail_attempt(&mut t, m);
                out.push((Act::CommitUnknown(s.held), t));
            }
        }
    }
}

fn catch_step(d: &Design, m: &Model, s: &St, out: &mut Vec<(Act, St)>) {
    let i = (s.pc - CATCH) as usize;
    match m.catch[i] {
        CStep::Comp(x) => match catch_target(d, s, x) {
            Ok(bits) => {
                for (mut t, g) in delete_outcomes(s, m, at(x, bits)) {
                    after_catch_step(&mut t, m, i);
                    out.push((Act::CatchComp(x, Ok(g)), t));
                }
            }
            Err(why) => {
                let mut t = s.clone();
                after_catch_step(&mut t, m, i);
                out.push((Act::CatchComp(x, Err(why)), t));
            }
        },
        CStep::Owe => {
            let mut t = s.clone();
            for x in [L, P] {
                if d.comp[x] {
                    t.owed[x] = catch_owed(d, s, x);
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

/// The saga model as a system for the explorer. Every step is fair: a run ends only
/// where nothing is left to do.
struct Saga<'a> {
    d: &'a Design,
    m: &'a Model,
}

impl System for Saga<'_> {
    type State = St;
    type Label = Act;

    fn initial(&self) -> St {
        self.m.initial()
    }

    fn successors(&self, s: &St, out: &mut Vec<explore::Step<St, Act>>) {
        let mut buf = Vec::new();
        successors(self.d, self.m, s, &mut buf);
        out.extend(buf.into_iter().map(|(a, t)| explore::Step {
            label: a,
            fair: true,
            next: t,
        }));
    }
}

type Graph = explore::Graph<St, Act>;

/// The targets of the steps out of state `i`.
fn out(g: &Graph, i: usize) -> impl Iterator<Item = usize> + '_ {
    g.edges[i].iter().map(|&(_, j)| j as usize)
}

/// The whole graph: the saga model is small, so it has no state budget.
fn explore(d: &Design, m: &Model) -> Graph {
    explore::explore_system(&Saga { d, m }, usize::MAX, &|_| false)
}

/// Whether the only cycles are self-loops with no other way out (Kahn's algorithm on
/// the graph without its self-loops).
fn settles(g: &Graph) -> bool {
    let n = g.states.len();
    let mut indeg = vec![0u32; n];
    for i in 0..n {
        let looping = out(g, i).any(|j| j == i);
        if looping && out(g, i).any(|j| j != i) {
            return false;
        }
        for j in out(g, i) {
            if j != i {
                indeg[j] += 1;
            }
        }
    }
    let mut ready: Vec<usize> = (0..n).filter(|&i| indeg[i] == 0).collect();
    let mut seen = 0;
    while let Some(i) = ready.pop() {
        seen += 1;
        for j in out(g, i) {
            if j != i {
                indeg[j] -= 1;
                if indeg[j] == 0 {
                    ready.push(j);
                }
            }
        }
    }
    seen == n
}

fn kinds_to(g: &Graph, i: u32) -> Vec<&'static str> {
    g.path_to(i)
        .into_iter()
        .map(|(l, _)| g.labels[l as usize].kind())
        .collect()
}

fn trace_to(g: &Graph, d: &Design, m: &Model, i: u32) -> Vec<String> {
    g.path_to(i)
        .into_iter()
        .map(|(l, _)| g.labels[l as usize].describe(d, m))
        .collect()
}

fn held_by_contract(s: &St, x: usize, r: u8) -> bool {
    s.phase == Phase::Complete && s.attached[x] == r
}

/// The live resources no active contract holds: (system, resource).
fn orphans(s: &St) -> Vec<(usize, u8)> {
    let mut out = Vec::new();
    for x in [L, P] {
        for r in lives(s, x) {
            if !held_by_contract(s, x, r) {
                out.push((x, r));
            }
        }
    }
    out
}

/// Whether an owed compensation still pending names the resource.
fn owed_for(s: &St, x: usize, r: u8) -> bool {
    s.owed[x] == BY_KEY || s.owed[x] == r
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
    [L, P]
        .into_iter()
        .find(|&x| live_bits(s, x).count_ones() >= 2)
}

fn failed_dirty(s: &St) -> bool {
    s.phase == Phase::Failed && (live(s, L).is_some() || live(s, P).is_some())
}

/// How a run ends, or the state that breaks a property.
fn summary(s: &St, p: Prop, loops: bool) -> String {
    match p {
        Prop::AtMostOnce => {
            let x = duplicated(s).expect("a state with a duplicate");
            let names: Vec<String> = lives(s, x).into_iter().map(|r| rname(x, r)).collect();
            format!("now live at {}: {}", SYS[x], names.join(", "))
        }
        Prop::CreatedOnce => {
            let x = [L, P]
                .into_iter()
                .find(|&x| s.made[x] >= 2)
                .expect("a state with a second creation");
            format!("{} has now created {} resources", SYS[x], s.made[x])
        }
        Prop::FailedIsClean => {
            let live: Vec<String> = [L, P]
                .into_iter()
                .flat_map(|x| lives(s, x).into_iter().map(move |r| rname(x, r)))
                .collect();
            format!(
                "the transaction is now marked Failed while {} still lives",
                live.join(", ")
            )
        }
        _ => end_text(s, loops),
    }
}

fn end_text(s: &St, loops: bool) -> String {
    let slot = |x: usize| {
        let r = s.attached[x];
        if s.res[x][r as usize] == LIVE {
            rname(x, r)
        } else {
            format!("{} (deleted)", rname(x, r))
        }
    };
    let phase = match s.phase {
        Phase::Complete => format!("Complete, its contract holding {} and {}", slot(L), slot(P)),
        Phase::Failed => "Failed".to_string(),
        Phase::Planned => "still Planned".to_string(),
        Phase::Compensating => "still compensating".to_string(),
    };
    let owing = if s.owed == [NONE; 2] {
        String::new()
    } else {
        format!(", owing {}", owed_text(s.owed))
    };
    let o: Vec<String> = orphans(s)
        .into_iter()
        .map(|(x, r)| {
            if owed_for(s, x, r) {
                format!("{} (owed)", rname(x, r))
            } else {
                rname(x, r)
            }
        })
        .collect();
    let left = if o.is_empty() {
        "no resource left over".to_string()
    } else {
        format!("still live, held by no active contract: {}", o.join(", "))
    };
    let tail = if !loops {
        String::new()
    } else if s.cursed != NONE {
        let (x, r) = split(s.cursed);
        let who = match s.phase {
            Phase::Planned | Phase::Compensating => "the retry job",
            Phase::Complete | Phase::Failed => "the reconciliation",
        };
        format!(
            "; the run loops here: {who} retries the deletion of {} forever",
            rname(x, r)
        )
    } else {
        "; the run loops here".to_string()
    };
    format!("end: the transaction is {phase}{owing}; {left}{tail}")
}

#[derive(Clone, Debug, Serialize)]
pub struct Verdict {
    pub property: Prop,
    pub holds: bool,
    /// A shortest run to the violation: for the properties checked where runs end, a run
    /// that ends (or loops) there.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub trace: Vec<String>,
    /// The kind of each step of the trace.
    #[serde(skip)]
    pub kinds: Vec<&'static str>,
    /// The state the run reaches.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub end: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Example {
    pub trace: Vec<String>,
    pub end: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct CheckReport {
    pub design: String,
    pub size: usize,
    pub states: usize,
    pub transitions: usize,
    pub verdicts: Vec<Verdict>,
    /// A shortest run that ends with an orphan no owed compensation names.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub silent: Option<Example>,
    /// A shortest run that ends with an orphan an owed compensation still names.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub debt: Option<Example>,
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
        settles(&g),
        "the saga model has a cycle other than a final self-loop for {}: checking liveness where runs end would not do",
        d.code()
    );
    // The graph settles, so its bottom components are its ends: states whose only step,
    // if any, loops on itself.
    let bottoms = bottom_components(&g);
    let ends: Vec<usize> = (0..g.states.len())
        .filter(|&i| bottoms.ends_in(i as u32))
        .collect();
    let loops = |i: usize| !g.edges[i].is_empty();
    let example = |i: usize| Example {
        trace: trace_to(&g, d, &m, i as u32),
        end: end_text(&g.states[i], loops(i)),
    };
    let silent_at = |s: &St| orphans(s).into_iter().any(|(x, r)| !owed_for(s, x, r));
    let silent = ends
        .iter()
        .copied()
        .find(|&i| silent_at(&g.states[i]))
        .map(example);
    let debt = ends
        .iter()
        .copied()
        .find(|&i| {
            let s = &g.states[i];
            orphans(s).into_iter().any(|(x, r)| owed_for(s, x, r))
        })
        .map(example);
    let verdicts = cfg
        .props
        .iter()
        .map(|&p| {
            let bad = match p {
                Prop::AtMostOnce => g.states.iter().position(|s| duplicated(s).is_some()),
                Prop::CreatedOnce => g.states.iter().position(|s| s.made.iter().any(|&m| m >= 2)),
                Prop::FailedIsClean => g.states.iter().position(failed_dirty),
                Prop::NoOrphan => ends
                    .iter()
                    .copied()
                    .find(|&i| !orphans(&g.states[i]).is_empty()),
                Prop::NoLoss => ends.iter().copied().find(|&i| !no_loss(&g.states[i])),
                Prop::NoSilentOrphan => ends.iter().copied().find(|&i| silent_at(&g.states[i])),
            };
            match bad {
                None => Verdict {
                    property: p,
                    holds: true,
                    trace: vec![],
                    kinds: vec![],
                    end: String::new(),
                },
                Some(i) => Verdict {
                    property: p,
                    holds: false,
                    trace: trace_to(&g, d, &m, i as u32),
                    kinds: kinds_to(&g, i as u32),
                    end: summary(&g.states[i], p, loops(i)),
                },
            }
        })
        .collect();
    CheckReport {
        design: d.code(),
        size: d.size(),
        states: g.states.len(),
        transitions: g.transitions,
        verdicts,
        silent,
        debt,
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
    let system = |x: usize| {
        let mut s = format!(
            "{} {}",
            SYS[x],
            match d.create[x] {
                Create::Plain => "creates plain",
                Create::OrReturn => "creates or returns under the key",
                Create::Replace => "replaces under the key",
            }
        );
        if d.find[x] {
            s.push_str(", found by key");
        }
        if d.record[x] {
            s.push_str(", its id recorded after the call");
        }
        s
    };
    let calls = format!("{}; {}", system(L), system(P));
    if d.create.iter().all(|&c| c != Create::Plain) {
        names.push("idempotent calls (keyed by the transaction)".to_string());
    }
    let mut cleanup = Vec::new();
    if d.compensates() {
        let which: Vec<String> = REVERSE
            .iter()
            .filter(|&&x| d.comp[x])
            .map(|&x| {
                if d.in_catch && d.guard[x] != Guard::Any {
                    format!("{} (in the catch: {})", SYS[x], d.guard[x].text())
                } else {
                    SYS[x].to_string()
                }
            })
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
    /// Contain a smaller valid design.
    pub skipped: usize,
    /// Have a find nothing uses: they behave as a smaller design, which is invalid.
    pub equivalent: usize,
    pub valid: usize,
}

/// Whether the design finds a resource by key where nothing looks for it: no compensation
/// of that system, and no reconciliation.
fn idle_find(d: &Design) -> bool {
    [L, P]
        .into_iter()
        .any(|x| d.find[x] && !d.comp[x] && !d.reconcile)
}

#[derive(Clone, Debug, Serialize)]
pub struct Need {
    /// What was removed or undone.
    pub without: String,
    pub design: String,
    /// Every property the smaller design breaks; the trace is for the first. Empty when
    /// the change cannot be undone alone, or when the design still holds without it.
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

/// A smallest set of faults, among the configuration's, under which a design breaks a
/// property: removing any one of them, it holds every property.
#[derive(Clone, Debug, Serialize)]
pub struct Cause {
    pub faults: Vec<Fault>,
    /// Every property it breaks under these faults; the trace is for the first.
    pub breaks: Vec<Prop>,
    pub trace: Vec<String>,
    /// The kind of each step of the trace.
    #[serde(skip)]
    pub kinds: Vec<&'static str>,
    /// The code each step of the trace models, when sources are given.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<Vec<String>>,
    pub end: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Current {
    pub name: String,
    /// The verdicts under every fault of the configuration.
    pub check: CheckReport,
    pub causes: Vec<Cause>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SearchReport {
    pub config: Config,
    pub space: usize,
    pub checked: usize,
    pub skipped: usize,
    pub equivalent: usize,
    pub states: u64,
    pub transitions: u64,
    pub elapsed_ms: u128,
    pub by_size: Vec<SizeRow>,
    /// The design as first described, without key, and with both calls keyed.
    pub current: Vec<Current>,
    pub solutions: Vec<Solution>,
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
                kinds: f.kinds.clone(),
                sources: vec![],
                end: f.end.clone(),
            });
        }
    }
    out
}

fn current(name: &str, d: &Design, cfg: &Config) -> Current {
    Current {
        name: name.to_string(),
        check: check(d, cfg),
        causes: causes(d, cfg),
    }
}

fn need(without: String, smaller: Option<Design>, cfg: &Config) -> Need {
    let Some(smaller) = smaller else {
        return Need {
            without,
            design: String::new(),
            breaks: vec![],
            trace: vec![],
            end: "cannot be undone alone: the compensations would run nowhere".to_string(),
        };
    };
    let c = check(&smaller, cfg);
    match c.first_failure() {
        Some(f) => Need {
            without,
            design: smaller.code(),
            breaks: c.broken(),
            trace: f.trace.clone(),
            end: f.end.clone(),
        },
        None => Need {
            without,
            design: smaller.code(),
            breaks: vec![],
            trace: vec![],
            end: "still holds every property".to_string(),
        },
    }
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
    let mut equivalent = 0;
    let mut i = 0;
    while i < all.len() {
        let size = all[i].size();
        let j = i + all[i..].iter().take_while(|d| d.size() == size).count();
        let (mut c, mut s, mut e, mut v) = (0, 0, 0, 0);
        let mut newly = Vec::new();
        for d in &all[i..j] {
            if deletions(d).iter().any(|(_, e)| dominated.contains(e)) {
                s += 1;
                newly.push(*d);
                continue;
            }
            if idle_find(d) {
                // It behaves as the design without that find, one smaller. That one is
                // invalid, or it would be in `dominated` and this one skipped above.
                e += 1;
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
        equivalent += e;
        by_size.push(SizeRow {
            size,
            designs: j - i,
            checked: c,
            skipped: s,
            equivalent: e,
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
                .map(|(without, smaller)| need(without, Some(smaller), cfg))
                .collect(),
        })
        .collect();
    let mut current_designs = vec![current("as described, no key", &Design::described(), cfg)];
    if cfg.keys {
        current_designs.push(current(
            "as described, both calls create-or-return and found by key",
            &Design::described_keyed(),
            cfg,
        ));
    }
    SearchReport {
        config: cfg.clone(),
        space: total,
        checked,
        skipped,
        equivalent,
        states,
        transitions,
        elapsed_ms,
        by_size,
        current: current_designs,
        solutions,
    }
}

// ---------------------------------------------------------------------------
// Repair: the fewest changes that make a design hold

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Create(usize),
    Find(usize),
    Record(usize),
    Comp(usize),
    Guard(usize),
    InCatch,
    AtGiveUp,
    Persisted,
    Reconcile,
}

const FIELDS: [Field; 14] = [
    Field::Create(L),
    Field::Create(P),
    Field::Find(L),
    Field::Find(P),
    Field::Record(L),
    Field::Record(P),
    Field::Comp(L),
    Field::Comp(P),
    Field::Guard(L),
    Field::Guard(P),
    Field::InCatch,
    Field::AtGiveUp,
    Field::Persisted,
    Field::Reconcile,
];

fn add_remove(on: bool, what: &str) -> String {
    format!("{} {what}", if on { "add" } else { "remove" })
}

impl Field {
    /// Whether the field has an effect in `d`.
    fn relevant(self, d: &Design) -> bool {
        match self {
            Field::Guard(x) => d.comp[x] && d.in_catch,
            Field::InCatch | Field::AtGiveUp | Field::Persisted => d.compensates(),
            _ => true,
        }
    }

    fn same(self, a: &Design, b: &Design) -> bool {
        match self {
            Field::Create(x) => a.create[x] == b.create[x],
            Field::Find(x) => a.find[x] == b.find[x],
            Field::Record(x) => a.record[x] == b.record[x],
            Field::Comp(x) => a.comp[x] == b.comp[x],
            Field::Guard(x) => a.guard[x] == b.guard[x],
            Field::InCatch => a.in_catch == b.in_catch,
            Field::AtGiveUp => a.at_give_up == b.at_give_up,
            Field::Persisted => a.persisted == b.persisted,
            Field::Reconcile => a.reconcile == b.reconcile,
        }
    }

    fn differs(self, a: &Design, b: &Design) -> bool {
        self.relevant(a) && self.relevant(b) && !self.same(a, b)
    }

    /// `to`, with this field as in `from`.
    fn revert(self, to: &Design, from: &Design) -> Design {
        let mut e = *to;
        match self {
            Field::Create(x) => e.create[x] = from.create[x],
            Field::Find(x) => e.find[x] = from.find[x],
            Field::Record(x) => e.record[x] = from.record[x],
            Field::Comp(x) => e.comp[x] = from.comp[x],
            Field::Guard(x) => e.guard[x] = from.guard[x],
            Field::InCatch => e.in_catch = from.in_catch,
            Field::AtGiveUp => e.at_give_up = from.at_give_up,
            Field::Persisted => e.persisted = from.persisted,
            Field::Reconcile => e.reconcile = from.reconcile,
        }
        e
    }

    /// The designs with this field changed.
    fn alternatives(self, d: &Design, cfg: &Config) -> Vec<Design> {
        let with = |f: &dyn Fn(&mut Design)| {
            let mut e = *d;
            f(&mut e);
            e
        };
        match self {
            Field::Create(_) | Field::Find(_) if !cfg.keys => vec![],
            Field::Create(x) => Create::ALL
                .into_iter()
                .filter(|&c| c != d.create[x])
                .map(|c| with(&|e| e.create[x] = c))
                .collect(),
            Field::Guard(x) => Guard::ALL
                .into_iter()
                .filter(|&g| g != d.guard[x])
                .map(|g| with(&|e| e.guard[x] = g))
                .collect(),
            Field::Find(x) => vec![with(&|e| e.find[x] = !d.find[x])],
            Field::Record(x) => vec![with(&|e| e.record[x] = !d.record[x])],
            // A first compensation needs a place to run.
            Field::Comp(x) if !d.compensates() => vec![
                with(&|e| {
                    e.comp[x] = true;
                    e.in_catch = true;
                }),
                with(&|e| {
                    e.comp[x] = true;
                    e.at_give_up = true;
                }),
            ],
            Field::Comp(x) => vec![with(&|e| e.comp[x] = !d.comp[x])],
            Field::InCatch => vec![with(&|e| e.in_catch = !d.in_catch)],
            Field::AtGiveUp => vec![with(&|e| e.at_give_up = !d.at_give_up)],
            Field::Persisted => vec![with(&|e| e.persisted = !d.persisted)],
            Field::Reconcile => vec![with(&|e| e.reconcile = !d.reconcile)],
        }
    }

    fn change(self, from: &Design, to: &Design) -> String {
        match self {
            Field::Create(x) => format!(
                "call({}) {}, instead of {}",
                SYS[x],
                to.create[x].code(),
                from.create[x].code()
            ),
            Field::Find(x) => add_remove(to.find[x], &format!("find by key at {}", SYS[x])),
            Field::Record(x) => add_remove(to.record[x], &format!("tx(S:{})", SYS[x])),
            Field::Comp(x) => add_remove(to.comp[x], &format!("comp({})", SYS[x])),
            Field::Guard(x) => format!(
                "comp({}) in the catch: {}, instead of {}",
                SYS[x],
                to.guard[x].text(),
                from.guard[x].text()
            ),
            Field::InCatch => add_remove(to.in_catch, "the compensation in the catch"),
            Field::AtGiveUp => add_remove(to.at_give_up, "the compensation at give-up"),
            Field::Persisted => {
                if to.persisted {
                    "record the compensations owed (tx(S:owe ...)), retried until done".to_string()
                } else {
                    "compensations tried once, instead of recorded as owed".to_string()
                }
            }
            Field::Reconcile => add_remove(to.reconcile, "the reconciliation"),
        }
    }
}

fn changed(from: &Design, to: &Design) -> Vec<Field> {
    FIELDS.into_iter().filter(|f| f.differs(from, to)).collect()
}

fn around(d: Design, start: usize, k: usize, cfg: &Config, out: &mut Vec<Design>) {
    if k == 0 {
        out.push(d);
        return;
    }
    for (i, f) in FIELDS.iter().enumerate().skip(start) {
        for e in f.alternatives(&d, cfg) {
            around(e, i + 1, k - 1, cfg, out);
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Repair {
    pub design: String,
    pub size: usize,
    pub states: usize,
    pub transitions: usize,
    pub changes: Vec<String>,
    /// Each change undone alone.
    pub needs: Vec<Need>,
    /// The operations the repaired design still holds without, each removed alone.
    pub removable: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct RepairReport {
    /// The fewest changes that make the design hold, if within the bound.
    pub distance: Option<usize>,
    pub bound: usize,
    /// Designs checked, at every distance up to the answer.
    pub checked: usize,
    pub repairs: Vec<Repair>,
}

/// The designs that hold every property of `cfg` with the fewest changes from `from`,
/// up to `bound` changes. A change sets one hole or one guard of one system, or one
/// choice of the compensations.
pub fn repair(from: &Design, cfg: &Config, bound: usize) -> (RepairReport, Vec<Design>) {
    let from = from
        .normalize()
        .expect("a design that compensates somewhere");
    let mut seen: HashSet<Design> = HashSet::from([from]);
    let mut checked = 0;
    for k in 1..=bound {
        let mut layer = Vec::new();
        around(from, 0, k, cfg, &mut layer);
        let mut found = Vec::new();
        for e in layer {
            let Some(e) = e.normalize() else { continue };
            if changed(&from, &e).len() != k || !seen.insert(e) {
                continue;
            }
            checked += 1;
            let r = check(&e, cfg);
            if r.valid() {
                found.push((e, r));
            }
        }
        if found.is_empty() {
            continue;
        }
        found.sort_by_key(|(e, _)| (e.size(), *e));
        let designs = found.iter().map(|(e, _)| *e).collect();
        let repairs = found
            .into_iter()
            .map(|(e, r)| {
                let fields = changed(&from, &e);
                Repair {
                    design: e.code(),
                    size: e.size(),
                    states: r.states,
                    transitions: r.transitions,
                    changes: fields.iter().map(|f| f.change(&from, &e)).collect(),
                    needs: fields
                        .iter()
                        .map(|f| need(f.change(&from, &e), f.revert(&e, &from).normalize(), cfg))
                        .collect(),
                    removable: deletions(&e)
                        .into_iter()
                        .filter(|(_, smaller)| check(smaller, cfg).valid())
                        .map(|(without, _)| without)
                        .collect(),
                }
            })
            .collect();
        return (
            RepairReport {
                distance: Some(k),
                bound,
                checked,
                repairs,
            },
            designs,
        );
    }
    (
        RepairReport {
            distance: None,
            bound,
            checked,
            repairs: vec![],
        },
        vec![],
    )
}

/// Designs to compare how runs end: the design as first described, and the minimal
/// designs of the default search.
pub fn references(cfg: &Config) -> Vec<(String, Design)> {
    let mut out = vec![("as described, no key".to_string(), Design::described())];
    if !cfg.keys {
        return out;
    }
    let keyed = Design {
        create: [Create::OrReturn; 2],
        find: [true; 2],
        ..Design::default()
    };
    out.push(("as described, keyed".to_string(), Design::described_keyed()));
    out.push((
        "as built, call(P) create-or-return, and a reconciliation".to_string(),
        Design {
            create: [Create::Replace, Create::OrReturn],
            reconcile: true,
            ..Design::real()
        },
    ));
    out.push((
        "reconciliation".to_string(),
        Design {
            reconcile: true,
            ..keyed
        },
    ));
    out.push((
        "owed at give-up".to_string(),
        Design {
            comp: [true, true],
            at_give_up: true,
            persisted: true,
            ..keyed
        },
    ));
    out.push((
        "owed in the catch".to_string(),
        Design {
            comp: [true, true],
            in_catch: true,
            persisted: true,
            ..keyed
        },
    ));
    out
}

#[derive(Clone, Debug, Serialize)]
pub struct EndsRow {
    pub name: String,
    /// Checked against every property.
    pub check: CheckReport,
}

#[derive(Clone, Debug, Serialize)]
pub struct RealReport {
    pub config: Config,
    pub real: Current,
    pub repair: RepairReport,
    /// How the runs of the design as built, its repairs and the reference designs end.
    pub ends: Vec<EndsRow>,
    pub elapsed_ms: u128,
}

/// Fills the code each step of the causes' traces models, from the sources.
pub fn cite(causes: &mut [Cause], sources: &Sources) {
    for c in causes {
        c.sources = c.kinds.iter().map(|k| sources.step(k)).collect();
    }
}

/// Fills the code each step of the as-built design's traces models, from the sources.
pub fn cite_real(r: &mut RealReport, sources: &Sources) {
    cite(&mut r.real.causes, sources);
}

/// The design as built: its verdicts, the smallest sets of faults that break it, the
/// fewest changes that make it hold, and how the runs of each design end.
pub fn real_report(cfg: &Config) -> RealReport {
    let start = Instant::now();
    let d = Design::real();
    let real = current("as built", &d, cfg);
    let (repair, repaired) = repair(&d, cfg, 6);
    let every = Config {
        props: PROPS.to_vec(),
        ..cfg.clone()
    };
    let mut rows = vec![("as built".to_string(), d)];
    rows.extend(
        repaired
            .into_iter()
            .enumerate()
            .map(|(i, e)| (format!("repair {}", i + 1), e)),
    );
    for (name, e) in references(cfg) {
        if !rows.iter().any(|(_, f)| *f == e) {
            rows.push((name, e));
        }
    }
    let ends = rows
        .into_iter()
        .map(|(name, e)| EndsRow {
            name,
            check: check(&e, &every),
        })
        .collect();
    RealReport {
        config: cfg.clone(),
        real,
        repair,
        ends,
        elapsed_ms: start.elapsed().as_millis(),
    }
}

// ---------------------------------------------------------------------------
// Text

fn props_text(ps: &[Prop]) -> String {
    ps.iter().map(|p| p.code()).collect::<Vec<_>>().join(", ")
}

fn faults_text(cfg: &Config) -> String {
    if cfg.faults.is_empty() {
        return "none".to_string();
    }
    cfg.faults
        .iter()
        .map(|&f| {
            if f == Fault::DeleteFails && cfg.delete_always {
                "delete-fails (always, for one resource)"
            } else {
                f.code()
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn header(o: &mut String, title: &str, cfg: &Config) {
    use std::fmt::Write;
    let _ = writeln!(
        o,
        "{title}: one transaction, {} attempt(s); faults: {} (each at most {} time(s)); properties: {}",
        cfg.attempts,
        faults_text(cfg),
        cfg.budget,
        props_text(&cfg.props)
    );
    let _ = writeln!(
        o,
        "Readings: {}; {}",
        if cfg.count_in_catch {
            "the catch counts an attempt, last (a crashed attempt is not counted)"
        } else {
            "the job counts an attempt when it starts it (a crashed attempt is counted)"
        },
        if cfg.keys {
            "the external systems accept a key"
        } else {
            "the external systems accept no key"
        }
    );
}

fn breaks_line(breaks: &[Prop]) -> String {
    match breaks.split_first() {
        None => "holds".to_string(),
        Some((first, [])) => format!("breaks {}", first.code()),
        Some((first, rest)) => format!("breaks {} (also {})", first.code(), props_text(rest)),
    }
}

fn render_current(o: &mut String, cur: &Current, cfg: &Config) {
    use std::fmt::Write;
    let c = &cur.check;
    let _ = writeln!(o, "\nThe design {}: {}", cur.name, c.design);
    let broken = c.broken();
    if broken.is_empty() {
        let _ = writeln!(
            o,
            "  holds {} ({} states)",
            props_text(&cfg.props),
            c.states
        );
        return;
    }
    let _ = writeln!(
        o,
        "  breaks {}; the smallest sets of faults that break it:",
        props_text(&broken)
    );
    for cause in &cur.causes {
        let fs: Vec<&str> = cause.faults.iter().map(|f| f.code()).collect();
        let _ = writeln!(
            o,
            "    {{{}}}: {}",
            if fs.is_empty() {
                "no fault".to_string()
            } else {
                fs.join(", ")
            },
            breaks_line(&cause.breaks)
        );
        for (i, t) in cause.trace.iter().enumerate() {
            let _ = writeln!(o, "        {t}");
            if let Some(cited) = cause.sources.get(i).filter(|c| !c.is_empty()) {
                let _ = writeln!(o, "            source: {}", cited.join(", "));
            }
        }
        let _ = writeln!(o, "        {}", cause.end);
    }
}

fn render_needs(o: &mut String, needs: &[Need], label: &dyn Fn(usize, &Need) -> String) {
    use std::fmt::Write;
    for (i, n) in needs.iter().enumerate() {
        let _ = writeln!(o, "    without {}: {}", label(i, n), breaks_line(&n.breaks));
        for t in &n.trace {
            let _ = writeln!(o, "        {t}");
        }
        let _ = writeln!(o, "        {}", n.end);
    }
}

pub fn render_text(r: &SearchReport) -> String {
    use std::fmt::Write;
    let cfg = &r.config;
    let mut o = String::new();
    header(&mut o, "Saga sketch", cfg);
    let _ = writeln!(
        o,
        "Space: {} designs; skipped {} (contain a smaller valid design) and {} (a find nothing uses: as a smaller, invalid design); checked {}: {} states, {} transitions; {} ms",
        r.space, r.skipped, r.equivalent, r.checked, r.states, r.transitions, r.elapsed_ms
    );
    for cur in &r.current {
        render_current(&mut o, cur, cfg);
    }
    let _ = writeln!(o, "\nsize  designs  checked  skipped  idle-find  valid");
    for s in &r.by_size {
        let _ = writeln!(
            o,
            "{:>4}  {:>7}  {:>7}  {:>7}  {:>9}  {:>5}",
            s.size, s.designs, s.checked, s.skipped, s.equivalent, s.valid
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
        render_needs(&mut o, &s.needs, &|_, n| n.without.clone());
    }
    o
}

pub fn render_real(r: &RealReport) -> String {
    use std::fmt::Write;
    let cfg = &r.config;
    let mut o = String::new();
    header(&mut o, "Saga sketch, the design as built", cfg);
    render_current(&mut o, &r.real, cfg);
    let rep = &r.repair;
    match rep.distance {
        None => {
            let _ = writeln!(
                o,
                "\nRepairs: no design within {} changes holds {} ({} designs checked)",
                rep.bound,
                props_text(&cfg.props),
                rep.checked
            );
        }
        Some(k) => {
            let _ = writeln!(
                o,
                "\nRepairs: the fewest changes that make it hold {}: {k} ({} designs checked within {k} changes); {} design(s):",
                props_text(&cfg.props),
                rep.checked,
                rep.repairs.len()
            );
        }
    }
    for (i, p) in rep.repairs.iter().enumerate() {
        let _ = writeln!(o, "\n[{}] size {}: {}", i + 1, p.size, p.design);
        for (j, c) in p.changes.iter().enumerate() {
            let _ = writeln!(o, "    change {}: {c}", j + 1);
        }
        let _ = writeln!(
            o,
            "    verified: {} ({} states, {} transitions)",
            props_text(&cfg.props),
            p.states,
            p.transitions
        );
        render_needs(&mut o, &p.needs, &|j, _| format!("change {}", j + 1));
        if p.removable.is_empty() {
            let _ = writeln!(o, "    removing any one operation breaks it");
        } else {
            let _ = writeln!(
                o,
                "    still holds without any one of: {}",
                p.removable.join("; ")
            );
        }
    }
    let _ = writeln!(
        o,
        "\nHow the runs end, every property checked ({}):",
        props_text(&PROPS)
    );
    for row in &r.ends {
        let c = &row.check;
        let _ = writeln!(o, "\n  {}: {}", row.name, c.design);
        let broken = c.broken();
        let _ = writeln!(
            o,
            "    {}",
            if broken.is_empty() {
                "holds every property".to_string()
            } else {
                format!("breaks {}", props_text(&broken))
            }
        );
        let _ = writeln!(
            o,
            "    silent orphan: {}",
            c.silent.as_ref().map_or("none", |e| e.end.as_str())
        );
        let _ = writeln!(
            o,
            "    visible debt: {}",
            c.debt.as_ref().map_or("none", |e| e.end.as_str())
        );
    }
    let _ = writeln!(o, "\n{} ms in all", r.elapsed_ms);
    o
}
