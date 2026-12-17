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
//! `heartbeat_before_close` is assumed.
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
//!   script checks the mark, then writes).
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

use serde::Serialize;
use std::collections::{HashMap, VecDeque};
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
}

impl Design {
    pub const AS_BUILT: Design = Design {
        cache: Cache::Separate,
        write: Write::Loaded,
        heartbeat_recomputes: false,
        reconciler: false,
        tombstone: false,
    };

    /// Every valid design, the fewest changes from the design as built first. A guarded
    /// write counts as within a versioned one, whose update also checks busy.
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
                            v.push(Design {
                                cache,
                                write,
                                heartbeat_recomputes,
                                reconciler,
                                tombstone,
                            });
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
    pub max_states: usize,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            connections: 2,
            faults: Vec::new(),
            manual: false,
            heartbeat_before_close: false,
            max_states: 4_000_000,
        }
    }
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
            let (fresh, expired) = read(&t);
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
                    "{who} reads the registry: fresh {}, expired {}",
                    set(fresh),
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
            let (fresh, expired) = read(&t);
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
}

fn successors(d: &Design, cfg: &Config, s: &State) -> Vec<Succ> {
    let mut out: Vec<Succ> = Vec::new();
    let mut push = |(label, next): (String, State), steady: bool| {
        out.push(Succ {
            label,
            next: renumbered(next),
            steady,
        });
    };
    let n = cfg.connections;
    // Runs in progress.
    for i in 0..n {
        let c = s.conns[i];
        let waits = cfg.heartbeat_before_close && c.hb.pc != 0;
        if c.run.pc != 0 && !(c.handler == Handler::Close && waits) {
            let w = match c.handler {
                Handler::Open => Who::Open(i),
                Handler::Close => Who::Close(i),
                h => unreachable!("a handler run in {h:?}"),
            };
            push(advance(d, s, w), true);
        }
        if c.hb.pc != 0 {
            push(advance(d, s, Who::Beat(i)), true);
        }
    }
    if s.rec.pc != 0 {
        push(advance(d, s, Who::Rec), true);
    }
    // Heartbeats of connected clients: the client sends one; the server handles it in the
    // steps of a heartbeat run.
    for i in 0..n {
        let c = s.conns[i];
        if c.live && c.handler == Handler::Idle && c.hb.pc == 0 {
            let mut t = s.clone();
            t.conns[i].hb.pc = first_pc(d, Who::Beat(i));
            push(
                (format!("{} client sends a heartbeat", conn_name(i)), t),
                true,
            );
        }
    }
    if d.reconciler && s.rec.pc == 0 {
        let mut t = s.clone();
        t.rec.pc = first_pc(d, Who::Rec);
        push(advance(d, &t, Who::Rec), true);
    }
    // The entry of a connection no client refreshes expires.
    for i in 0..n {
        if !s.conns[i].live && s.entries[i] == Entry::Fresh {
            let mut t = s.clone();
            t.entries[i] = Entry::Expired;
            push(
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
        push((label, t), true);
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
            push((format!("{} opens", conn_name(i)), t), false);
        }
        if c.live {
            let mut t = s.clone();
            t.conns[i].live = false;
            if c.handler == Handler::Idle {
                t.conns[i].handler = Handler::Close;
                t.conns[i].run.pc = first_pc(d, Who::Close(i));
            }
            push((format!("{} closes", conn_name(i)), t), false);
        }
    }
    if cfg.manual && s.manual == 0 {
        let mut t = s.clone();
        t.manual = 1;
        t.manual_loaded = s.status;
        push(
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

fn describe(s: &State, cfg: &Config, d: &Design) -> String {
    let mut out = format!("row {}", s.status.name());
    if d.write == Write::Versioned {
        out.push_str(if s.ver == s.counter {
            " (latest version)"
        } else {
            " (older version)"
        });
    }
    let entries: Vec<String> = (0..cfg.connections)
        .map(|i| {
            let e = match s.entries[i] {
                Entry::Absent => "-",
                Entry::Fresh => "fresh",
                Entry::Expired => "expired",
            };
            format!("{} {e}", conn_name(i))
        })
        .collect();
    let live: Vec<String> = (0..cfg.connections)
        .filter(|&i| s.conns[i].live)
        .map(conn_name)
        .collect();
    let _ = write!(
        out,
        " | registry: {} | connected: {}",
        entries.join(", "),
        if live.is_empty() {
            "none".to_string()
        } else {
            live.join(", ")
        }
    );
    out
}

/// The graph of symmetric states; actions are named again when a trace is replayed.
struct Graph {
    states: Vec<State>,
    parent: Vec<Option<u32>>,
    /// (target, steady) per state.
    edges: Vec<Vec<(u32, bool)>>,
    /// A successor of the state was dropped at the state budget.
    truncated: Vec<bool>,
    complete: bool,
}

fn explore(d: &Design, cfg: &Config) -> Graph {
    let n = cfg.connections;
    let init = symmetric(renumbered(State::default()), n);
    let mut index: HashMap<State, u32> = HashMap::new();
    let mut g = Graph {
        states: vec![init.clone()],
        parent: vec![None],
        edges: Vec::new(),
        truncated: Vec::new(),
        complete: true,
    };
    index.insert(init, 0);
    let mut i = 0;
    while i < g.states.len() {
        let succ = successors(d, cfg, &g.states[i]);
        let mut out = Vec::with_capacity(succ.len());
        let mut cut = false;
        for x in succ {
            let next = symmetric(x.next, n);
            let target = match index.get(&next) {
                Some(&t) => t,
                None => {
                    if g.states.len() >= cfg.max_states {
                        g.complete = false;
                        cut = true;
                        continue;
                    }
                    let t = g.states.len() as u32;
                    index.insert(next.clone(), t);
                    g.states.push(next);
                    g.parent.push(Some(i as u32));
                    t
                }
            };
            out.push((target, x.steady));
        }
        g.edges.push(out);
        g.truncated.push(cut);
        i += 1;
    }
    g
}

/// Strongly connected components of the graph of steady steps (iterative Tarjan).
fn steady_components(g: &Graph) -> (Vec<u32>, usize) {
    let n = g.states.len();
    const NONE: u32 = u32::MAX;
    let mut index = vec![NONE; n];
    let mut low = vec![0u32; n];
    let mut on_stack = vec![false; n];
    let mut comp = vec![NONE; n];
    let mut stack: Vec<u32> = Vec::new();
    let mut next_index = 0u32;
    let mut count = 0usize;
    let mut work: Vec<(u32, usize)> = Vec::new();
    for root in 0..n as u32 {
        if index[root as usize] != NONE {
            continue;
        }
        work.push((root, 0));
        while let Some(&(v, k0)) = work.last() {
            let vu = v as usize;
            if k0 == 0 && index[vu] == NONE {
                index[vu] = next_index;
                low[vu] = next_index;
                next_index += 1;
                stack.push(v);
                on_stack[vu] = true;
            }
            let edges = &g.edges[vu];
            let mut k = k0;
            let mut descend = None;
            while k < edges.len() {
                let (w, steady) = edges[k];
                k += 1;
                if !steady {
                    continue;
                }
                let wu = w as usize;
                if index[wu] == NONE {
                    descend = Some(w);
                    break;
                } else if on_stack[wu] {
                    low[vu] = low[vu].min(index[wu]);
                }
            }
            work.last_mut().unwrap().1 = k;
            if let Some(w) = descend {
                work.push((w, 0));
                continue;
            }
            if low[vu] == index[vu] {
                loop {
                    let w = stack.pop().unwrap();
                    on_stack[w as usize] = false;
                    comp[w as usize] = count as u32;
                    if w == v {
                        break;
                    }
                }
                count += 1;
            }
            work.pop();
            if let Some(&(parent, _)) = work.last() {
                let pu = parent as usize;
                low[pu] = low[pu].min(low[vu]);
            }
        }
    }
    (comp, count)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Verdict {
    Holds,
    Fails,
    /// The state budget ran out first.
    Inconclusive,
}

#[derive(Clone, Debug, Serialize)]
pub struct Step {
    pub action: String,
    pub state: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Counterexample {
    /// From the initial state to a state that is wrong.
    pub prefix: Vec<Step>,
    /// For `converge`: steady steps that come back to that state; empty when no steady
    /// step is left there.
    pub cycle: Vec<Step>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Check {
    pub design: String,
    pub prop: Prop,
    pub faults: Vec<Fault>,
    pub manual: bool,
    pub heartbeat_before_close: bool,
    pub connections: usize,
    pub verdict: Verdict,
    pub states: usize,
    pub counterexample: Option<Counterexample>,
}

/// The states from the initial state (excluded) to `target`.
fn path_to(g: &Graph, target: u32) -> Vec<u32> {
    let mut states = vec![target];
    let mut at = target;
    while let Some(p) = g.parent[at as usize] {
        states.push(p);
        at = p;
    }
    states.pop();
    states.reverse();
    states
}

/// Steady steps from `start` back to it, staying in its component: the states after
/// `start`, ending with it.
fn cycle_from(g: &Graph, comp: &[u32], start: u32) -> Vec<u32> {
    let c = comp[start as usize];
    let mut prev: HashMap<u32, u32> = HashMap::new();
    let mut queue = VecDeque::from([start]);
    while let Some(v) = queue.pop_front() {
        for &(w, steady) in &g.edges[v as usize] {
            if !steady || comp[w as usize] != c {
                continue;
            }
            if w == start {
                let mut states = vec![start];
                let mut at = v;
                while at != start {
                    states.push(at);
                    at = prev[&at];
                }
                states.reverse();
                return states;
            }
            if let std::collections::hash_map::Entry::Vacant(e) = prev.entry(w) {
                e.insert(v);
                queue.push_back(w);
            }
        }
    }
    Vec::new()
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
        steps.push(Step {
            action: x.label,
            state: describe(&x.next, cfg, d),
        });
        at = x.next;
    }
    (steps, at)
}

fn counterexample(
    g: &Graph,
    comp: Option<&[u32]>,
    cfg: &Config,
    d: &Design,
    s: u32,
) -> Counterexample {
    let init = renumbered(State::default());
    let (prefix, at) = replay(g, cfg, d, init, &path_to(g, s));
    let cycle = match comp {
        Some(comp) => replay(g, cfg, d, at, &cycle_from(g, comp, s)).0,
        None => Vec::new(),
    };
    Counterexample { prefix, cycle }
}

pub fn check(d: &Design, cfg: &Config, prop: Prop) -> Check {
    let g = explore(d, cfg);
    let mut result = Check {
        design: d.code(),
        prop,
        faults: cfg.faults.clone(),
        manual: cfg.manual,
        heartbeat_before_close: cfg.heartbeat_before_close,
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
            let (comp, count) = steady_components(&g);
            // A component is known to be bottom only if none of its states lost a
            // successor at the state budget.
            let mut bottom = vec![true; count];
            for (v, edges) in g.edges.iter().enumerate() {
                if g.truncated[v] {
                    bottom[comp[v] as usize] = false;
                }
                for &(w, steady) in edges {
                    if steady && comp[v] != comp[w as usize] {
                        bottom[comp[v] as usize] = false;
                    }
                }
            }
            (0..g.states.len() as u32)
                .find(|&s| {
                    bottom[comp[s as usize] as usize] && {
                        let st = &g.states[s as usize];
                        st.status != expected(st)
                    }
                })
                .inspect(|&s| {
                    result.counterexample = Some(counterexample(&g, Some(&comp), cfg, d, s));
                })
        }
    };
    match wrong {
        Some(s) => {
            result.verdict = Verdict::Fails;
            if result.counterexample.is_none() {
                result.counterexample = Some(counterexample(&g, None, cfg, d, s));
            }
        }
        None if !g.complete => result.verdict = Verdict::Inconclusive,
        None => {}
    }
    result
}

#[derive(Clone, Debug, Serialize)]
pub struct Matrix {
    pub connections: usize,
    pub heartbeat_before_close: bool,
    /// `converge` for every design and fault set (the user does not set busy), then
    /// `manual` for every design (the user sets busy, no fault).
    pub checks: Vec<Check>,
    /// Per fault set, the designs that converge with no smaller design converging.
    pub minimal: Vec<(Vec<Fault>, Vec<String>)>,
}

pub fn matrix(connections: usize, heartbeat_before_close: bool, max_states: usize) -> Matrix {
    let designs = Design::all();
    let mut checks = Vec::new();
    let mut minimal = Vec::new();
    for faults in fault_sets() {
        let cfg = Config {
            connections,
            faults: faults.clone(),
            manual: false,
            heartbeat_before_close,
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
        max_states,
    };
    for d in &designs {
        checks.push(check(d, &cfg, Prop::Manual));
    }
    Matrix {
        connections,
        heartbeat_before_close,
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
        }
        if c.prop == Prop::Converge {
            if cx.cycle.is_empty() {
                out.push_str("    then no steady step is left: the row stays wrong\n");
            } else {
                out.push_str("    then these steady steps repeat, and the row stays wrong:\n");
                for s in &cx.cycle {
                    let _ = writeln!(out, "    ~ {}\n        [{}]", s.action, s.state);
                }
            }
        }
    }
    out
}

pub fn render_matrix(m: &Matrix) -> String {
    let mut out = format!(
        "Presence sketch, {} connections, heartbeat_before_close {}. converge: no busy status set; manual: the user sets busy, no fault.\n\n",
        m.connections,
        if m.heartbeat_before_close {
            "assumed"
        } else {
            "withdrawn"
        }
    );
    let sets = fault_sets();
    let _ = write!(out, "{:<30}", "design");
    for f in &sets {
        let _ = write!(out, "{:<14}", format!("conv/{}", faults_name(f)));
    }
    out.push_str("manual\n");
    for d in Design::all() {
        let code = d.code();
        let _ = write!(out, "{code:<30}");
        for f in &sets {
            let c = m
                .checks
                .iter()
                .find(|c| c.design == code && c.prop == Prop::Converge && &c.faults == f)
                .unwrap();
            let _ = write!(out, "{:<14}", verdict_name(c.verdict));
        }
        let c = m
            .checks
            .iter()
            .find(|c| c.design == code && c.prop == Prop::Manual)
            .unwrap();
        let _ = writeln!(out, "{}", verdict_name(c.verdict));
    }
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
