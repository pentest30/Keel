//! Sketch, presence variant (`keel sketch --presence`): an experiment apart from the
//! catalogue, like `sketch_saga.rs`, on another case. The decision reads one store and
//! writes another, which the catalogue's vocabulary does not express.
//!
//! The case, described generically: a chat service shows each user's presence. A
//! registry in a cache holds one entry per open connection of the user, stamped with its
//! last refresh; the status (online, offline, or busy, a status the user sets) lives in a
//! database row.
//!
//! As built:
//!
//! - a connection's open handler adds its entry, loads the row and saves `online`;
//! - its close handler, which runs only once the open handler is done, removes the entry,
//!   reads the registry, deletes the entries it read as expired and, if no fresh entry
//!   is left, loads the row and saves `offline`;
//! - a live client refreshes its entry periodically (heartbeat), which recreates it if it
//!   was deleted; an entry not refreshed for its time to live reads as expired;
//! - a save writes the new status when it differs from the value loaded, whatever the
//!   row holds by then (no version), and leaves a busy status alone, judged on the value
//!   loaded.
//!
//! Every await of the handlers is one atomic step; the steps of different handlers
//! interleave freely, which covers a close detected late. A client sends a heartbeat
//! while connected; the server handles it later, possibly after the close handler, unless
//! a hypothesis says otherwise: `heartbeat_write_before_close`, the heartbeat's first step
//! (its entry write) comes before the close handler starts, the rest of a heartbeat that
//! recomputes may come after; `heartbeat_before_close`, the whole heartbeat does, which
//! implies the first.
//!
//! The holes:
//!
//! - `cache`: `separate` (as built: change the entry, read, delete the expired entries,
//!   one operation each) or `atomic` (one script does all three, counts the fresh entries
//!   and, with a versioned write, increments the user's version counter);
//! - `write`: `loaded` (as built), `guarded` (one update with no load and no version: the
//!   new status, only if the row's status is not busy) or `versioned` (one conditional
//!   update: the recomputed status and the script's version, only if the row's version is
//!   lower and its status is not busy). `versioned` needs `atomic`; every handler then
//!   writes the recomputed status;
//! - `hb`: the heartbeat also recomputes the status, with the design's cache and write;
//! - `rec`: a periodic reconciler recomputes the status, likewise;
//! - `tomb`: the close handler marks its connection closed in the step that removes the
//!   entry, and a heartbeat writes its entry only if its connection is not marked (a
//!   script checks the mark, then writes);
//! - `excl`: the close handler's read leaves out its own connection's entry, which a late
//!   heartbeat may have written back. It changes something only in `separate` without
//!   `tomb`: elsewhere the close handler's read never sees its own entry.
//!
//! Faults, each at most once: `lapse`, a live connection's entry expires (missed
//! heartbeats); `crash`, a handler, a heartbeat or a reconciler run stops between two
//! steps, or a live connection dies with no close handler, and the connection it served
//! is gone. On request, the user sets busy once (load, then save).
//!
//! Properties:
//!
//! - `converge`: once clients and faults stop, the status ends right and stays right:
//!   busy if the user set it, otherwise online if and only if a connection is live.
//!   Under strong fairness of the steady steps (handler steps, heartbeats, the expiry of
//!   a closed connection's entry, the reconciler), a run that no longer opens, closes or
//!   fails ends in a bottom component of the graph of steady steps and visits each of
//!   its states: every state of every reachable bottom component must be right.
//! - `manual`: once the user's busy status is saved, the row stays busy.
//!
//! Connections are interchangeable: each state is replaced by the least of its
//! permutations of the connections (symmetry reduction), and a counterexample is replayed
//! on concrete states, so that its connection names stay consistent. Versions are only
//! compared, so each state renumbers them densely, keeping their order: the state space
//! stays finite although heartbeats and reconciler runs repeat forever.

use crate::explore::{self, System};
use crate::liveness::{Bottoms, bottom_components, fair_cycle_in};
use crate::sourcing::{
    Export, ExportStep, Hypothesis, HypothesisUse, Sources, StateField, StepKind,
};
use serde::Serialize;
use std::fmt::Write as _;

pub const MAX_CONN: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Cache {
    /// Change the entry, read the registry, delete the expired entries: one operation
    /// each.
    Separate,
    /// One script changes the entry, deletes the expired entries, counts the fresh ones
    /// and, with a versioned write, increments the user's version counter.
    Atomic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Write {
    /// Load the row, then save the new status if it differs from the value loaded.
    Loaded,
    /// One update with no load and no version: the new status, only if the row's status
    /// is not busy.
    Guarded,
    /// One conditional update: the recomputed status and the script's version, only if
    /// the row's version is lower and its status is not busy.
    Versioned,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct Design {
    pub cache: Cache,
    pub write: Write,
    pub heartbeat_recomputes: bool,
    pub reconciler: bool,
    pub tombstone: bool,
    /// The close handler's read leaves out its own connection's entry.
    pub close_excludes_own: bool,
}

impl Design {
    pub const AS_BUILT: Design = Design {
        cache: Cache::Separate,
        write: Write::Loaded,
        heartbeat_recomputes: false,
        reconciler: false,
        tombstone: false,
        close_excludes_own: false,
    };

    /// Every valid design, the fewest changes from the design as built first. A guarded
    /// write counts as within a versioned one, whose update also checks busy. `excl` only
    /// where it changes something: `separate` without `tomb`.
    pub fn all() -> Vec<Design> {
        let mut v = Vec::new();
        for cache in [Cache::Separate, Cache::Atomic] {
            for write in [Write::Loaded, Write::Guarded, Write::Versioned] {
                if write == Write::Versioned && cache == Cache::Separate {
                    continue;
                }
                for heartbeat_recomputes in [false, true] {
                    for reconciler in [false, true] {
                        for tombstone in [false, true] {
                            for close_excludes_own in [false, true] {
                                if close_excludes_own && (cache == Cache::Atomic || tombstone) {
                                    continue;
                                }
                                v.push(Design {
                                    cache,
                                    write,
                                    heartbeat_recomputes,
                                    reconciler,
                                    tombstone,
                                    close_excludes_own,
                                });
                            }
                        }
                    }
                }
            }
        }
        v.sort_by_key(Design::changes);
        v
    }

    /// The changes from the design as built.
    pub fn changes(&self) -> usize {
        usize::from(self.cache == Cache::Atomic)
            + usize::from(self.write != Write::Loaded)
            + usize::from(self.heartbeat_recomputes)
            + usize::from(self.reconciler)
            + usize::from(self.tombstone)
            + usize::from(self.close_excludes_own)
    }

    /// Every change of `self` is also made by `other`.
    pub fn within(&self, other: &Design) -> bool {
        (self.cache == Cache::Separate || other.cache == Cache::Atomic)
            && (self.write == Write::Loaded
                || self.write == other.write
                || (self.write == Write::Guarded && other.write == Write::Versioned))
            && (!self.heartbeat_recomputes || other.heartbeat_recomputes)
            && (!self.reconciler || other.reconciler)
            && (!self.tombstone || other.tombstone)
            && (!self.close_excludes_own || other.close_excludes_own)
    }

    pub fn code(&self) -> String {
        let mut s = match (self.cache, self.write) {
            (Cache::Separate, Write::Loaded) => "separate+loaded",
            (Cache::Atomic, Write::Loaded) => "atomic+loaded",
            (Cache::Separate, Write::Guarded) => "separate+guarded",
            (Cache::Atomic, Write::Guarded) => "atomic+guarded",
            (_, Write::Versioned) => "atomic+versioned",
        }
        .to_string();
        if self.heartbeat_recomputes {
            s.push_str("+hb");
        }
        if self.reconciler {
            s.push_str("+rec");
        }
        if self.tombstone {
            s.push_str("+tomb");
        }
        if self.close_excludes_own {
            s.push_str("+excl");
        }
        s
    }

    pub fn parse(code: &str) -> Option<Design> {
        let mut d = Design::AS_BUILT;
        for part in code.split('+') {
            match part {
                "separate" => d.cache = Cache::Separate,
                "atomic" => d.cache = Cache::Atomic,
                "loaded" => d.write = Write::Loaded,
                "guarded" => d.write = Write::Guarded,
                "versioned" => d.write = Write::Versioned,
                "hb" => d.heartbeat_recomputes = true,
                "rec" => d.reconciler = true,
                "tomb" => d.tombstone = true,
                "excl" => d.close_excludes_own = true,
                _ => return None,
            }
        }
        (d.write != Write::Versioned || d.cache == Cache::Atomic).then_some(d)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fault {
    /// A live connection's entry expires: its heartbeats were missed.
    Lapse,
    /// A handler, a heartbeat or a reconciler run stops between two steps, or a live
    /// connection dies with no close handler.
    Crash,
}

impl Fault {
    pub fn name(self) -> &'static str {
        match self {
            Fault::Lapse => "lapse",
            Fault::Crash => "crash",
        }
    }

    pub fn parse(s: &str) -> Option<Fault> {
        match s {
            "lapse" => Some(Fault::Lapse),
            "crash" => Some(Fault::Crash),
            _ => None,
        }
    }
}

/// The fault sets the matrix checks, the empty one first.
pub fn fault_sets() -> Vec<Vec<Fault>> {
    vec![
        vec![],
        vec![Fault::Lapse],
        vec![Fault::Crash],
        vec![Fault::Lapse, Fault::Crash],
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Prop {
    Converge,
    Manual,
}

#[derive(Clone, Debug)]
pub struct Config {
    /// Connections opened over a run, at most once each: 1 to `MAX_CONN`.
    pub connections: usize,
    pub faults: Vec<Fault>,
    /// The user sets busy once.
    pub manual: bool,
    /// Hypothesis: a connection's heartbeat (a call on the connection) is done before its
    /// close handler starts. Withdrawn, a heartbeat sent just before the close can write
    /// its entry after the close handler removed it, and a heartbeat that recomputes can
    /// save after the close handler.
    pub heartbeat_before_close: bool,
    /// Hypothesis: a connection's heartbeat takes its first step, the entry write, before
    /// its close handler starts; the rest of a heartbeat that recomputes may still come
    /// after the close handler. Implied by `heartbeat_before_close`.
    pub heartbeat_write_before_close: bool,
    pub max_states: usize,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            connections: 2,
            faults: Vec::new(),
            manual: false,
            heartbeat_before_close: false,
            heartbeat_write_before_close: false,
            max_states: 4_000_000,
        }
    }
}

impl Config {
    /// The hypotheses' values this configuration runs with.
    pub fn values(&self) -> Values {
        Values {
            heartbeat_write_before_close: self.heartbeat_write_before_close,
            heartbeat_before_close: self.heartbeat_before_close,
        }
        .effective()
    }

    /// The same configuration under other values of the hypotheses.
    pub fn with_values(&self, v: Values) -> Config {
        Config {
            heartbeat_write_before_close: v.heartbeat_write_before_close,
            heartbeat_before_close: v.heartbeat_before_close,
            ..self.clone()
        }
    }
}

/// One value of each hypothesis of the sketch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Values {
    pub heartbeat_write_before_close: bool,
    pub heartbeat_before_close: bool,
}

impl Values {
    /// The whole heartbeat done before the close implies its entry write done before it.
    pub fn effective(self) -> Values {
        Values {
            heartbeat_write_before_close: self.heartbeat_write_before_close
                || self.heartbeat_before_close,
            ..self
        }
    }

    /// The strongest hypothesis assumed, or `neither`.
    pub fn label(self) -> &'static str {
        let v = self.effective();
        if v.heartbeat_before_close {
            "heartbeat_before_close"
        } else if v.heartbeat_write_before_close {
            "heartbeat_write_before_close"
        } else {
            "neither"
        }
    }

    /// The hypotheses assumed and those withdrawn, by key.
    pub fn split(self) -> (Vec<String>, Vec<String>) {
        let v = self.effective();
        let mut assumed = Vec::new();
        let mut withdrawn = Vec::new();
        for (key, on) in [
            (
                "heartbeat_write_before_close",
                v.heartbeat_write_before_close,
            ),
            ("heartbeat_before_close", v.heartbeat_before_close),
        ] {
            if on {
                assumed.push(key.to_string());
            } else {
                withdrawn.push(key.to_string());
            }
        }
        (assumed, withdrawn)
    }
}

/// The values of the hypotheses to run, from how each is used: the product of each one's
/// values, weakest first, each equivalent run once. An error when the entry write is
/// withdrawn but the whole heartbeat assumed: the second implies the first.
pub fn runs(uses: &[crate::sourcing::HypothesisUse]) -> Result<Vec<Values>, String> {
    use crate::sourcing::Use;
    let how = |key: &str| {
        uses.iter()
            .find(|u| u.key == key)
            .map_or(Use::Withdrawn, |u| u.how)
    };
    let (write, done) = (
        how("heartbeat_write_before_close"),
        how("heartbeat_before_close"),
    );
    if write == Use::Withdrawn && done == Use::Assumed {
        return Err(
            "heartbeat_before_close is assumed but heartbeat_write_before_close withdrawn: the first implies the second"
                .to_string(),
        );
    }
    let mut out: Vec<Values> = Vec::new();
    for &w in write.runs() {
        for &d in done.runs() {
            // A withdrawn entry write rules out the whole heartbeat done first.
            if write == Use::Withdrawn && d {
                continue;
            }
            let v = Values {
                heartbeat_write_before_close: w,
                heartbeat_before_close: d,
            }
            .effective();
            if !out.contains(&v) {
                out.push(v);
            }
        }
    }
    out.sort_by_key(|v| {
        u8::from(v.heartbeat_write_before_close) + u8::from(v.heartbeat_before_close)
    });
    Ok(out)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Status {
    #[default]
    Offline,
    Online,
    Busy,
}

impl Status {
    fn name(self) -> &'static str {
        match self {
            Status::Offline => "offline",
            Status::Online => "online",
            Status::Busy => "busy",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Entry {
    #[default]
    Absent,
    Fresh,
    Expired,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Handler {
    #[default]
    Unopened,
    /// The open handler runs.
    Open,
    /// The open handler is done and the client is connected.
    Idle,
    /// The close handler runs.
    Close,
    Done,
    /// Gone with no close handler (a crash).
    Dead,
}

/// A run of a handler, a heartbeat or the reconciler: its next step and its locals.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Run {
    /// The next step; 0 when no run is in progress.
    pc: u8,
    /// Entries read fresh, and read expired (one bit per connection).
    fresh: u8,
    expired: u8,
    loaded: Status,
    /// The version the script returned, valid when `versioned`.
    v: u8,
    versioned: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Conn {
    /// The client is connected.
    live: bool,
    handler: Handler,
    /// The open or close handler's run.
    run: Run,
    /// A heartbeat the server has yet to handle (it recomputes the status with `hb`).
    hb: Run,
    /// The close handler marked the connection closed (`tomb`).
    closed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct State {
    conns: [Conn; MAX_CONN],
    entries: [Entry; MAX_CONN],
    status: Status,
    /// The row's version, and the user's version counter in the cache.
    ver: u8,
    counter: u8,
    rec: Run,
    /// The user sets busy: 0 not yet, 1 row loaded, 2 saved.
    manual: u8,
    manual_loaded: Status,
    lapses: u8,
    crashes: u8,
}

/// Steps of a run.
const OWN: u8 = 1;
const READ: u8 = 2;
const PURGE: u8 = 3;
const SCRIPT: u8 = 4;
const LOAD: u8 = 5;
const SAVE: u8 = 6;
const WRITE: u8 = 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Who {
    Open(usize),
    Close(usize),
    Beat(usize),
    Rec,
}

fn conn_name(i: usize) -> String {
    format!("c{}", i + 1)
}

impl Who {
    fn name(self) -> String {
        match self {
            Who::Open(i) => format!("{} open handler", conn_name(i)),
            Who::Close(i) => format!("{} close handler", conn_name(i)),
            Who::Beat(i) => format!("{} heartbeat", conn_name(i)),
            Who::Rec => "reconciler".into(),
        }
    }

    /// The change a run makes to its own connection's entry.
    fn own(self) -> Option<(usize, Entry)> {
        match self {
            Who::Open(i) | Who::Beat(i) => Some((i, Entry::Fresh)),
            Who::Close(i) => Some((i, Entry::Absent)),
            Who::Rec => None,
        }
    }
}

/// Who takes a step, named when a trace is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Actor {
    Run(Who),
    Client(usize),
    Cache,
    User,
    Server(usize),
}

impl Actor {
    fn name(self) -> String {
        match self {
            Actor::Run(w) => w.name(),
            Actor::Client(i) => format!("{} client", conn_name(i)),
            Actor::Cache => "cache".into(),
            Actor::User => "user".into(),
            Actor::Server(i) => format!("{} server", conn_name(i)),
        }
    }
}

/// The kinds of step, cited in a sources file as `step.<key>`: what each models in the
/// code base. A kind that only a proposed design takes has no code yet.
pub const STEPS: [StepKind; 33] = [
    kind(
        "open.entry",
        "the open handler writes the connection's entry in the registry",
    ),
    kind(
        "open.script",
        "the open handler's script: writes the entry, deletes the expired ones, reads the registry, takes a version",
    ),
    kind("open.load", "the open handler loads the status row"),
    kind(
        "open.save",
        "the open handler saves the status it decided, unless the value loaded is busy or unchanged",
    ),
    kind(
        "open.write",
        "the open handler updates the status row with a condition the update checks",
    ),
    kind(
        "close.entry",
        "the close handler removes the connection's entry",
    ),
    kind("close.read", "the close handler reads the registry"),
    kind(
        "close.purge",
        "the close handler deletes the entries it read as expired",
    ),
    kind(
        "close.script",
        "the close handler's script: removes the entry, deletes the expired ones, reads the registry",
    ),
    kind("close.load", "the close handler loads the status row"),
    kind(
        "close.save",
        "the close handler saves the status it decided, unless the value loaded is busy or unchanged",
    ),
    kind(
        "close.write",
        "the close handler updates the status row with a condition the update checks",
    ),
    kind(
        "heartbeat.entry",
        "the server handles a heartbeat: writes the connection's entry",
    ),
    kind("heartbeat.read", "the heartbeat reads the registry"),
    kind(
        "heartbeat.purge",
        "the heartbeat deletes the entries it read as expired",
    ),
    kind(
        "heartbeat.script",
        "the heartbeat's script: writes the entry, deletes the expired ones, reads the registry",
    ),
    kind("heartbeat.load", "the heartbeat loads the status row"),
    kind(
        "heartbeat.save",
        "the heartbeat saves the status it decided, unless the value loaded is busy or unchanged",
    ),
    kind(
        "heartbeat.write",
        "the heartbeat updates the status row with a condition the update checks",
    ),
    kind("reconciler.read", "the reconciler reads the registry"),
    kind(
        "reconciler.purge",
        "the reconciler deletes the entries it read as expired",
    ),
    kind(
        "reconciler.script",
        "the reconciler's script: deletes the expired entries, reads the registry",
    ),
    kind("reconciler.load", "the reconciler loads the status row"),
    kind(
        "reconciler.save",
        "the reconciler saves the status it decided, unless the value loaded is busy or unchanged",
    ),
    kind(
        "reconciler.write",
        "the reconciler updates the status row with a condition the update checks",
    ),
    kind(
        "client.open",
        "a client opens a connection; the server runs the open handler",
    ),
    kind(
        "client.close",
        "a client closes its connection; the server runs the close handler",
    ),
    kind("client.heartbeat", "a connected client sends a heartbeat"),
    kind(
        "cache.expiry",
        "the entry of a connection no client refreshes expires",
    ),
    kind("user.load", "the user sets busy: the row is loaded"),
    kind("user.save", "the user's busy status is saved"),
    kind(
        "fault.lapse",
        "a live connection's heartbeats are missed and its entry expires",
    ),
    kind(
        "fault.crash",
        "a server stops: a handler, a heartbeat or a reconciler run stops between two steps, or a connection dies with no close handler",
    ),
];

const fn kind(key: &'static str, text: &'static str) -> StepKind {
    StepKind { key, text }
}

/// The hypotheses of the presence sketch, cited in a sources file as
/// `assumes.<key>` or under `contradicted_by`.
pub const HYPOTHESES: [Hypothesis; 2] = [
    Hypothesis {
        key: "heartbeat_write_before_close",
        statement: "a connection's heartbeat writes its entry (its first step) before its close handler starts; the rest of a heartbeat that recomputes may come after",
    },
    Hypothesis {
        key: "heartbeat_before_close",
        statement: "a connection's heartbeat (a call on the connection) is done before its close handler starts",
    },
];

/// The kind of the next step of run `w`, at `pc`.
fn run_kind(w: Who, pc: u8) -> &'static str {
    const RUN: [[&str; 7]; 4] = [
        [
            "open.entry",
            "",
            "",
            "open.script",
            "open.load",
            "open.save",
            "open.write",
        ],
        [
            "close.entry",
            "close.read",
            "close.purge",
            "close.script",
            "close.load",
            "close.save",
            "close.write",
        ],
        [
            "heartbeat.entry",
            "heartbeat.read",
            "heartbeat.purge",
            "heartbeat.script",
            "heartbeat.load",
            "heartbeat.save",
            "heartbeat.write",
        ],
        [
            "",
            "reconciler.read",
            "reconciler.purge",
            "reconciler.script",
            "reconciler.load",
            "reconciler.save",
            "reconciler.write",
        ],
    ];
    let role = match w {
        Who::Open(_) => 0,
        Who::Close(_) => 1,
        Who::Beat(_) => 2,
        Who::Rec => 3,
    };
    let k = RUN[role][(pc - OWN) as usize];
    debug_assert!(!k.is_empty(), "no kind for {w:?} at {pc}");
    k
}

fn run_of(s: &State, w: Who) -> Run {
    match w {
        Who::Open(i) | Who::Close(i) => s.conns[i].run,
        Who::Beat(i) => s.conns[i].hb,
        Who::Rec => s.rec,
    }
}

fn run_mut(s: &mut State, w: Who) -> &mut Run {
    match w {
        Who::Open(i) | Who::Close(i) => &mut s.conns[i].run,
        Who::Beat(i) => &mut s.conns[i].hb,
        Who::Rec => &mut s.rec,
    }
}

fn first_pc(d: &Design, w: Who) -> u8 {
    match w {
        Who::Open(_) if d.write == Write::Versioned => SCRIPT,
        Who::Open(_) => OWN,
        Who::Beat(_) if !d.heartbeat_recomputes => OWN,
        _ if d.cache == Cache::Atomic => SCRIPT,
        Who::Rec => READ,
        _ => OWN,
    }
}

/// The step after the registry is read: with a versioned write, every run writes; else a
/// close handler that saw a fresh entry is done, and the others write or load the row.
fn after_read(d: &Design, w: Who, fresh: u8) -> u8 {
    match d.write {
        Write::Versioned => WRITE,
        _ if matches!(w, Who::Close(_)) && fresh != 0 => 0,
        Write::Guarded => WRITE,
        Write::Loaded => LOAD,
    }
}

/// The entry a run leaves out of its read: with `excl`, the close handler's own.
fn left_out(d: &Design, w: Who) -> u8 {
    match w {
        Who::Close(i) if d.close_excludes_own => 1 << i,
        _ => 0,
    }
}

/// How a read names the entry it left out, when that entry was fresh.
fn left_out_name(fresh: u8, out: u8) -> String {
    if fresh & out != 0 {
        format!(" (its own {} left out)", set(fresh & out))
    } else {
        String::new()
    }
}

fn recomputed(fresh: u8) -> Status {
    if fresh != 0 {
        Status::Online
    } else {
        Status::Offline
    }
}

/// What a run writes: the open handler writes online without reading the registry; the
/// others write the status they computed from it.
fn target(w: Who, fresh: u8) -> Status {
    match w {
        Who::Open(_) => Status::Online,
        _ => recomputed(fresh),
    }
}

fn read(s: &State) -> (u8, u8) {
    let (mut fresh, mut expired) = (0, 0);
    for (i, e) in s.entries.iter().enumerate() {
        match e {
            Entry::Fresh => fresh |= 1 << i,
            Entry::Expired => expired |= 1 << i,
            Entry::Absent => {}
        }
    }
    (fresh, expired)
}

/// Deletes the entries in `mask`, whatever they hold now.
fn purge(s: &mut State, mask: u8) {
    for (i, e) in s.entries.iter_mut().enumerate() {
        if mask & (1 << i) != 0 {
            *e = Entry::Absent;
        }
    }
}

fn set(mask: u8) -> String {
    let names: Vec<String> = (0..MAX_CONN)
        .filter(|i| mask & (1 << i) != 0)
        .map(conn_name)
        .collect();
    format!("{{{}}}", names.join(", "))
}

/// A run's change to its own connection's entry; with `tomb`, the close handler marks
/// the connection closed and a heartbeat leaves a marked connection's entry alone.
fn own_change(d: &Design, t: &mut State, w: Who, i: usize, e: Entry) -> &'static str {
    match w {
        Who::Close(_) => {
            t.entries[i] = e;
            if d.tombstone {
                t.conns[i].closed = true;
                "removes its entry and marks the connection closed"
            } else {
                "removes its entry"
            }
        }
        Who::Beat(_) if d.tombstone && t.conns[i].closed => {
            "leaves the entry alone (connection marked closed)"
        }
        _ => {
            t.entries[i] = e;
            "writes its entry (fresh)"
        }
    }
}

fn finish(d: &Design, t: &mut State, w: Who) {
    match w {
        Who::Open(i) => {
            let c = &mut t.conns[i];
            c.run = Run::default();
            if c.live {
                c.handler = Handler::Idle;
            } else {
                c.handler = Handler::Close;
                c.run.pc = first_pc(d, Who::Close(i));
            }
        }
        Who::Close(i) => {
            t.conns[i].run = Run::default();
            t.conns[i].handler = Handler::Done;
        }
        Who::Beat(i) => t.conns[i].hb = Run::default(),
        Who::Rec => t.rec = Run::default(),
    }
}

/// The next step of run `w`, which is in progress in `s`.
fn advance(d: &Design, s: &State, w: Who) -> (String, State) {
    let mut t = s.clone();
    let r = run_of(s, w);
    let who = w.name();
    let (label, next) = match r.pc {
        OWN => {
            let (i, e) = w.own().expect("a run without an entry starts past OWN");
            let what = own_change(d, &mut t, w, i, e);
            let next = match w {
                Who::Open(_) if d.write == Write::Guarded => WRITE,
                Who::Open(_) => LOAD,
                Who::Beat(_) if !d.heartbeat_recomputes => 0,
                _ => READ,
            };
            (format!("{who} {what}"), next)
        }
        READ => {
            let (all, expired) = read(&t);
            let out = left_out(d, w);
            let fresh = all & !out;
            let m = run_mut(&mut t, w);
            m.fresh = fresh;
            m.expired = expired;
            let next = if expired != 0 {
                PURGE
            } else {
                after_read(d, w, fresh)
            };
            (
                format!(
                    "{who} reads the registry: fresh {}{}, expired {}",
                    set(fresh),
                    left_out_name(all, out),
                    set(expired)
                ),
                next,
            )
        }
        PURGE => {
            purge(&mut t, r.expired);
            run_mut(&mut t, w).expired = 0;
            (
                format!(
                    "{who} deletes the entries it read as expired {}",
                    set(r.expired)
                ),
                after_read(d, w, r.fresh),
            )
        }
        SCRIPT => {
            let own = match w.own() {
                Some((i, e)) => format!("{}, ", own_change(d, &mut t, w, i, e)),
                None => String::new(),
            };
            let (all, expired) = read(&t);
            let fresh = all & !left_out(d, w);
            purge(&mut t, expired);
            let versioned = d.write == Write::Versioned;
            if versioned {
                t.counter += 1;
            }
            let counter = t.counter;
            let m = run_mut(&mut t, w);
            m.fresh = fresh;
            if versioned {
                m.v = counter;
                m.versioned = true;
            }
            let v = if versioned {
                ", takes a new version"
            } else {
                ""
            };
            let next = if versioned {
                WRITE
            } else {
                after_read(d, w, fresh)
            };
            (
                format!(
                    "{who} runs the script: {own}deletes expired {}, fresh {}{v}",
                    set(expired),
                    set(fresh)
                ),
                next,
            )
        }
        LOAD => {
            let st = t.status;
            run_mut(&mut t, w).loaded = st;
            (format!("{who} loads the row ({})", st.name()), SAVE)
        }
        SAVE => {
            let want = target(w, r.fresh);
            let label = if r.loaded == Status::Busy {
                format!("{who} saves nothing (busy loaded)")
            } else if r.loaded == want {
                format!("{who} saves nothing ({} loaded, unchanged)", want.name())
            } else {
                t.status = want;
                format!("{who} saves {}", want.name())
            };
            (label, 0)
        }
        WRITE => {
            let want = target(w, r.fresh);
            let label = if r.versioned && t.ver >= r.v {
                format!(
                    "{who}: update to {} skipped (the row's version is not older)",
                    want.name()
                )
            } else if t.status == Status::Busy {
                format!("{who}: update to {} skipped (the row is busy)", want.name())
            } else {
                t.status = want;
                if r.versioned {
                    t.ver = r.v;
                }
                format!("{who}: update to {} applied", want.name())
            };
            (label, 0)
        }
        pc => unreachable!("no step {pc}"),
    };
    if next == 0 {
        finish(d, &mut t, w);
    } else {
        run_mut(&mut t, w).pc = next;
    }
    (label, t)
}

/// Renumbers the versions densely, keeping their order: only comparisons use them.
fn renumbered(mut s: State) -> State {
    let mut values = vec![s.ver, s.counter];
    let runs = |s: &State| {
        let mut r: Vec<Run> = s.conns.iter().flat_map(|c| [c.run, c.hb]).collect();
        r.push(s.rec);
        r
    };
    values.extend(runs(&s).iter().filter(|r| r.versioned).map(|r| r.v));
    values.sort_unstable();
    values.dedup();
    let rank = |v: u8| values.iter().position(|&x| x == v).unwrap() as u8;
    s.ver = rank(s.ver);
    s.counter = rank(s.counter);
    for c in s.conns.iter_mut() {
        for r in [&mut c.run, &mut c.hb] {
            if r.versioned {
                r.v = rank(r.v);
            }
        }
    }
    if s.rec.versioned {
        s.rec.v = rank(s.rec.v);
    }
    s
}

/// `s` with connection `p[j]` moved to index `j`, for the first `p.len()` connections.
fn permuted(s: &State, p: &[usize]) -> State {
    let remap = |m: u8| {
        p.iter()
            .enumerate()
            .filter(|&(_, &i)| m & (1 << i) != 0)
            .fold(0u8, |r, (j, _)| r | (1 << j))
    };
    let fix = |r: Run| Run {
        fresh: remap(r.fresh),
        expired: remap(r.expired),
        ..r
    };
    let mut t = s.clone();
    for (j, &i) in p.iter().enumerate() {
        let mut c = s.conns[i];
        c.run = fix(c.run);
        c.hb = fix(c.hb);
        t.conns[j] = c;
        t.entries[j] = s.entries[i];
    }
    t.rec = fix(s.rec);
    t
}

/// The least of the permutations of `s`'s first `n` connections: the connections are
/// interchangeable, so the explorer keeps one state per class.
fn symmetric(s: State, n: usize) -> State {
    const P2: [[usize; 2]; 1] = [[1, 0]];
    const P3: [[usize; 3]; 5] = [[0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]];
    let others: Vec<&[usize]> = match n {
        2 => P2.iter().map(|p| p.as_slice()).collect(),
        3 => P3.iter().map(|p| p.as_slice()).collect(),
        _ => Vec::new(),
    };
    let mut best = s.clone();
    for p in others {
        let t = permuted(&s, p);
        if t < best {
            best = t;
        }
    }
    best
}

struct Succ {
    label: String,
    next: State,
    steady: bool,
    kind: &'static str,
    actor: Actor,
}

fn successors(d: &Design, cfg: &Config, s: &State) -> Vec<Succ> {
    let mut out: Vec<Succ> = Vec::new();
    let mut push =
        |kind: &'static str, actor: Actor, (label, next): (String, State), steady: bool| {
            out.push(Succ {
                label,
                next: renumbered(next),
                steady,
                kind,
                actor,
            });
        };
    let run = |w: Who, at: &State| (run_kind(w, run_of(at, w).pc), Actor::Run(w));
    let n = cfg.connections;
    // Runs in progress.
    for i in 0..n {
        let c = s.conns[i];
        // The close handler waits for its connection's heartbeat: all of it, or its first
        // step (the entry write), as the hypotheses say.
        let waits = c.hb.pc != 0
            && (cfg.heartbeat_before_close
                || (cfg.heartbeat_write_before_close && c.hb.pc == first_pc(d, Who::Beat(i))));
        if c.run.pc != 0 && !(c.handler == Handler::Close && waits) {
            let w = match c.handler {
                Handler::Open => Who::Open(i),
                Handler::Close => Who::Close(i),
                h => unreachable!("a handler run in {h:?}"),
            };
            let (k, a) = run(w, s);
            push(k, a, advance(d, s, w), true);
        }
        if c.hb.pc != 0 {
            let (k, a) = run(Who::Beat(i), s);
            push(k, a, advance(d, s, Who::Beat(i)), true);
        }
    }
    if s.rec.pc != 0 {
        let (k, a) = run(Who::Rec, s);
        push(k, a, advance(d, s, Who::Rec), true);
    }
    // Heartbeats of connected clients: the client sends one; the server handles it in the
    // steps of a heartbeat run.
    for i in 0..n {
        let c = s.conns[i];
        if c.live && c.handler == Handler::Idle && c.hb.pc == 0 {
            let mut t = s.clone();
            t.conns[i].hb.pc = first_pc(d, Who::Beat(i));
            push(
                "client.heartbeat",
                Actor::Client(i),
                (format!("{} client sends a heartbeat", conn_name(i)), t),
                true,
            );
        }
    }
    if d.reconciler && s.rec.pc == 0 {
        let mut t = s.clone();
        t.rec.pc = first_pc(d, Who::Rec);
        let (k, a) = run(Who::Rec, &t);
        push(k, a, advance(d, &t, Who::Rec), true);
    }
    // The entry of a connection no client refreshes expires.
    for i in 0..n {
        if !s.conns[i].live && s.entries[i] == Entry::Fresh {
            let mut t = s.clone();
            t.entries[i] = Entry::Expired;
            push(
                "cache.expiry",
                Actor::Cache,
                (format!("{}'s entry expires (no refresh)", conn_name(i)), t),
                true,
            );
        }
    }
    if cfg.manual && s.manual == 1 {
        let mut t = s.clone();
        t.manual = 2;
        t.manual_loaded = Status::default();
        let label = if s.manual_loaded == Status::Busy {
            "the user's save: nothing (busy loaded)".to_string()
        } else {
            t.status = Status::Busy;
            "the user saves busy".to_string()
        };
        push("user.save", Actor::User, (label, t), true);
    }
    // Clients.
    for i in 0..n {
        let c = s.conns[i];
        if c.handler == Handler::Unopened && (i == 0 || s.conns[i - 1].handler != Handler::Unopened)
        {
            let mut t = s.clone();
            t.conns[i].live = true;
            t.conns[i].handler = Handler::Open;
            t.conns[i].run.pc = first_pc(d, Who::Open(i));
            push(
                "client.open",
                Actor::Client(i),
                (format!("{} opens", conn_name(i)), t),
                false,
            );
        }
        if c.live {
            let mut t = s.clone();
            t.conns[i].live = false;
            if c.handler == Handler::Idle {
                t.conns[i].handler = Handler::Close;
                t.conns[i].run.pc = first_pc(d, Who::Close(i));
            }
            push(
                "client.close",
                Actor::Client(i),
                (format!("{} closes", conn_name(i)), t),
                false,
            );
        }
    }
    if cfg.manual && s.manual == 0 {
        let mut t = s.clone();
        t.manual = 1;
        t.manual_loaded = s.status;
        push(
            "user.load",
            Actor::User,
            (
                format!("the user sets busy: loads the row ({})", s.status.name()),
                t,
            ),
            false,
        );
    }
    // Faults.
    if cfg.faults.contains(&Fault::Lapse) && s.lapses == 0 {
        for i in 0..n {
            if s.conns[i].live && s.entries[i] == Entry::Fresh {
                let mut t = s.clone();
                t.entries[i] = Entry::Expired;
                t.lapses += 1;
                push(
                    "fault.lapse",
                    Actor::Client(i),
                    (
                        format!(
                            "FAULT lapse: {}'s heartbeats are missed, its entry expires",
                            conn_name(i)
                        ),
                        t,
                    ),
                    false,
                );
            }
        }
    }
    if cfg.faults.contains(&Fault::Crash) && s.crashes == 0 {
        for i in 0..n {
            let c = s.conns[i];
            let stops = match c.handler {
                Handler::Open => Some("its open handler stops"),
                Handler::Close => Some("its close handler stops"),
                Handler::Idle => Some("it dies with no close handler"),
                _ if c.hb.pc != 0 => Some("its heartbeat run stops"),
                _ => None,
            };
            let Some(what) = stops else { continue };
            let mut t = s.clone();
            let tc = &mut t.conns[i];
            tc.live = false;
            tc.run = Run::default();
            tc.hb = Run::default();
            if tc.handler != Handler::Done {
                tc.handler = Handler::Dead;
            }
            t.crashes += 1;
            push(
                "fault.crash",
                Actor::Server(i),
                (
                    format!("FAULT crash: {}'s server stops, {what}", conn_name(i)),
                    t,
                ),
                false,
            );
        }
        if s.rec.pc != 0 {
            let mut t = s.clone();
            t.rec = Run::default();
            t.crashes += 1;
            push(
                "fault.crash",
                Actor::Run(Who::Rec),
                ("FAULT crash: the reconciler run stops".to_string(), t),
                false,
            );
        }
    }
    out
}

fn expected(s: &State) -> Status {
    if s.manual == 2 {
        Status::Busy
    } else if s.conns.iter().any(|c| c.live) {
        Status::Online
    } else {
        Status::Offline
    }
}

/// The state, part by part: the row, its version when versioned, each connection's entry
/// in the registry, the connections live. `describe` writes the same parts as one line.
fn state_fields(s: &State, cfg: &Config, d: &Design) -> Vec<StateField> {
    let mut out = vec![StateField::new("row", s.status.name())];
    if d.write == Write::Versioned {
        let v = if s.ver == s.counter {
            "latest"
        } else {
            "older"
        };
        out.push(StateField::new("row version", v));
    }
    for (i, entry) in s.entries.iter().enumerate().take(cfg.connections) {
        let e = match entry {
            Entry::Absent => "-",
            Entry::Fresh => "fresh",
            Entry::Expired => "expired",
        };
        out.push(StateField::new(format!("registry {}", conn_name(i)), e));
    }
    let live: Vec<String> = (0..cfg.connections)
        .filter(|&i| s.conns[i].live)
        .map(conn_name)
        .collect();
    out.push(StateField::new(
        "connected",
        if live.is_empty() {
            "none".to_string()
        } else {
            live.join(", ")
        },
    ));
    out
}

/// One line from `state_fields`: `row offline | registry: c1 fresh, c2 - | connected: c1`.
fn describe_fields(fields: &[StateField]) -> String {
    let value = |name: &str| {
        fields
            .iter()
            .find(|f| f.name == name)
            .map_or("", |f| f.value.as_str())
    };
    let mut out = format!("row {}", value("row"));
    if let Some(v) = fields.iter().find(|f| f.name == "row version") {
        let _ = write!(out, " ({} version)", v.value);
    }
    let entries: Vec<String> = fields
        .iter()
        .filter_map(|f| {
            f.name
                .strip_prefix("registry ")
                .map(|c| format!("{c} {}", f.value))
        })
        .collect();
    let _ = write!(
        out,
        " | registry: {} | connected: {}",
        entries.join(", "),
        value("connected")
    );
    out
}

/// The row's status the property expects in `s`, as a state field.
fn expected_fields(s: &State, prop: Prop) -> Vec<StateField> {
    let want = match prop {
        Prop::Converge => expected(s),
        Prop::Manual => Status::Busy,
    };
    vec![StateField::new("row", want.name())]
}

/// The presence model as a system for the explorer: states are symmetric (the least of
/// their permutations of the connections), steady steps are the fair ones. Actions are
/// named again when a trace is replayed on concrete states.
struct Presence<'a> {
    d: &'a Design,
    cfg: &'a Config,
}

impl System for Presence<'_> {
    type State = State;
    type Label = String;

    fn initial(&self) -> State {
        symmetric(renumbered(State::default()), self.cfg.connections)
    }

    fn successors(&self, s: &State, out: &mut Vec<explore::Step<State, String>>) {
        out.extend(
            successors(self.d, self.cfg, s)
                .into_iter()
                .map(|x| explore::Step {
                    label: x.label,
                    fair: x.steady,
                    next: symmetric(x.next, self.cfg.connections),
                }),
        );
    }
}

type Graph = explore::Graph<State, String>;

fn explore(d: &Design, cfg: &Config) -> Graph {
    explore::explore_system(&Presence { d, cfg }, cfg.max_states, &|_| false)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Verdict {
    Holds,
    Fails,
    /// The state budget ran out first.
    Inconclusive,
}

/// The verdict when hypotheses no source settles are explored every way, as in the
/// catalogue: the same verdict every way does not rest on them; a verdict that holds one
/// way and fails another is CONDITIONAL, it rests on a hypothesis no source settles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Overall {
    Holds,
    Fails,
    Conditional,
    /// The state budget ran out first one way, and the other ways do not decide.
    Inconclusive,
}

/// The verdict over the values of hypotheses no source settles, one verdict per run.
pub fn overall(each: &[Verdict]) -> Overall {
    match each.first() {
        None => Overall::Inconclusive,
        Some(&v) if each.iter().all(|x| *x == v) => match v {
            Verdict::Holds => Overall::Holds,
            Verdict::Fails => Overall::Fails,
            Verdict::Inconclusive => Overall::Inconclusive,
        },
        _ if each.contains(&Verdict::Inconclusive) => Overall::Inconclusive,
        _ => Overall::Conditional,
    }
}

/// One run's verdict: the hypotheses' values and the verdict under them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Way {
    #[serde(flatten)]
    pub values: Values,
    pub verdict: Verdict,
}

/// One verdict over the values of the hypotheses, with the verdict each way.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OverallCheck {
    pub design: String,
    pub prop: Prop,
    pub faults: Vec<Fault>,
    pub verdict: Overall,
    pub each: Vec<Way>,
}

/// Pairs the checks of each run (same design, property and faults), in the order of the
/// first run.
pub fn overall_checks(runs: &[(Values, &[Check])]) -> Vec<OverallCheck> {
    let Some((_, first)) = runs.first() else {
        return Vec::new();
    };
    first
        .iter()
        .filter_map(|a| {
            let each: Option<Vec<Way>> = runs
                .iter()
                .map(|(v, checks)| {
                    checks
                        .iter()
                        .find(|b| b.design == a.design && b.prop == a.prop && b.faults == a.faults)
                        .map(|b| Way {
                            values: *v,
                            verdict: b.verdict,
                        })
                })
                .collect();
            let each = each?;
            let verdicts: Vec<Verdict> = each.iter().map(|w| w.verdict).collect();
            Some(OverallCheck {
                design: a.design.clone(),
                prop: a.prop,
                faults: a.faults.clone(),
                verdict: overall(&verdicts),
                each,
            })
        })
        .collect()
}

pub fn overall_name(o: Overall) -> &'static str {
    match o {
        Overall::Holds => "holds",
        Overall::Fails => "FAILS",
        Overall::Conditional => "CONDITIONAL",
        Overall::Inconclusive => "inconclusive",
    }
}

/// Each way's verdict: `FAILS with neither, holds with heartbeat_before_close`.
fn each_way(o: &OverallCheck) -> String {
    o.each
        .iter()
        .map(|w| format!("{} with {}", verdict_name(w.verdict), w.values.label()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// One line for a property checked every way: its verdict, and why.
pub fn render_overall_line(o: &OverallCheck, unsettled: &[&str]) -> String {
    let keys = unsettled.join(" and ");
    if o.each.iter().all(|w| w.verdict == o.each[0].verdict) {
        format!(
            "{:?}: {}, the same every way: it does not rest on {keys}",
            o.prop,
            overall_name(o.verdict)
        )
    } else {
        format!(
            "{:?}: {}: {}; no source settles {keys}",
            o.prop,
            overall_name(o.verdict),
            each_way(o)
        )
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Step {
    pub action: String,
    pub state: String,
    /// Who takes it.
    pub actor: String,
    /// Its kind (`STEPS`).
    pub kind: &'static str,
    /// The code its kind models, from the sources; empty without a source.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
    /// `state`, part by part (in the export and the run report, not in `--json`).
    #[serde(skip)]
    pub fields: Vec<StateField>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Counterexample {
    /// From the initial state to a state that is wrong.
    pub prefix: Vec<Step>,
    /// For `converge`: steady steps that come back to that state; empty when no steady
    /// step is left there.
    pub cycle: Vec<Step>,
    /// What the property expects at the end of `prefix`, where the state is wrong (in the
    /// run report, not in `--json`).
    #[serde(skip)]
    pub expected: Vec<StateField>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Check {
    pub design: String,
    pub prop: Prop,
    pub faults: Vec<Fault>,
    pub manual: bool,
    pub heartbeat_before_close: bool,
    /// Implied by `heartbeat_before_close`.
    pub heartbeat_write_before_close: bool,
    pub connections: usize,
    pub verdict: Verdict,
    pub states: usize,
    pub counterexample: Option<Counterexample>,
}

/// Replays a path of symmetric states from the concrete state `from`: each step takes a
/// concrete successor in the next state's class, so connection names stay consistent.
fn replay(g: &Graph, cfg: &Config, d: &Design, from: State, states: &[u32]) -> (Vec<Step>, State) {
    let mut at = from;
    let mut steps = Vec::new();
    for &s in states {
        let want = &g.states[s as usize];
        let x = successors(d, cfg, &at)
            .into_iter()
            .find(|x| &symmetric(x.next.clone(), cfg.connections) == want)
            .expect("a step of the path has a concrete successor");
        let fields = state_fields(&x.next, cfg, d);
        steps.push(Step {
            action: x.label,
            state: describe_fields(&fields),
            actor: x.actor.name(),
            kind: x.kind,
            sources: Vec::new(),
            fields,
        });
        at = x.next;
    }
    (steps, at)
}

fn counterexample(
    g: &Graph,
    ends: Option<&Bottoms>,
    cfg: &Config,
    d: &Design,
    s: u32,
    prop: Prop,
) -> Counterexample {
    let states = |steps: Vec<(u32, u32)>| steps.into_iter().map(|(_, t)| t).collect::<Vec<_>>();
    let init = renumbered(State::default());
    let (prefix, at) = replay(g, cfg, d, init, &states(g.path_to(s)));
    let expected = expected_fields(&at, prop);
    let cycle = match ends {
        Some(b) => replay(g, cfg, d, at, &states(fair_cycle_in(g, b, s))).0,
        None => Vec::new(),
    };
    Counterexample {
        prefix,
        cycle,
        expected,
    }
}

pub fn check(d: &Design, cfg: &Config, prop: Prop) -> Check {
    let g = explore(d, cfg);
    let mut result = Check {
        design: d.code(),
        prop,
        faults: cfg.faults.clone(),
        manual: cfg.manual,
        heartbeat_before_close: cfg.heartbeat_before_close,
        heartbeat_write_before_close: cfg.values().heartbeat_write_before_close,
        connections: cfg.connections,
        verdict: Verdict::Holds,
        states: g.states.len(),
        counterexample: None,
    };
    let wrong = match prop {
        Prop::Manual => (0..g.states.len() as u32).find(|&s| {
            let st = &g.states[s as usize];
            st.manual == 2 && st.status != Status::Busy
        }),
        Prop::Converge => {
            // A component is known to be bottom only if none of its states lost a
            // successor at the state budget.
            let ends = bottom_components(&g);
            (0..g.states.len() as u32)
                .find(|&s| {
                    ends.ends_in(s) && {
                        let st = &g.states[s as usize];
                        st.status != expected(st)
                    }
                })
                .inspect(|&s| {
                    result.counterexample = Some(counterexample(&g, Some(&ends), cfg, d, s, prop));
                })
        }
    };
    match wrong {
        Some(s) => {
            result.verdict = Verdict::Fails;
            if result.counterexample.is_none() {
                result.counterexample = Some(counterexample(&g, None, cfg, d, s, prop));
            }
        }
        None if !g.complete => result.verdict = Verdict::Inconclusive,
        None => {}
    }
    result
}

/// One kind of wrong end: the row's status at the end against the status it should hold,
/// with the shortest counterexample of that kind.
#[derive(Clone, Debug, Serialize)]
pub struct WrongEnd {
    pub row: &'static str,
    pub expected: &'static str,
    pub check: Check,
}

/// For `converge`, one counterexample per kind of wrong end, the shortest of each kind.
/// `check` gives the shortest counterexample overall; a design that removes it can leave
/// a wrong end of another kind, which only this shows.
pub fn wrong_ends(d: &Design, cfg: &Config) -> Vec<WrongEnd> {
    let g = explore(d, cfg);
    let ends = bottom_components(&g);
    let mut seen: Vec<(Status, Status)> = Vec::new();
    let mut out = Vec::new();
    for s in 0..g.states.len() as u32 {
        if !ends.ends_in(s) {
            continue;
        }
        let st = &g.states[s as usize];
        let want = expected(st);
        if st.status == want || seen.contains(&(st.status, want)) {
            continue;
        }
        seen.push((st.status, want));
        out.push(WrongEnd {
            row: st.status.name(),
            expected: want.name(),
            check: Check {
                design: d.code(),
                prop: Prop::Converge,
                faults: cfg.faults.clone(),
                manual: cfg.manual,
                heartbeat_before_close: cfg.heartbeat_before_close,
                heartbeat_write_before_close: cfg.values().heartbeat_write_before_close,
                connections: cfg.connections,
                verdict: Verdict::Fails,
                states: g.states.len(),
                counterexample: Some(counterexample(&g, Some(&ends), cfg, d, s, Prop::Converge)),
            },
        });
    }
    out
}

#[derive(Clone, Debug, Serialize)]
pub struct Matrix {
    pub connections: usize,
    pub heartbeat_before_close: bool,
    /// Implied by `heartbeat_before_close`.
    pub heartbeat_write_before_close: bool,
    /// `converge` for every design and fault set (the user does not set busy), then
    /// `manual` for every design (the user sets busy, no fault).
    pub checks: Vec<Check>,
    /// Per fault set, the designs that converge with no smaller design converging.
    pub minimal: Vec<(Vec<Fault>, Vec<String>)>,
}

pub fn matrix(connections: usize, values: Values, max_states: usize) -> Matrix {
    matrix_of(&Design::all(), connections, values, max_states)
}

/// `matrix` for some designs only, in the order given; the minimal designs are those
/// among them.
pub fn matrix_of(
    designs: &[Design],
    connections: usize,
    values: Values,
    max_states: usize,
) -> Matrix {
    let Values {
        heartbeat_write_before_close,
        heartbeat_before_close,
    } = values.effective();
    let mut checks = Vec::new();
    let mut minimal = Vec::new();
    for faults in fault_sets() {
        let cfg = Config {
            connections,
            faults: faults.clone(),
            manual: false,
            heartbeat_before_close,
            heartbeat_write_before_close,
            max_states,
        };
        let holding: Vec<Design> = designs
            .iter()
            .filter(|d| {
                let c = check(d, &cfg, Prop::Converge);
                let holds = c.verdict == Verdict::Holds;
                checks.push(c);
                holds
            })
            .copied()
            .collect();
        let min: Vec<String> = holding
            .iter()
            .filter(|d| !holding.iter().any(|e| e != *d && e.within(d)))
            .map(Design::code)
            .collect();
        minimal.push((faults, min));
    }
    let cfg = Config {
        connections,
        faults: Vec::new(),
        manual: true,
        heartbeat_before_close,
        heartbeat_write_before_close,
        max_states,
    };
    for d in designs {
        checks.push(check(d, &cfg, Prop::Manual));
    }
    Matrix {
        connections,
        heartbeat_before_close,
        heartbeat_write_before_close,
        checks,
        minimal,
    }
}

fn faults_name(f: &[Fault]) -> String {
    if f.is_empty() {
        "none".into()
    } else {
        f.iter().map(|x| x.name()).collect::<Vec<_>>().join("+")
    }
}

fn verdict_name(v: Verdict) -> &'static str {
    match v {
        Verdict::Holds => "holds",
        Verdict::Fails => "FAILS",
        Verdict::Inconclusive => "inconclusive",
    }
}

pub fn render_check(c: &Check) -> String {
    let mut out = format!(
        "{} {} with faults {}{}{} ({} connections, {} states): {}\n",
        c.design,
        match c.prop {
            Prop::Converge => "converge",
            Prop::Manual => "manual",
        },
        faults_name(&c.faults),
        if c.manual { ", the user sets busy" } else { "" },
        if c.heartbeat_before_close {
            ", heartbeat_before_close"
        } else if c.heartbeat_write_before_close {
            ", heartbeat_write_before_close"
        } else {
            ""
        },
        c.connections,
        c.states,
        verdict_name(c.verdict)
    );
    if let Some(cx) = &c.counterexample {
        for s in &cx.prefix {
            let _ = writeln!(out, "    - {}\n        [{}]", s.action, s.state);
            cited(&mut out, s);
        }
        if c.prop == Prop::Converge {
            if cx.cycle.is_empty() {
                out.push_str("    then no steady step is left: the row stays wrong\n");
            } else {
                out.push_str("    then these steady steps repeat, and the row stays wrong:\n");
                for s in &cx.cycle {
                    let _ = writeln!(out, "    ~ {}\n        [{}]", s.action, s.state);
                    cited(&mut out, s);
                }
            }
        }
    }
    out
}

fn cited(out: &mut String, s: &Step) {
    if !s.sources.is_empty() {
        let _ = writeln!(out, "        source: {}", s.sources.join(", "));
    }
}

/// Fills each counterexample step's sources from its kind.
pub fn cite(c: &mut Check, sources: &Sources) {
    if let Some(cx) = &mut c.counterexample {
        for s in cx.prefix.iter_mut().chain(cx.cycle.iter_mut()) {
            s.sources = sources.step(s.kind);
        }
    }
}

/// A failing check's counterexample, structured, with the code each step models when
/// sources are given; `None` when the check has no counterexample.
pub fn export(c: &Check, sources: Option<&Sources>) -> Option<Export> {
    let cx = c.counterexample.as_ref()?;
    let step = |s: &Step| ExportStep {
        actor: s.actor.clone(),
        kind: s.kind.to_string(),
        text: s.action.clone(),
        state: s.state.clone(),
        fields: s.fields.clone(),
        fault: s.kind.starts_with("fault."),
        sources: sources.map(|x| x.step(s.kind)).unwrap_or_default(),
    };
    let (assumed, withdrawn) = Values {
        heartbeat_write_before_close: c.heartbeat_write_before_close,
        heartbeat_before_close: c.heartbeat_before_close,
    }
    .split();
    Some(
        Export {
            sketch: "presence".into(),
            design: c.design.clone(),
            property: match c.prop {
                Prop::Converge => "converge".into(),
                Prop::Manual => "manual".into(),
            },
            faults: c.faults.iter().map(|f| f.name().to_string()).collect(),
            verdict: verdict_name(c.verdict).into(),
            assumed,
            withdrawn,
            sources_about: sources.map(|x| x.about.clone()).unwrap_or_default(),
            actors: Vec::new(),
            steps: cx.prefix.iter().map(step).collect(),
            cycle: cx.cycle.iter().map(step).collect(),
            unsourced: Vec::new(),
        }
        .complete(),
    )
}

/// What a run rests on: how each hypothesis was used and, when sources were given, the
/// kinds of step they do not cite.
pub fn render_basis(uses: &[HypothesisUse], sources: Option<&Sources>) -> String {
    let mut out = String::from("Hypotheses:\n");
    for u in uses {
        let _ = writeln!(out, "  {}", u.line());
    }
    if let Some(s) = sources {
        if !s.about.is_empty() {
            let _ = writeln!(out, "Sources: {}", s.about);
        }
        let missing = s.unsourced_steps(&STEPS);
        if missing.is_empty() {
            out.push_str("Every kind of step cites its code.\n");
        } else {
            let _ = writeln!(
                out,
                "Kinds of step with no source ({} of {}): {}",
                missing.len(),
                STEPS.len(),
                missing.join(", ")
            );
        }
    }
    out.push('\n');
    out
}

/// The matrix over the values of hypotheses no source settles: each verdict is the same
/// every way, or CONDITIONAL.
pub fn render_overall_matrix(ms: &[Matrix], unsettled: &[&str]) -> String {
    let runs: Vec<(Values, &[Check])> = ms
        .iter()
        .map(|m| (matrix_values(m), m.checks.as_slice()))
        .collect();
    let all = overall_checks(&runs);
    let keys = unsettled.join(" and ");
    let mut out = format!(
        "Presence sketch, {} connections, {keys} explored every way (no source either way): a verdict that holds one way and fails another is CONDITIONAL, it rests on {keys}. converge: no busy status set; manual: the user sets busy, no fault.\n\n",
        ms.first().map_or(0, |m| m.connections)
    );
    table(&mut out, |code, prop, faults| {
        all.iter()
            .find(|o| {
                o.design == code && o.prop == prop && (prop == Prop::Manual || o.faults == faults)
            })
            .map_or("-", |o| overall_name(o.verdict))
    });
    let conditional = all
        .iter()
        .filter(|o| o.verdict == Overall::Conditional)
        .count();
    let _ = writeln!(
        out,
        "\nCONDITIONAL: {conditional} of {} verdicts. Each way, for information, below.",
        all.len()
    );
    out
}

fn matrix_values(m: &Matrix) -> Values {
    Values {
        heartbeat_write_before_close: m.heartbeat_write_before_close,
        heartbeat_before_close: m.heartbeat_before_close,
    }
}

/// The verdict table: a row per design, a column per fault set for converge, then manual.
fn table(out: &mut String, cell: impl Fn(&str, Prop, &[Fault]) -> &'static str) {
    let sets = fault_sets();
    let _ = write!(out, "{:<30}", "design");
    for f in &sets {
        let _ = write!(out, "{:<18}", format!("conv/{}", faults_name(f)));
    }
    out.push_str("manual\n");
    for d in Design::all() {
        let code = d.code();
        let _ = write!(out, "{code:<30}");
        for f in &sets {
            let _ = write!(out, "{:<18}", cell(&code, Prop::Converge, f));
        }
        let _ = writeln!(out, "{}", cell(&code, Prop::Manual, &[]));
    }
}

/// The verdicts that differ between the runs, with the verdict each way.
pub fn render_dependence(ms: &[Matrix], unsettled: &[&str]) -> String {
    let runs: Vec<(Values, &[Check])> = ms
        .iter()
        .map(|m| (matrix_values(m), m.checks.as_slice()))
        .collect();
    let mut out = format!(
        "Verdicts that rest on {} (CONDITIONAL or inconclusive):\n",
        unsettled.join(" and ")
    );
    let mut any = false;
    for o in overall_checks(&runs) {
        if o.each.iter().any(|w| w.verdict != o.each[0].verdict) {
            any = true;
            let what = match o.prop {
                Prop::Converge => format!("converge with faults {}", faults_name(&o.faults)),
                Prop::Manual => "manual".to_string(),
            };
            let _ = writeln!(out, "  {} {what}: {}", o.design, each_way(&o));
        }
    }
    if !any {
        out.push_str("  none: every verdict is the same every way\n");
    }
    out
}

pub fn render_matrix(m: &Matrix) -> String {
    let mut out = format!(
        "Presence sketch, {} connections, {}. converge: no busy status set; manual: the user sets busy, no fault.\n\n",
        m.connections,
        {
            let (assumed, withdrawn) = matrix_values(m).split();
            let mut parts: Vec<String> = assumed.iter().map(|k| format!("{k} assumed")).collect();
            parts.extend(withdrawn.iter().map(|k| format!("{k} withdrawn")));
            parts.join(", ")
        }
    );
    table(&mut out, |code, prop, faults| {
        m.checks
            .iter()
            .find(|c| {
                c.design == code && c.prop == prop && (prop == Prop::Manual || c.faults == faults)
            })
            .map_or("-", |c| verdict_name(c.verdict))
    });
    out.push_str("\nMinimal designs that converge, per fault set:\n");
    for (f, ds) in &m.minimal {
        let _ = writeln!(
            out,
            "  {}: {}",
            faults_name(f),
            if ds.is_empty() {
                "none".to_string()
            } else {
                ds.join(", ")
            }
        );
    }
    out.push_str(
        "\nCounterexamples (each failing design and property, at its first fault set):\n\n",
    );
    let mut shown: Vec<(String, Prop)> = Vec::new();
    for c in &m.checks {
        if c.verdict != Verdict::Fails || shown.contains(&(c.design.clone(), c.prop)) {
            continue;
        }
        shown.push((c.design.clone(), c.prop));
        out.push_str(&render_check(c));
        out.push('\n');
    }
    out
}
