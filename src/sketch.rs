//! Synthesis from a sketch of primitives (an experiment, apart from the catalogue).
//!
//! The catalogue's synthesis (`synthesis.rs`) assembles named mechanisms: an outbox
//! relay, a deduplicating consumer. This module names none. Four fixed components (a
//! request handler, its database, a broker, a consumer) run straight-line programs over
//! primitive operations, and the holes are the programs themselves:
//!
//! - which of the handler's writes share a transaction: the business write `B` and,
//!   optionally, a row `O` that records the message (`tx(B+O)`, or `tx(B); tx(O)`...);
//! - who sends and when: the handler inline, before or after its commit, and/or a scan,
//!   a loop over the rows of one table that runs a body on each row not yet marked;
//! - when a row is marked: by the scan before or after it sends, or by the handler;
//! - what the consumer records (the effect `E`, the message id `I`), in which
//!   transactions, whether it checks the id first, and when it acknowledges.
//!
//! The effect leaves no trace of the message (an increment, not a row keyed by it), so
//! only `I` can be checked. By default the business write leaves no per-request row
//! either (it updates shared state); `business_row` gives it one, which a scan can read.
//!
//! Faults: one crash, of the service (handler and scan) or of the consumer, between any
//! two operations; one lost acknowledgement. One or two messages. Fairness is strong,
//! per request, per message and per component; faults are never forced.
//!
//! Designs are enumerated by size (the number of primitive operations), smallest first.
//! A design that contains a valid smaller one is skipped: it cannot be minimal. Every
//! other design is model checked, and the valid ones are the minimal solutions.
//! Recognition (outbox, inbox, other) runs only afterwards, on the result.

use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::time::Instant;

/// Handler writes.
pub const BIZ: u8 = 1;
pub const REC: u8 = 2;
/// Consumer writes.
pub const EFF: u8 = 1;
pub const SEEN: u8 = 2;
/// The id is inserted under a unique constraint: if it is already recorded, the
/// transaction aborts and the consumer skips what follows (`--consumers 2` only).
pub const UNIQ: u8 = 4;
/// The effect is written only if its version is newer than the one stored
/// (`--state-effect --versioned-write` only).
pub const VER: u8 = 8;

/// What the consumer does when a transaction fails (`--db-errors` only): the error is an
/// exception, and its handler is a hole.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub enum OnError {
    /// No handler: the exception propagates, the message is not acknowledged, and the
    /// broker redelivers it.
    Never,
    /// Catch every error and acknowledge.
    Always,
    /// Catch the unique violation alone and acknowledge; anything else propagates.
    OnUnique,
}

/// Where the broker puts a message it takes back (a consumer crash, a lost ack, a
/// delivery that ends without an ack).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum Requeue {
    /// No order at all: the broker delivers any message it holds (the default).
    Any,
    /// A FIFO queue; a message taken back goes to its head.
    Head,
    /// A FIFO queue; a message taken back goes to its tail.
    Tail,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HOp {
    /// One transaction with these writes (`BIZ`, `REC`).
    Tx(u8),
    /// Hand the message to the broker.
    Send,
    /// Mark the request's `O` row, in its own transaction.
    Mark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Table {
    /// The `O` rows.
    Record,
    /// The business rows (only with `business_row`).
    Business,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SOp {
    Send,
    Mark,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Scan {
    pub table: Table,
    pub body: Vec<SOp>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum COp {
    /// If the message's id is recorded, skip the transactions that follow.
    Check,
    /// One transaction with these writes (`EFF`, `SEEN`).
    Tx(u8),
    /// Acknowledge the message to the broker.
    Ack,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Design {
    pub handler: Vec<HOp>,
    pub scan: Option<Scan>,
    pub consumer: Vec<COp>,
    /// `--db-errors` only: the consumer's reaction to a failed transaction.
    pub on_error: Option<OnError>,
}

fn writes(m: u8, a: &str, b: &str) -> String {
    match (m & 1 != 0, m & 2 != 0) {
        (true, true) => format!("{a}+{b}"),
        (true, false) => a.to_string(),
        _ => b.to_string(),
    }
}

fn hop(o: HOp) -> String {
    match o {
        HOp::Tx(m) => format!("tx({})", writes(m, "B", "O")),
        HOp::Send => "send".into(),
        HOp::Mark => "mark(O)".into(),
    }
}

fn sop(o: SOp) -> &'static str {
    match o {
        SOp::Send => "send",
        SOp::Mark => "mark",
    }
}

fn cop(o: COp) -> String {
    match o {
        COp::Check => "check(I)".into(),
        COp::Tx(m) => {
            let bang = if m & UNIQ != 0 { "!" } else { "" };
            let e = if m & VER != 0 { "E>v" } else { "E" };
            format!("tx({}{bang})", writes(m & 3, e, "I"))
        }
        COp::Ack => "ack".into(),
    }
}

impl Design {
    pub fn size(&self) -> usize {
        let h: usize = self
            .handler
            .iter()
            .map(|o| match o {
                HOp::Tx(m) => m.count_ones() as usize,
                _ => 1,
            })
            .sum();
        let s = self.scan.as_ref().map_or(0, |s| 1 + s.body.len());
        let c: usize = self
            .consumer
            .iter()
            .map(|o| match o {
                COp::Tx(m) => m.count_ones() as usize,
                _ => 1,
            })
            .sum();
        let e = match self.on_error {
            Some(OnError::Always | OnError::OnUnique) => 1,
            _ => 0,
        };
        h + s + c + e
    }

    pub fn code(&self) -> String {
        let h: Vec<String> = self.handler.iter().map(|&o| hop(o)).collect();
        let s = match &self.scan {
            None => "none".to_string(),
            Some(s) => {
                let body: Vec<&str> = s.body.iter().map(|&o| sop(o)).collect();
                let t = match s.table {
                    Table::Record => "O",
                    Table::Business => "B",
                };
                format!("scan({t}){{{}}}", body.join("; "))
            }
        };
        let c: Vec<String> = self.consumer.iter().map(|&o| cop(o)).collect();
        // The default reaction (no handler) is left unwritten.
        let e = match self.on_error {
            Some(OnError::Always) => " | on error: ack",
            Some(OnError::OnUnique) => " | on error: ack on a unique violation only",
            _ => "",
        };
        format!(
            "handler: {} | scan: {} | consumer: {}{e}",
            h.join("; "),
            s,
            c.join("; ")
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum Prop {
    /// Every request whose business write committed eventually has its effect.
    NoLoss,
    /// No request has its effect twice.
    AtMostOnce,
    /// The consumer acknowledges a message only once its effect is committed.
    AckAfterPersist,
    /// In every state, an effect for a request implies its business write committed.
    NoGhost,
    /// Under fairness, after finitely many crashes: every delivered message ends up
    /// acknowledged, and every `O` row ends up marked.
    Quiescence,
    /// Every business row a scan reads ends up marked (the same, for business rows).
    RowsSettle,
    /// With `updates`: every committed change of the business row eventually has its
    /// effect. Each change is its own request and message, so this is no-loss read
    /// per change.
    EveryChange,
    /// With `state_effect`: once nothing is left to do, the consumer's value for the row
    /// is the value of its last committed change.
    Converges,
}

impl Prop {
    pub fn code(self) -> &'static str {
        match self {
            Prop::NoLoss => "no-loss",
            Prop::AtMostOnce => "at-most-once",
            Prop::AckAfterPersist => "ack-after-persist",
            Prop::NoGhost => "no-ghost",
            Prop::Quiescence => "quiescence",
            Prop::RowsSettle => "rows-settle",
            Prop::EveryChange => "every-change",
            Prop::Converges => "converges",
        }
    }

    pub fn statement(self) -> &'static str {
        match self {
            Prop::NoLoss => {
                "every request whose business write committed eventually has its effect"
            }
            Prop::AtMostOnce => "no request has its effect twice",
            Prop::AckAfterPersist => {
                "the consumer acknowledges a message only once its effect is committed"
            }
            Prop::NoGhost => {
                "in every state, an effect for a request implies its business write committed"
            }
            Prop::Quiescence => {
                "every delivered message ends up acknowledged, every O row ends up marked"
            }
            Prop::RowsSettle => "every business row a scan reads ends up marked",
            Prop::EveryChange => "every committed change eventually has its effect",
            Prop::Converges => {
                "once quiet, the consumer holds the value of the last committed change"
            }
        }
    }
}

/// The three properties of the experiment as first asked.
pub const SPECIFIED: [Prop; 3] = [Prop::NoLoss, Prop::AtMostOnce, Prop::AckAfterPersist];
/// The same, with the two properties the first search showed missing.
pub const STRICT: [Prop; 5] = [
    Prop::NoLoss,
    Prop::AtMostOnce,
    Prop::AckAfterPersist,
    Prop::NoGhost,
    Prop::Quiescence,
];

#[derive(Clone, Debug)]
pub struct Config {
    pub messages: usize,
    pub business_row: bool,
    pub props: Vec<Prop>,
    /// Counterexample-guided: reject a design that replays a stored safety
    /// counterexample, and try one message before two. Off: check every design fully.
    pub guided: bool,
    /// Concurrent consumers (1 or 2). With 2, the unique constraint primitive exists.
    pub consumers: usize,
    /// The two requests change the same business row (implies `business_row`); the
    /// scan of business rows reads the row's last change.
    pub updates: bool,
    /// With `updates`: the second change deletes the row.
    pub deletes: bool,
    /// The effect is keyed by the message: writing it twice leaves one effect.
    pub keyed_effect: bool,
    /// One transient database error may fail a consumer transaction, and the unique
    /// violation is an error too; the consumer's reaction is a hole.
    pub db_errors: bool,
    /// With `updates`: the effect sets the consumer's value for the row to the change's
    /// value, so the last write wins.
    pub state_effect: bool,
    /// With `state_effect`: the consumer may write the effect only if its version is newer.
    pub versioned: bool,
    /// The broker's order.
    pub requeue: Requeue,
    /// Search the consumer alone: the producer is fixed to `tx(B+O)` and
    /// `scan(O){send; mark}`.
    pub fix_producer: bool,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            messages: 2,
            business_row: false,
            props: STRICT.to_vec(),
            guided: true,
            consumers: 1,
            updates: false,
            deletes: false,
            keyed_effect: false,
            db_errors: false,
            state_effect: false,
            versioned: false,
            requeue: Requeue::Any,
            fix_producer: false,
        }
    }
}

/// What the model needs of the configuration.
#[derive(Clone, Copy, Debug)]
struct Model {
    n: usize,
    consumers: usize,
    updates: bool,
    deletes: bool,
    keyed: bool,
    db_errors: bool,
    state: bool,
    requeue: Requeue,
}

impl Model {
    fn of(cfg: &Config) -> Model {
        Model {
            n: cfg.messages,
            consumers: cfg.consumers,
            updates: cfg.updates,
            deletes: cfg.deletes,
            keyed: cfg.keyed_effect,
            db_errors: cfg.db_errors,
            state: cfg.state_effect,
            requeue: cfg.requeue,
        }
    }
}

// ---------------------------------------------------------------------------
// Enumeration

fn arrangements<T: Copy>(items: &[T], keep: &dyn Fn(&[T]) -> bool) -> Vec<Vec<T>> {
    fn go<T: Copy>(
        items: &[T],
        used: &mut Vec<bool>,
        cur: &mut Vec<T>,
        keep: &dyn Fn(&[T]) -> bool,
        out: &mut Vec<Vec<T>>,
    ) {
        if !cur.is_empty() && keep(cur) {
            out.push(cur.clone());
        }
        for i in 0..items.len() {
            if used[i] {
                continue;
            }
            used[i] = true;
            cur.push(items[i]);
            go(items, used, cur, keep, out);
            cur.pop();
            used[i] = false;
        }
    }
    let mut out = Vec::new();
    go(
        items,
        &mut vec![false; items.len()],
        &mut Vec::new(),
        keep,
        &mut out,
    );
    out
}

/// Every handler program: one business write, at most one `O`, one send, one mark.
pub fn handlers() -> Vec<Vec<HOp>> {
    let items = [
        HOp::Tx(BIZ),
        HOp::Tx(REC),
        HOp::Tx(BIZ | REC),
        HOp::Send,
        HOp::Mark,
    ];
    arrangements(&items, &|seq| {
        let count = |bit| {
            seq.iter()
                .filter(|o| matches!(o, HOp::Tx(m) if m & bit != 0))
                .count()
        };
        count(BIZ) == 1 && count(REC) <= 1
    })
}

/// Every consumer program: one effect, at most one id write, one check, one ack.
/// With `unique`, the id write may also be under a unique constraint.
pub fn consumers(unique: bool) -> Vec<Vec<COp>> {
    consumers_with(unique, false)
}

/// The same, with the versioned write when `versioned`.
pub fn consumers_with(unique: bool, versioned: bool) -> Vec<Vec<COp>> {
    let mut items = vec![
        COp::Tx(EFF),
        COp::Tx(SEEN),
        COp::Tx(EFF | SEEN),
        COp::Check,
        COp::Ack,
    ];
    if unique {
        items.push(COp::Tx(SEEN | UNIQ));
        items.push(COp::Tx(EFF | SEEN | UNIQ));
    }
    if versioned {
        items.push(COp::Tx(EFF | VER));
        items.push(COp::Tx(EFF | SEEN | VER));
    }
    arrangements(&items, &|seq| {
        let count = |bit| {
            seq.iter()
                .filter(|o| matches!(o, COp::Tx(m) if m & bit != 0))
                .count()
        };
        count(EFF) == 1 && count(SEEN) <= 1
    })
}

/// No scan, or a scan of one table with a body of sends and marks.
pub fn scans(business_row: bool) -> Vec<Option<Scan>> {
    let mut out = vec![None];
    let mut tables = vec![Table::Record];
    if business_row {
        tables.push(Table::Business);
    }
    for t in tables {
        for body in arrangements(&[SOp::Send, SOp::Mark], &|_| true) {
            out.push(Some(Scan { table: t, body }));
        }
    }
    out
}

pub fn space(business_row: bool) -> Vec<Design> {
    space_for(&Config {
        business_row,
        ..Config::default()
    })
}

/// Every design of the sketch under this configuration.
pub fn space_for(cfg: &Config) -> Vec<Design> {
    let (hs, ss, cs) = (
        handlers(),
        scans(cfg.business_row || cfg.updates),
        consumers_with(cfg.consumers > 1, cfg.state_effect && cfg.versioned),
    );
    let reactions: Vec<Option<OnError>> = if cfg.db_errors {
        vec![
            Some(OnError::Never),
            Some(OnError::Always),
            Some(OnError::OnUnique),
        ]
    } else {
        vec![None]
    };
    let mut out = Vec::with_capacity(hs.len() * ss.len() * cs.len() * reactions.len());
    let outbox_handler = vec![HOp::Tx(BIZ | REC)];
    let outbox_scan = Some(Scan {
        table: Table::Record,
        body: vec![SOp::Send, SOp::Mark],
    });
    for h in &hs {
        if cfg.fix_producer && *h != outbox_handler {
            continue;
        }
        for s in &ss {
            if cfg.fix_producer && *s != outbox_scan {
                continue;
            }
            for c in &cs {
                for &on_error in &reactions {
                    out.push(Design {
                        handler: h.clone(),
                        scan: s.clone(),
                        consumer: c.clone(),
                        on_error,
                    });
                }
            }
        }
    }
    out
}

/// The designs one operation smaller, with what was removed. `B` and `E` stay.
pub fn deletions(d: &Design) -> Vec<(String, Design)> {
    let mut out = Vec::new();
    for (i, &o) in d.handler.iter().enumerate() {
        let mut h = d.handler.clone();
        let what = match o {
            HOp::Tx(m) if m & REC == 0 => continue,
            HOp::Tx(m) if m == REC => {
                h.remove(i);
                "the handler's tx(O)".to_string()
            }
            HOp::Tx(m) => {
                h[i] = HOp::Tx(m & !REC);
                "O from the handler's tx(B+O)".to_string()
            }
            other => {
                h.remove(i);
                format!("the handler's {}", hop(other))
            }
        };
        out.push((
            what,
            Design {
                handler: h,
                ..d.clone()
            },
        ));
    }
    if let Some(s) = &d.scan {
        for (i, &o) in s.body.iter().enumerate() {
            let mut body = s.body.clone();
            body.remove(i);
            let (what, scan) = if body.is_empty() {
                ("the scan".to_string(), None)
            } else {
                (
                    format!("the scan's {}", sop(o)),
                    Some(Scan {
                        table: s.table,
                        body,
                    }),
                )
            };
            out.push((what, Design { scan, ..d.clone() }));
        }
    }
    if let Some(OnError::Always | OnError::OnUnique) = d.on_error {
        out.push((
            "the consumer's error handler".to_string(),
            Design {
                on_error: Some(OnError::Never),
                ..d.clone()
            },
        ));
    }
    for (i, &o) in d.consumer.iter().enumerate() {
        if let COp::Tx(m) = o
            && m & VER != 0
        {
            let mut c = d.consumer.clone();
            c[i] = COp::Tx(m & !VER);
            out.push((
                format!("the version condition of the consumer's {}", cop(o)),
                Design {
                    consumer: c,
                    ..d.clone()
                },
            ));
        }
        if let COp::Tx(m) = o
            && m & UNIQ != 0
        {
            let mut c = d.consumer.clone();
            c[i] = COp::Tx(m & !UNIQ);
            out.push((
                format!("the unique constraint of the consumer's {}", cop(o)),
                Design {
                    consumer: c,
                    ..d.clone()
                },
            ));
        }
        let mut c = d.consumer.clone();
        let what = match o {
            COp::Tx(m) if m & SEEN == 0 => continue,
            COp::Tx(m) if m & EFF == 0 => {
                c.remove(i);
                format!("the consumer's {}", cop(o))
            }
            COp::Tx(m) => {
                c[i] = COp::Tx(m & !SEEN & !UNIQ);
                format!("I from the consumer's {}", cop(o))
            }
            other => {
                c.remove(i);
                format!("the consumer's {}", cop(other))
            }
        };
        out.push((
            what,
            Design {
                consumer: c,
                ..d.clone()
            },
        ));
    }
    out
}

// ---------------------------------------------------------------------------
// Model

const DONE: u8 = 254;
const DEAD: u8 = 255;
const NONE: u8 = 255;
/// Copies of a message the broker counts exactly; above, "at least CAP". A design that
/// sends a bounded number of times never reaches it (at most 4 copies: one inline send,
/// two from a scan cut by the crash, one from the lost ack).
const CAP: u8 = 5;
/// With an ordered broker: a send waits while the queue holds this many messages. A
/// message taken back never waits (two more slots, one per consumer).
const QL: usize = 4;

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct St {
    h: [u8; 2],
    biz: [bool; 2],
    /// 0: no `O` row, 1: unmarked, 2: marked.
    rec: [u8; 2],
    bmark: [bool; 2],
    q: [u8; 2],
    lrow: u8,
    lpc: u8,
    /// Per consumer: the message in hand, the next operation, skipping, acknowledged.
    cmsg: [u8; 2],
    cpc: [u8; 2],
    cskip: [bool; 2],
    cacked: [bool; 2],
    eff: [u8; 2],
    seen: [bool; 2],
    /// Transient database errors left (`db_errors`).
    dberr: u8,
    /// `state_effect`: the consumer's value for the row (0: none), which is the version of
    /// the change it came from.
    cval: u8,
    /// Ordered broker: the queue, head first, and its length.
    seq: [u8; QL + 2],
    qlen: u8,
    /// Commit order (1, 2) of each request's O row and business write, kept only when an
    /// order is needed; `nseq` counts the commits.
    oseq: [u8; 2],
    bseq: [u8; 2],
    nseq: u8,
    crash: u8,
    lost: u8,
    bad_ack: bool,
    /// Delivered and not acknowledged since.
    dun: [bool; 2],
    /// With `updates`: the change last committed to the shared business row (0: none,
    /// else its request + 1), and whether the row was deleted.
    bver: u8,
    bgone: bool,
}

impl St {
    fn initial(n: usize) -> St {
        let mut h = [DONE; 2];
        for x in h.iter_mut().take(n) {
            *x = 0;
        }
        St {
            h,
            biz: [false; 2],
            rec: [0; 2],
            bmark: [false; 2],
            q: [0; 2],
            lrow: NONE,
            lpc: 0,
            cmsg: [NONE; 2],
            cpc: [0; 2],
            cskip: [false; 2],
            cacked: [false; 2],
            eff: [0; 2],
            seen: [false; 2],
            crash: 1,
            lost: 1,
            bad_ack: false,
            dun: [false; 2],
            bver: 0,
            bgone: false,
            dberr: 0,
            cval: 0,
            seq: [NONE; QL + 2],
            qlen: 0,
            oseq: [0; 2],
            bseq: [0; 2],
            nseq: 0,
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Act {
    /// Request, op index, note: 1 when the business write deletes the shared row.
    Handler(u8, u8, u8),
    /// The message the scan picked; true when it reads the shared business row.
    Pick(u8, bool),
    ScanStep(u8, u8, bool),
    /// Consumer, message.
    Deliver(u8, u8),
    /// Consumer, op index, message, note: 0 plain, 1 ack lost, 2 check finds the id,
    /// 3 tx skipped, 4 the unique constraint aborts the transaction, 5 (6) unique
    /// violation raised, no ack (acked), 7 (8) transient error raised, no ack (acked),
    /// 9 the versioned write finds a version as new or newer and writes no effect.
    Consume(u8, u8, u8, u8),
    Finish(u8, u8, bool),
    CrashService,
    CrashConsumer(u8),
}

/// One step of a counterexample, structured: who acts, on whom, and whether it is a
/// fault. `to` is `None` for a step that stays with its actor (a note).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Event {
    /// `R1`, `R2` (the requests' handlers), `DB`, `Scan`, `Broker`, `C1`, `C2`, or
    /// `Service` (the handlers and the scan together, for their crash).
    pub from: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    pub text: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub fault: bool,
}

fn consumer_name(c: u8) -> &'static str {
    if c == 0 {
        "consumer"
    } else {
        "second consumer"
    }
}

impl Act {
    /// Strong-fairness class; `None` for faults, which are never forced.
    fn class(self) -> Option<u8> {
        match self {
            Act::Handler(r, _, _) => Some(r),
            Act::Pick(r, _) => Some(2 + r),
            Act::ScanStep(..) => Some(4),
            Act::Deliver(_, m) => Some(5 + m),
            Act::Consume(_, _, _, 1 | 7 | 8) => None,
            Act::Consume(c, ..) | Act::Finish(c, ..) => Some(7 + c),
            Act::CrashService | Act::CrashConsumer(_) => None,
        }
    }

    fn event(self, d: &Design) -> Event {
        let ev = |from: String, to: Option<&str>, text: String, fault: bool| Event {
            from,
            to: to.map(str::to_string),
            text,
            fault,
        };
        let req = |r: u8| format!("R{}", r + 1);
        let con = |c: u8| format!("C{}", c + 1);
        match self {
            Act::Handler(r, i, note) => match d.handler[i as usize] {
                HOp::Tx(m) if note == 1 => ev(
                    req(r),
                    Some("DB"),
                    format!("commits tx({}): B deletes the row", writes(m, "B", "O")),
                    false,
                ),
                HOp::Tx(m) => ev(
                    req(r),
                    Some("DB"),
                    format!("commits tx({})", writes(m, "B", "O")),
                    false,
                ),
                HOp::Send => ev(req(r), Some("Broker"), format!("message {}", r + 1), false),
                HOp::Mark => ev(req(r), Some("DB"), "marks its O row".into(), false),
            },
            Act::Pick(r, false) => ev(
                "Scan".into(),
                Some("DB"),
                format!("picks row {}", r + 1),
                false,
            ),
            Act::Pick(r, true) => ev(
                "Scan".into(),
                Some("DB"),
                format!("reads the row: last change is change {}", r + 1),
                false,
            ),
            Act::ScanStep(i, r, shared) => {
                let s = d.scan.as_ref().expect("a scan step needs a scan");
                match (s.body[i as usize], shared) {
                    (SOp::Send, _) => ev(
                        "Scan".into(),
                        Some("Broker"),
                        format!("message {}", r + 1),
                        false,
                    ),
                    (SOp::Mark, false) => ev(
                        "Scan".into(),
                        Some("DB"),
                        format!("marks row {}", r + 1),
                        false,
                    ),
                    (SOp::Mark, true) => {
                        ev("Scan".into(), Some("DB"), "marks the row".into(), false)
                    }
                }
            }
            Act::Deliver(c, m) => ev(
                "Broker".into(),
                Some(&con(c)),
                format!("message {}", m + 1),
                false,
            ),
            Act::Consume(c, i, m, note) => {
                let op = d.consumer[i as usize];
                let k = m + 1;
                let (to, text, fault) = match (op, note) {
                    (COp::Check, 2) => (
                        Some("DB"),
                        format!("check(I) of {k}: recorded, skip"),
                        false,
                    ),
                    (COp::Check, _) => {
                        (Some("DB"), format!("check(I) of {k}: not recorded"), false)
                    }
                    (COp::Ack, 1) => (Some("Broker"), format!("ack {k} LOST"), true),
                    (COp::Ack, _) => (Some("Broker"), format!("ack {k}"), false),
                    (_, 3) => (None, format!("{} of {k} skipped", cop(op)), false),
                    (_, 4) => (
                        Some("DB"),
                        format!("{} of {k}: duplicate, aborts", cop(op)),
                        false,
                    ),
                    (_, 5) => (
                        Some("DB"),
                        format!("{} of {k}: UNIQUE VIOLATION, raised, no ack", cop(op)),
                        false,
                    ),
                    (_, 6) => (
                        Some("DB"),
                        format!("{} of {k}: UNIQUE VIOLATION, caught, ack", cop(op)),
                        false,
                    ),
                    (_, 7) => (
                        Some("DB"),
                        format!("{} of {k}: TRANSIENT ERROR, raised, no ack", cop(op)),
                        true,
                    ),
                    (_, 8) => (
                        Some("DB"),
                        format!("{} of {k}: TRANSIENT ERROR, caught, ack", cop(op)),
                        true,
                    ),
                    (_, 9) => (
                        Some("DB"),
                        format!("{} of {k}: not newer, no write", cop(op)),
                        false,
                    ),
                    (COp::Tx(_), _) => (Some("DB"), format!("commits {} of {k}", cop(op)), false),
                };
                ev(con(c), to, text, fault)
            }
            Act::Finish(c, m, true) => ev(
                con(c),
                Some("Broker"),
                format!("done with {}, no ack: redelivered", m + 1),
                false,
            ),
            Act::Finish(c, m, false) => ev(con(c), None, format!("done with {}", m + 1), false),
            Act::CrashService => ev(
                "Service".into(),
                None,
                "CRASH: requests in progress and the scan stop".into(),
                true,
            ),
            Act::CrashConsumer(c) => ev(
                con(c),
                None,
                "CRASH: an unacknowledged message goes back".into(),
                true,
            ),
        }
    }

    fn describe(self, d: &Design) -> String {
        match self {
            Act::Handler(r, i, note) => {
                let what = match d.handler[i as usize] {
                    HOp::Tx(m) if note == 1 => {
                        format!("commits tx({}): B deletes the row", writes(m, "B", "O"))
                    }
                    HOp::Tx(m) => format!("commits tx({})", writes(m, "B", "O")),
                    HOp::Send => "sends the message".into(),
                    HOp::Mark => "marks its O row".into(),
                };
                format!("request {}: handler {what}", r + 1)
            }
            Act::Pick(r, false) => format!("scan picks row {}", r + 1),
            Act::Pick(r, true) => format!(
                "scan reads the business row: its last change is change {}",
                r + 1
            ),
            Act::ScanStep(i, r, shared) => {
                let s = d.scan.as_ref().expect("a scan step needs a scan");
                match (s.body[i as usize], shared) {
                    (SOp::Send, _) => format!("scan sends message {}", r + 1),
                    (SOp::Mark, false) => format!("scan marks row {}", r + 1),
                    (SOp::Mark, true) => "scan marks the business row".to_string(),
                }
            }
            Act::Deliver(c, m) => format!(
                "broker delivers message {} to the {}",
                m + 1,
                consumer_name(c)
            ),
            Act::Consume(c, i, m, note) => {
                let op = d.consumer[i as usize];
                let what = match (op, note) {
                    (COp::Check, 2) => "check(I): already recorded, skips".to_string(),
                    (COp::Check, _) => "check(I): not recorded".to_string(),
                    (COp::Ack, 1) => "ack (LOST: the broker keeps the message)".to_string(),
                    (_, 3) => format!("{} skipped", cop(op)),
                    (_, 4) => format!("{}: I already recorded, aborts and skips", cop(op)),
                    (_, 5) => format!(
                        "{}: UNIQUE VIOLATION, the exception propagates, no ack",
                        cop(op)
                    ),
                    (_, 6) => format!("{}: UNIQUE VIOLATION, caught: ack", cop(op)),
                    (_, 7) => format!(
                        "{}: TRANSIENT DB ERROR, the exception propagates, no ack",
                        cop(op)
                    ),
                    (_, 8) => format!("{}: TRANSIENT DB ERROR, caught: ack", cop(op)),
                    (_, 9) => format!("commits {}: not newer, the effect is not written", cop(op)),
                    (COp::Tx(_), _) => format!("commits {}", cop(op)),
                    (COp::Ack, _) => "ack".to_string(),
                };
                format!("{}, message {}: {what}", consumer_name(c), m + 1)
            }
            Act::Finish(c, m, true) => format!(
                "{} done with message {} without an ack: the broker redelivers it",
                consumer_name(c),
                m + 1
            ),
            Act::Finish(c, m, false) => {
                format!("{} done with message {}", consumer_name(c), m + 1)
            }
            Act::CrashService => {
                "CRASH of the service: requests in progress and the scan stop".into()
            }
            Act::CrashConsumer(c) => format!(
                "CRASH of the {}: an unacknowledged message goes back to the broker",
                consumer_name(c)
            ),
        }
    }
}

fn inc(x: u8) -> u8 {
    (x + 1).min(CAP)
}

fn ordered(md: &Model) -> bool {
    md.requeue != Requeue::Any
}

/// A send: false when an ordered broker is full and the send must wait.
fn send(t: &mut St, md: &Model, m: usize) -> bool {
    if !ordered(md) {
        t.q[m] = inc(t.q[m]);
        return true;
    }
    if t.qlen as usize >= QL {
        return false;
    }
    t.seq[t.qlen as usize] = m as u8;
    t.qlen += 1;
    t.q[m] += 1;
    true
}

/// The broker takes a delivered message back.
fn take_back(t: &mut St, md: &Model, m: usize) {
    match md.requeue {
        Requeue::Any => t.q[m] = inc(t.q[m]),
        Requeue::Tail => {
            t.seq[t.qlen as usize] = m as u8;
            t.qlen += 1;
            t.q[m] += 1;
        }
        Requeue::Head => {
            t.seq.copy_within(0..t.qlen as usize, 1);
            t.seq[0] = m as u8;
            t.qlen += 1;
            t.q[m] += 1;
        }
    }
}

/// Whether message `m` is dealt with: its effect written, or, for a value, a newer one.
fn handled(s: &St, md: &Model, m: usize) -> bool {
    s.eff[m] > 0 || (md.state && s.bseq[m] > 0 && s.cval >= s.bseq[m])
}

/// The messages the scan can pick: one per unmarked row; with `updates`, the last
/// change of the shared business row while it is unmarked. With an ordered broker the
/// scan reads in commit order, so it picks the oldest row.
fn picks(t: Table, s: &St, m: &Model) -> Vec<u8> {
    let mut rows: Vec<u8> = match t {
        Table::Record => (0..m.n)
            .filter(|&r| s.rec[r] == 1)
            .map(|r| r as u8)
            .collect(),
        Table::Business if m.updates => {
            if s.bver > 0 && !s.bmark[0] && !s.bgone {
                vec![s.bver - 1]
            } else {
                vec![]
            }
        }
        Table::Business => (0..m.n)
            .filter(|&r| s.biz[r] && !s.bmark[r])
            .map(|r| r as u8)
            .collect(),
    };
    if ordered(m) && rows.len() > 1 {
        let key = |r: u8| match t {
            Table::Record => s.oseq[r as usize],
            Table::Business => s.bseq[r as usize],
        };
        let first = *rows.iter().min_by_key(|&&r| key(r)).expect("non-empty");
        rows = vec![first];
    }
    rows
}

fn successors(d: &Design, md: &Model, s: &St, out: &mut Vec<(Act, St)>) {
    let n = md.n;
    let keep_order = ordered(md) || md.state;
    for r in 0..n {
        let pc = s.h[r];
        if pc >= DONE {
            continue;
        }
        let mut t = s.clone();
        let mut note = 0;
        match d.handler[pc as usize] {
            HOp::Tx(m) => {
                if m & BIZ != 0 {
                    t.biz[r] = true;
                    if keep_order {
                        t.nseq += 1;
                        t.bseq[r] = t.nseq;
                    }
                    if md.updates {
                        // The change committed second deletes the row, with --deletes.
                        if md.deletes && s.bver != 0 {
                            t.bgone = true;
                            note = 1;
                        }
                        t.bver = r as u8 + 1;
                        t.bmark[0] = false;
                    }
                }
                if m & REC != 0 && t.rec[r] == 0 {
                    t.rec[r] = 1;
                    if keep_order {
                        if m & BIZ == 0 {
                            t.nseq += 1;
                        }
                        t.oseq[r] = t.nseq;
                    }
                }
            }
            HOp::Send => {
                if !send(&mut t, md, r) {
                    continue;
                }
            }
            HOp::Mark => {
                if t.rec[r] == 1 {
                    t.rec[r] = 2;
                }
            }
        }
        t.h[r] = if pc as usize + 1 == d.handler.len() {
            DONE
        } else {
            pc + 1
        };
        out.push((Act::Handler(r as u8, pc, note), t));
    }

    if let Some(sc) = &d.scan {
        let shared = md.updates && sc.table == Table::Business;
        if s.lrow == NONE {
            for r in picks(sc.table, s, md) {
                let mut t = s.clone();
                t.lrow = r;
                t.lpc = 0;
                out.push((Act::Pick(r, shared), t));
            }
        } else {
            let (r, i) = (s.lrow as usize, s.lpc as usize);
            let mut t = s.clone();
            let mut blocked = false;
            match sc.body[i] {
                SOp::Send => blocked = !send(&mut t, md, r),
                SOp::Mark => match sc.table {
                    Table::Record => {
                        if t.rec[r] == 1 {
                            t.rec[r] = 2;
                        }
                    }
                    // The row is marked whatever change it holds by now.
                    Table::Business if md.updates => t.bmark[0] = true,
                    Table::Business => t.bmark[r] = true,
                },
            }
            if !blocked {
                if i + 1 == sc.body.len() {
                    t.lrow = NONE;
                    t.lpc = 0;
                } else {
                    t.lpc += 1;
                }
                out.push((Act::ScanStep(i as u8, r as u8, shared), t));
            }
        }
    }

    if s.crash > 0 && ((0..n).any(|r| s.h[r] < DONE) || s.lrow != NONE) {
        let mut t = s.clone();
        t.crash -= 1;
        for h in t.h.iter_mut().take(n) {
            if *h < DONE {
                *h = DEAD;
            }
        }
        t.lrow = NONE;
        t.lpc = 0;
        out.push((Act::CrashService, t));
    }

    for c in 0..md.consumers {
        consumer_steps(d, md, s, c, out);
    }
}

fn consumer_steps(d: &Design, md: &Model, s: &St, c: usize, out: &mut Vec<(Act, St)>) {
    let cu = c as u8;
    let reset = |t: &mut St| {
        t.cmsg[c] = NONE;
        t.cpc[c] = 0;
        t.cskip[c] = false;
        t.cacked[c] = false;
    };
    if s.cmsg[c] == NONE {
        let take = |t: &mut St, m: usize| {
            t.cmsg[c] = m as u8;
            t.cpc[c] = 0;
            t.cskip[c] = false;
            t.cacked[c] = false;
            t.dun[m] = true;
        };
        if ordered(md) {
            if s.qlen > 0 {
                let mut t = s.clone();
                let m = t.seq[0] as usize;
                t.seq.copy_within(1..t.qlen as usize, 0);
                t.qlen -= 1;
                t.seq[t.qlen as usize] = NONE;
                t.q[m] -= 1;
                take(&mut t, m);
                out.push((Act::Deliver(cu, m as u8), t));
            }
            return;
        }
        for m in 0..md.n {
            if s.q[m] == 0 {
                continue;
            }
            let mut t = s.clone();
            take(&mut t, m);
            t.q[m] -= 1;
            out.push((Act::Deliver(cu, m as u8), t.clone()));
            if s.q[m] == CAP {
                // "At least CAP" copies: as many may remain.
                t.q[m] = CAP;
                out.push((Act::Deliver(cu, m as u8), t));
            }
        }
        return;
    }

    let (m, i) = (s.cmsg[c] as usize, s.cpc[c] as usize);
    let len = d.consumer.len() as u8;
    // A failed transaction: the exception ends the consumer's run, and its handler
    // decides on the ack.
    let raise = |t: &mut St, unique: bool| -> u8 {
        t.cpc[c] = len;
        let ack = match d.on_error.unwrap_or(OnError::Never) {
            OnError::Never => false,
            OnError::Always => true,
            OnError::OnUnique => unique,
        };
        if ack {
            if !handled(t, md, m) {
                t.bad_ack = true;
            }
            t.cacked[c] = true;
            t.dun[m] = false;
        }
        match (unique, ack) {
            (true, false) => 5,
            (true, true) => 6,
            (false, false) => 7,
            (false, true) => 8,
        }
    };
    if i < d.consumer.len() {
        let mut t = s.clone();
        t.cpc[c] += 1;
        let mut note = 0;
        match d.consumer[i] {
            COp::Check => {
                if t.seen[m] {
                    t.cskip[c] = true;
                    note = 2;
                }
            }
            COp::Tx(w) => {
                if t.cskip[c] {
                    note = 3;
                } else if w & UNIQ != 0 && t.seen[m] {
                    if md.db_errors {
                        note = raise(&mut t, true);
                    } else {
                        t.cskip[c] = true;
                        note = 4;
                    }
                } else {
                    if md.db_errors && s.dberr > 0 {
                        // The fault: the transaction fails and writes nothing.
                        let mut e = s.clone();
                        e.cpc[c] += 1;
                        e.dberr -= 1;
                        let n = raise(&mut e, false);
                        out.push((Act::Consume(cu, i as u8, m as u8, n), e));
                    }
                    if w & EFF != 0 {
                        if md.state {
                            let v = if t.bseq[m] == 0 { NONE } else { t.bseq[m] };
                            if w & VER != 0 && v != NONE && v <= t.cval {
                                note = 9;
                            } else {
                                t.cval = v;
                                t.eff[m] = 1;
                            }
                        } else if md.keyed {
                            t.eff[m] = 1;
                        } else {
                            t.eff[m] = (t.eff[m] + 1).min(2);
                        }
                    }
                    if w & SEEN != 0 {
                        t.seen[m] = true;
                    }
                }
            }
            COp::Ack => {
                if !handled(&t, md, m) {
                    t.bad_ack = true;
                }
                t.cacked[c] = true;
                if s.lost > 0 {
                    let mut l = t.clone();
                    l.lost -= 1;
                    take_back(&mut l, md, m);
                    out.push((Act::Consume(cu, i as u8, m as u8, 1), l));
                }
                t.dun[m] = false;
            }
        }
        out.push((Act::Consume(cu, i as u8, m as u8, note), t));
    } else {
        let mut t = s.clone();
        let redeliver = !s.cacked[c];
        if redeliver {
            take_back(&mut t, md, m);
        }
        reset(&mut t);
        out.push((Act::Finish(cu, m as u8, redeliver), t));
    }
    if s.crash > 0 {
        let mut t = s.clone();
        t.crash -= 1;
        if !s.cacked[c] {
            take_back(&mut t, md, m);
        }
        reset(&mut t);
        out.push((Act::CrashConsumer(cu), t));
    }
}

struct Graph {
    states: Vec<St>,
    parent: Vec<Option<(u32, Act)>>,
    edges: Vec<Vec<(Act, u32)>>,
}

impl Graph {
    fn transitions(&self) -> usize {
        self.edges.iter().map(Vec::len).sum()
    }

    fn acts_to(&self, mut i: u32) -> Vec<Act> {
        let mut out = Vec::new();
        while let Some((p, a)) = self.parent[i as usize] {
            out.push(a);
            i = p;
        }
        out.reverse();
        out
    }

    /// A way back from `s` to itself inside `comp` that takes every fairness class
    /// the component takes inside, so that repeating it is a fair run.
    fn cycle(&self, s: u32, comp: &HashSet<u32>) -> Vec<Act> {
        let mut need = 0u16;
        for &u in comp {
            for (a, w) in &self.edges[u as usize] {
                if let (true, Some(c)) = (comp.contains(w), a.class()) {
                    need |= 1 << c;
                }
            }
        }
        let mut path: Vec<Act> = Vec::new();
        let (mut cur, mut done) = (s, 0u16);
        loop {
            let missing = need & !done;
            let hit = |a: &Act, w: u32| {
                if missing != 0 {
                    a.class().is_some_and(|c| missing & (1 << c) != 0)
                } else {
                    w == s
                }
            };
            let mut prev: HashMap<u32, (u32, Act)> = HashMap::new();
            let mut queue = std::collections::VecDeque::from([cur]);
            let mut seen = HashSet::from([cur]);
            let mut step: Option<(u32, Act, u32)> = None;
            'bfs: while let Some(u) = queue.pop_front() {
                for &(a, w) in &self.edges[u as usize] {
                    if !comp.contains(&w) {
                        continue;
                    }
                    if hit(&a, w) {
                        step = Some((u, a, w));
                        break 'bfs;
                    }
                    if seen.insert(w) {
                        prev.insert(w, (u, a));
                        queue.push_back(w);
                    }
                }
            }
            let Some((u, a, w)) = step else {
                break;
            };
            let mut seg = vec![a];
            let mut x = u;
            while x != cur {
                let (p, pa) = prev[&x];
                seg.push(pa);
                x = p;
            }
            seg.reverse();
            for e in &seg {
                if let Some(c) = e.class() {
                    done |= 1 << c;
                }
            }
            path.extend(seg);
            cur = w;
            if missing == 0 {
                break;
            }
        }
        path
    }
}

fn explore(d: &Design, md: &Model) -> Graph {
    explore_until(d, md, &|_| false).0
}

/// Breadth-first exploration that stops at the first state where `stop` holds, and
/// returns its index: the shortest run to it is then in `parent`.
fn explore_until(d: &Design, md: &Model, stop: &dyn Fn(&St) -> bool) -> (Graph, Option<u32>) {
    let mut init = St::initial(md.n);
    if md.db_errors {
        init.dberr = 1;
    }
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
        successors(d, md, &g.states[i], &mut buf);
        let mut out = Vec::with_capacity(buf.len());
        for (a, t) in buf.drain(..) {
            let j = match index.get(&t) {
                Some(&j) => j,
                None => {
                    let j = g.states.len() as u32;
                    let bad = stop(&t);
                    index.insert(t.clone(), j);
                    g.states.push(t);
                    g.parent.push(Some((i as u32, a)));
                    if bad {
                        return (g, Some(j));
                    }
                    j
                }
            };
            out.push((a, j));
        }
        g.edges.push(out);
        i += 1;
    }
    (g, None)
}

/// Strongly connected components of the subgraph induced by `inside`.
fn sccs(g: &Graph, inside: &[bool]) -> Vec<Vec<u32>> {
    let n = g.states.len();
    let mut index = vec![u32::MAX; n];
    let mut low = vec![0u32; n];
    let mut on = vec![false; n];
    let mut stack: Vec<u32> = Vec::new();
    let mut call: Vec<(u32, usize)> = Vec::new();
    let mut out = Vec::new();
    let mut next = 0u32;
    for root in 0..n {
        if !inside[root] || index[root] != u32::MAX {
            continue;
        }
        index[root] = next;
        low[root] = next;
        next += 1;
        stack.push(root as u32);
        on[root] = true;
        call.push((root as u32, 0));
        while let Some(&(v, ei)) = call.last() {
            let vu = v as usize;
            if ei < g.edges[vu].len() {
                call.last_mut().expect("non-empty").1 += 1;
                let w = g.edges[vu][ei].1;
                let wu = w as usize;
                if !inside[wu] {
                    continue;
                }
                if index[wu] == u32::MAX {
                    index[wu] = next;
                    low[wu] = next;
                    next += 1;
                    stack.push(w);
                    on[wu] = true;
                    call.push((w, 0));
                } else if on[wu] {
                    low[vu] = low[vu].min(index[wu]);
                }
            } else {
                call.pop();
                if let Some(&(u, _)) = call.last() {
                    low[u as usize] = low[u as usize].min(low[vu]);
                }
                if low[vu] == index[vu] {
                    let mut comp = Vec::new();
                    loop {
                        let w = stack.pop().expect("tarjan stack");
                        on[w as usize] = false;
                        comp.push(w);
                        if w == v {
                            break;
                        }
                    }
                    out.push(comp);
                }
            }
        }
    }
    out
}

/// Bit set of the fairness classes enabled in each state.
fn enabled(g: &Graph) -> Vec<u16> {
    g.edges
        .iter()
        .map(|es| {
            es.iter()
                .filter_map(|(a, _)| a.class())
                .fold(0u16, |m, c| m | (1 << c))
        })
        .collect()
}

enum Stuck {
    /// A state where nothing fair can happen.
    Dead(u32),
    /// A strongly fair cycle, as a set of states.
    Cycle(Vec<u32>),
}

/// A fair run that stays forever among `pending` states, if any: the one reached by
/// the shortest run.
fn fair_stuck(g: &Graph, en: &[u16], pending: &[bool]) -> Option<Stuck> {
    let n = g.states.len();
    let dead = (0..n).find(|&s| pending[s] && en[s] == 0).map(|s| s as u32);
    let cycle = fair_cycle(g, en, pending);
    match (dead, cycle) {
        (Some(d), Some(c)) if c.iter().min().is_some_and(|&m| m < d) => Some(Stuck::Cycle(c)),
        (Some(d), _) => Some(Stuck::Dead(d)),
        (None, Some(c)) => Some(Stuck::Cycle(c)),
        (None, None) => None,
    }
}

/// The strongly fair cycles among `pending` states; the one whose first state is
/// reached by the shortest run.
fn fair_cycle(g: &Graph, en: &[u16], pending: &[bool]) -> Option<Vec<u32>> {
    let n = g.states.len();
    let mut best: Option<Vec<u32>> = None;
    let mut work: Vec<Vec<u32>> = vec![(0..n as u32).filter(|&s| pending[s as usize]).collect()];
    let mut inside = vec![false; n];
    let mut comp_of = vec![u32::MAX; n];
    while let Some(set) = work.pop() {
        for &s in &set {
            inside[s as usize] = true;
        }
        let comps = sccs(g, &inside);
        for &s in &set {
            inside[s as usize] = false;
        }
        for (k, comp) in comps.into_iter().enumerate() {
            for &s in &comp {
                comp_of[s as usize] = k as u32;
            }
            let k = k as u32;
            let co = &comp_of;
            let internal = |u: u32| {
                g.edges[u as usize]
                    .iter()
                    .filter(move |(_, w)| co[*w as usize] == k)
            };
            let cyclic = comp.len() > 1 || internal(comp[0]).next().is_some();
            if cyclic {
                let (mut taken, mut on) = (0u16, 0u16);
                for &u in &comp {
                    on |= en[u as usize];
                    for (a, _) in internal(u) {
                        if let Some(c) = a.class() {
                            taken |= 1 << c;
                        }
                    }
                }
                let bad = on & !taken;
                if bad == 0 {
                    let first = |c: &Vec<u32>| *c.iter().min().expect("non-empty");
                    if best.as_ref().is_none_or(|b| first(&comp) < first(b)) {
                        best = Some(comp.clone());
                    }
                    for &s in &comp {
                        comp_of[s as usize] = u32::MAX;
                    }
                    continue;
                }
                let sub: Vec<u32> = comp
                    .iter()
                    .copied()
                    .filter(|&u| en[u as usize] & bad == 0)
                    .collect();
                if !sub.is_empty() {
                    work.push(sub);
                }
            }
            for &s in &comp {
                comp_of[s as usize] = u32::MAX;
            }
        }
    }
    best
}

#[derive(Clone, Debug, Serialize)]
pub struct Verdict {
    pub property: Prop,
    pub holds: bool,
    /// A shortest run to the violation, or to the states a fair run never leaves.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub trace: Vec<String>,
    /// For a liveness violation: a cycle the run can repeat forever there; empty when
    /// nothing fair can happen any more.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cycle: Vec<String>,
    /// The same run and cycle, structured.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Event>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub loop_steps: Vec<Event>,
}

impl Verdict {
    fn holds(property: Prop) -> Verdict {
        Verdict {
            property,
            holds: true,
            trace: vec![],
            cycle: vec![],
            steps: vec![],
            loop_steps: vec![],
        }
    }

    fn fails(property: Prop, d: &Design, run: &[Act], cycle: &[Act]) -> Verdict {
        Verdict {
            property,
            holds: false,
            trace: run.iter().map(|a| a.describe(d)).collect(),
            cycle: cycle.iter().map(|a| a.describe(d)).collect(),
            steps: run.iter().map(|a| a.event(d)).collect(),
            loop_steps: cycle.iter().map(|a| a.event(d)).collect(),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct CheckReport {
    pub design: String,
    pub size: usize,
    pub states: usize,
    pub transitions: usize,
    pub verdicts: Vec<Verdict>,
    /// With an ordered broker: some run filled the queue, and a send had to wait.
    pub bound_reached: bool,
}

impl CheckReport {
    pub fn valid(&self) -> bool {
        self.verdicts.iter().all(|v| v.holds)
    }

    pub fn first_failure(&self) -> Option<&Verdict> {
        self.verdicts.iter().find(|v| !v.holds)
    }
}

fn safety(p: Prop) -> bool {
    matches!(p, Prop::AtMostOnce | Prop::AckAfterPersist | Prop::NoGhost)
}

fn violates(p: Prop, s: &St, n: usize) -> bool {
    match p {
        Prop::AtMostOnce => s.eff.iter().any(|&e| e >= 2),
        Prop::AckAfterPersist => s.bad_ack,
        Prop::NoGhost => (0..n).any(|r| s.eff[r] > 0 && !s.biz[r]),
        Prop::NoLoss
        | Prop::Quiescence
        | Prop::RowsSettle
        | Prop::EveryChange
        | Prop::Converges => false,
    }
}

/// What a safety counterexample relies on: the operations it executes. Any design
/// that starts with the same operations (and has exactly the same program where the
/// run went past its end) can replay the run, so it breaks the same property.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Pattern {
    /// The model it was found in: it holds in every model with as many messages or more.
    messages: usize,
    property: Prop,
    handler: Vec<HOp>,
    /// `None` when the run never uses the scan; else the table, the body prefix it
    /// ran, and whether it ran past the body's end.
    scan: Option<(Table, Vec<SOp>, bool)>,
    consumer: Vec<COp>,
    consumer_exact: bool,
    /// When the run raised an error in the consumer: the reaction it ran.
    on_error: Option<Option<OnError>>,
}

impl Pattern {
    fn from_run(d: &Design, n: usize, property: Prop, acts: &[Act]) -> Pattern {
        let (mut h, mut c, mut c_exact) = (0usize, 0usize, false);
        let mut scan: Option<(usize, bool)> = None;
        let mut raised = false;
        for a in acts {
            if let Act::Consume(_, _, _, 5..=8) = *a {
                raised = true;
            }
            match *a {
                Act::Handler(_, i, _) => h = h.max(i as usize + 1),
                Act::Pick(..) => {
                    scan.get_or_insert((0, false));
                }
                Act::ScanStep(i, _, _) => {
                    let body = d.scan.as_ref().map_or(0, |s| s.body.len());
                    let e = scan.get_or_insert((0, false));
                    e.0 = e.0.max(i as usize + 1);
                    if i as usize + 1 == body {
                        e.1 = true;
                    }
                }
                Act::Consume(_, i, _, _) => c = c.max(i as usize + 1),
                Act::Finish(..) => c_exact = true,
                Act::Deliver(..) | Act::CrashService | Act::CrashConsumer(_) => {}
            }
        }
        if c_exact {
            c = d.consumer.len();
        }
        Pattern {
            messages: n,
            property,
            handler: d.handler[..h].to_vec(),
            scan: scan.map(|(k, exact)| {
                let s = d.scan.as_ref().expect("a run that uses the scan");
                (s.table, s.body[..k].to_vec(), exact)
            }),
            consumer: d.consumer[..c].to_vec(),
            consumer_exact: c_exact,
            on_error: raised.then_some(d.on_error),
        }
    }

    fn covers(&self, d: &Design, n: usize) -> bool {
        n >= self.messages
            && d.handler.starts_with(&self.handler)
            && match &self.scan {
                None => true,
                Some((t, body, exact)) => d.scan.as_ref().is_some_and(|s| {
                    s.table == *t
                        && if *exact {
                            s.body == *body
                        } else {
                            s.body.starts_with(body)
                        }
                }),
            }
            && if self.consumer_exact {
                d.consumer == self.consumer
            } else {
                d.consumer.starts_with(&self.consumer)
            }
            && self.on_error.is_none_or(|e| d.on_error == e)
    }
}

/// Model checks `d` against `cfg.props`; with `stop`, stops at the first failure.
pub fn check(d: &Design, cfg: &Config, stop: bool) -> CheckReport {
    check_with_pattern(d, cfg, stop).0
}

fn check_with_pattern(d: &Design, cfg: &Config, stop: bool) -> (CheckReport, Option<Pattern>) {
    let md = Model::of(cfg);
    let n = md.n;
    let safe: Vec<Prop> = cfg.props.iter().copied().filter(|&p| safety(p)).collect();
    if stop && !safe.is_empty() {
        let (g, bad) = explore_until(d, &md, &|s| safe.iter().any(|&p| violates(p, s, n)));
        if let Some(i) = bad {
            let p = *safe
                .iter()
                .find(|&&p| violates(p, &g.states[i as usize], n))
                .expect("the state that stopped the exploration");
            let acts = g.acts_to(i);
            let report = CheckReport {
                design: d.code(),
                size: d.size(),
                states: g.states.len(),
                transitions: g.transitions(),
                bound_reached: g.states.iter().any(|s| s.qlen as usize >= QL),
                verdicts: vec![Verdict::fails(p, d, &acts, &[])],
            };
            return (report, Some(Pattern::from_run(d, n, p, &acts)));
        }
    }
    let g = explore(d, &md);
    let mut verdicts = Vec::new();
    let mut en: Option<Vec<u16>> = None;
    for &p in &cfg.props {
        let v = if safety(p) {
            match g.states.iter().position(|s| violates(p, s, n)) {
                None => Verdict::holds(p),
                Some(i) => Verdict::fails(p, d, &g.acts_to(i as u32), &[]),
            }
        } else {
            let en = en.get_or_insert_with(|| enabled(&g));
            let reads_business = d.scan.as_ref().is_some_and(|s| s.table == Table::Business);
            let pendings: Vec<Vec<bool>> = if p == Prop::RowsSettle && md.updates {
                vec![
                    g.states
                        .iter()
                        .map(|s| reads_business && s.bver > 0 && !s.bmark[0] && !s.bgone)
                        .collect(),
                ]
            } else if p == Prop::RowsSettle {
                (0..n)
                    .map(|r| {
                        g.states
                            .iter()
                            .map(|s| reads_business && s.biz[r] && !s.bmark[r])
                            .collect()
                    })
                    .collect()
            } else if matches!(p, Prop::NoLoss | Prop::EveryChange) {
                (0..n)
                    .map(|r| {
                        g.states
                            .iter()
                            .map(|s| s.biz[r] && !handled(s, &md, r))
                            .collect()
                    })
                    .collect()
            } else if p == Prop::Converges {
                vec![
                    g.states
                        .iter()
                        .map(|s| s.bver > 0 && s.cval != s.bseq[s.bver as usize - 1])
                        .collect(),
                ]
            } else {
                // Each delivered message until acknowledged, each O row until marked.
                (0..n)
                    .map(|m| g.states.iter().map(|s| s.dun[m]).collect())
                    .chain((0..n).map(|r| g.states.iter().map(|s| s.rec[r] == 1).collect()))
                    .collect()
            };
            match pendings.iter().find_map(|pend| fair_stuck(&g, en, pend)) {
                None => Verdict::holds(p),
                Some(Stuck::Dead(s)) => Verdict::fails(p, d, &g.acts_to(s), &[]),
                Some(Stuck::Cycle(comp)) => {
                    let s = *comp.iter().min().expect("non-empty");
                    let set: HashSet<u32> = comp.into_iter().collect();
                    Verdict::fails(p, d, &g.acts_to(s), &g.cycle(s, &set))
                }
            }
        };
        let failed = !v.holds;
        verdicts.push(v);
        if failed && stop {
            break;
        }
    }
    let report = CheckReport {
        design: d.code(),
        size: d.size(),
        states: g.states.len(),
        transitions: g.transitions(),
        bound_reached: g.states.iter().any(|s| s.qlen as usize >= QL),
        verdicts,
    };
    (report, None)
}

// ---------------------------------------------------------------------------
// Recognition, after the search

#[derive(Clone, Debug, Serialize)]
pub struct Recognition {
    pub producer: String,
    pub consumer: String,
    /// Known patterns this design is an instance of.
    pub names: Vec<String>,
}

pub fn recognize(d: &Design, keyed_effect: bool) -> Recognition {
    let mut names = Vec::new();
    let pos = |f: &dyn Fn(&HOp) -> bool| d.handler.iter().position(f);
    let commit = pos(&|o| matches!(o, HOp::Tx(m) if m & BIZ != 0)).expect("one business write");
    let record = pos(&|o| matches!(o, HOp::Tx(m) if m & REC != 0));
    let send = pos(&|o| *o == HOp::Send);
    let inline = match send {
        None => String::new(),
        Some(i) if i < commit => "; the handler also sends before its commit".into(),
        Some(_) => "; the handler also sends after its commit".into(),
    };
    let body = |s: &Scan| match s.body.as_slice() {
        [SOp::Send, SOp::Mark] => "sends, then marks",
        [SOp::Mark, SOp::Send] => "marks, then sends",
        [SOp::Send] => "sends and never marks: resends forever",
        _ => "marks and never sends",
    };
    let producer =
        match &d.scan {
            Some(s) if s.table == Table::Record => {
                let base = match record {
                    None => "a scan of O rows that are never written".to_string(),
                    Some(i) if i == commit => {
                        let base = if send.is_some() {
                            "outbox with an inline first send"
                        } else {
                            "transactional outbox"
                        };
                        match s.body.as_slice() {
                            [SOp::Send, SOp::Mark] => names.push(base.to_string()),
                            [SOp::Send] => names.push(format!("{base}, never marking")),
                            [SOp::Mark, SOp::Send] => names.push(format!("{base}, marking first")),
                            _ => {}
                        }
                        "the O row commits with the business write; a scan of O rows".to_string()
                    }
                    Some(i) if i < commit => {
                        "the O row commits before the business write; a scan of O rows".to_string()
                    }
                    Some(_) => {
                        "the O row commits after the business write; a scan of O rows".to_string()
                    }
                };
                format!("{base} {}{inline}", body(s))
            }
            Some(s) => {
                match s.body.as_slice() {
                    [SOp::Send, SOp::Mark] => {
                        names.push("polling publisher on the business rows".to_string())
                    }
                    [SOp::Send] => names
                        .push("polling publisher on the business rows, never marking".to_string()),
                    [SOp::Mark, SOp::Send] => names
                        .push("polling publisher on the business rows, marking first".to_string()),
                    _ => {}
                }
                format!("a scan of the business rows themselves {}{inline}", body(s))
            }
            None => match send {
                None => "nothing ever sends".to_string(),
                Some(i) if i < commit => {
                    names.push("send before commit".to_string());
                    "the handler sends before its commit".to_string()
                }
                Some(_) => {
                    names.push("send after commit".to_string());
                    "the handler sends after its commit".to_string()
                }
            },
        };

    let cpos = |f: &dyn Fn(&COp) -> bool| d.consumer.iter().position(f);
    let effect = cpos(&|o| matches!(o, COp::Tx(m) if m & EFF != 0)).expect("one effect");
    let id = cpos(&|o| matches!(o, COp::Tx(m) if m & SEEN != 0));
    let check = cpos(&|o| *o == COp::Check);
    let ack = cpos(&|o| *o == COp::Ack);
    let unique = cpos(&|o| matches!(o, COp::Tx(m) if m & UNIQ != 0));
    let qualify = |base: &str| match ack {
        Some(a) if a > effect => base.to_string(),
        Some(_) => format!("{base}, acking first"),
        None => format!("{base}, never acking"),
    };
    let dedup = match (check, id) {
        (_, Some(i)) if unique == Some(i) && i == effect => {
            names.push(qualify(
                "idempotent consumer (inbox) with a unique constraint",
            ));
            if check.is_some_and(|c| c < effect) {
                "checks the id, then records it under a unique constraint with the effect"
                    .to_string()
            } else {
                "records the id under a unique constraint with the effect: a duplicate aborts"
                    .to_string()
            }
        }
        (_, Some(i)) if unique == Some(i) && i < effect => {
            "records the id under a unique constraint, in its own transaction before the effect"
                .to_string()
        }
        (_, Some(_)) if unique.is_some() => {
            "records the id under a unique constraint, after the effect".to_string()
        }
        (None, None) if keyed_effect => {
            names.push(qualify(
                "idempotent write (the effect is keyed by the message)",
            ));
            "applies every delivery; the effect is keyed by the message".to_string()
        }
        (Some(c), Some(i)) if c < effect && i == effect => {
            names.push(qualify("idempotent consumer (inbox)"));
            "checks the id, then records it with the effect in one transaction".to_string()
        }
        (Some(c), Some(i)) if c < effect && i < effect => {
            "checks the id, records it in its own transaction before the effect".to_string()
        }
        (Some(c), Some(_)) if c < effect => {
            "checks the id, records it in its own transaction after the effect".to_string()
        }
        (Some(_), Some(_)) => "checks the id only after the effect".to_string(),
        (Some(_), None) => "checks an id it never records".to_string(),
        (None, Some(_)) => "records the id but never checks it".to_string(),
        (None, None) => "applies every delivery".to_string(),
    };
    let acks = match ack {
        None => "never acknowledges: relies on endless redelivery".to_string(),
        Some(a) if a < effect => "acknowledges before the effect".to_string(),
        Some(_) => "acknowledges after the effect".to_string(),
    };
    let versioned = matches!(d.consumer[effect], COp::Tx(m) if m & VER != 0);
    let dedup = if versioned {
        names.push("versioned write (an older value never overwrites a newer one)".to_string());
        format!("{dedup}; writes the value only if its version is newer")
    } else {
        dedup
    };
    let acks = match d.on_error {
        Some(OnError::Never) => format!("{acks}; on a failed transaction, no ack"),
        Some(OnError::Always) => format!("{acks}; on a failed transaction, acks"),
        Some(OnError::OnUnique) => {
            names.push("ack on a duplicate key only".to_string());
            format!("{acks}; acks on a unique violation, not on any other failure")
        }
        None => acks,
    };
    Recognition {
        producer,
        consumer: format!("{dedup}; {acks}"),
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
    /// The first property the smaller design breaks, and how.
    pub breaks: Prop,
    pub trace: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cycle: Vec<String>,
    pub steps: Vec<Event>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub loop_steps: Vec<Event>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Solution {
    pub design: String,
    pub size: usize,
    pub states: usize,
    pub transitions: usize,
    pub recognition: Recognition,
    /// Why each operation is there: the counterexample once it is removed.
    pub needs: Vec<Need>,
    /// With an ordered broker: some run filled the queue (the result holds for a broker
    /// of that size).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub bound_reached: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct SearchReport {
    pub messages: usize,
    pub business_row: bool,
    /// The variants on, as text (", two changes to one business row", ...).
    pub variants: String,
    pub properties: Vec<Prop>,
    /// Every design of the sketch.
    pub space: usize,
    /// Whether the search was counterexample-guided.
    pub guided: bool,
    /// Designs not skipped: decided by a stored counterexample, by the one-message
    /// model, or by a full check.
    pub checked: usize,
    /// Of these: rejected because they replay a stored safety counterexample.
    pub pruned: usize,
    /// Of these: rejected by a safety counterexample in the one-message model.
    pub rejected_on_one_message: usize,
    /// Of these: checked in the full model.
    pub full_checks: usize,
    /// Safety counterexamples stored.
    pub patterns: usize,
    /// Designs skipped because they contain a smaller valid one.
    pub skipped: usize,
    /// States and transitions explored over every check.
    pub states: u64,
    pub transitions: u64,
    pub elapsed_ms: u128,
    pub by_size: Vec<SizeRow>,
    pub solutions: Vec<Solution>,
    /// A baseline search (fewer properties, or without a variant), described.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub baseline: String,
    /// Its minimal designs that are not minimal here, and why.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fallen: Vec<Fallen>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Fallen {
    pub design: String,
    /// The property it breaks here; `None` when it still holds them all.
    pub breaks: Option<Prop>,
    /// When it still holds them: the smaller solution it contains.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contains: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub trace: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cycle: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Event>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub loop_steps: Vec<Event>,
}

/// Every strict sub-design of `d`.
fn sub_designs(d: &Design) -> HashSet<Design> {
    let mut seen = HashSet::new();
    let mut stack = vec![d.clone()];
    while let Some(x) = stack.pop() {
        for (_, y) in deletions(&x) {
            if seen.insert(y.clone()) {
                stack.push(y);
            }
        }
    }
    seen
}

/// Searches under `baseline` too, and says why each of its minimal designs is not a
/// minimal design under `cfg`: the property it breaks, or the smaller solution it
/// contains.
pub fn compare_with(r: &mut SearchReport, cfg: &Config, baseline: &Config, what: &str) {
    let base = search(baseline);
    r.baseline = what.to_string();
    let all = space_for(cfg);
    for s in base.solutions {
        if r.solutions.iter().any(|x| x.design == s.design) {
            continue;
        }
        let d = all
            .iter()
            .find(|d| d.code() == s.design)
            .expect("a design of the sketch");
        let c = check(d, cfg, true);
        let fallen = match c.first_failure() {
            Some(f) => Fallen {
                design: s.design,
                breaks: Some(f.property),
                contains: None,
                trace: f.trace.clone(),
                cycle: f.cycle.clone(),
                steps: f.steps.clone(),
                loop_steps: f.loop_steps.clone(),
            },
            None => {
                let subs = sub_designs(d);
                let smaller = r
                    .solutions
                    .iter()
                    .find(|x| subs.iter().any(|y| y.code() == x.design))
                    .map(|x| x.design.clone());
                Fallen {
                    design: s.design,
                    breaks: None,
                    contains: smaller,
                    trace: vec![],
                    cycle: vec![],
                    steps: vec![],
                    loop_steps: vec![],
                }
            }
        };
        r.fallen.push(fallen);
    }
}

enum Decided {
    Pruned,
    OneMessage,
    Full(CheckReport),
}

struct Step {
    decided: Decided,
    states: u64,
    transitions: u64,
}

fn evaluate(d: &Design, cfg: &Config, patterns: &std::sync::RwLock<Vec<Pattern>>) -> Step {
    let n = cfg.messages;
    let keep = |p: Option<Pattern>| {
        if let Some(p) = p {
            let mut w = patterns.write().expect("patterns");
            if !w.contains(&p) {
                w.push(p);
            }
        }
    };
    let (mut states, mut transitions) = (0u64, 0u64);
    if cfg.guided {
        if patterns
            .read()
            .expect("patterns")
            .iter()
            .any(|p| p.covers(d, n))
        {
            return Step {
                decided: Decided::Pruned,
                states,
                transitions,
            };
        }
        if n > 1 {
            let one = Config {
                messages: 1,
                ..cfg.clone()
            };
            let (r, p) = check_with_pattern(d, &one, true);
            states += r.states as u64;
            transitions += r.transitions as u64;
            if p.is_some() {
                keep(p);
                return Step {
                    decided: Decided::OneMessage,
                    states,
                    transitions,
                };
            }
        }
    }
    let (r, p) = check_with_pattern(d, cfg, true);
    states += r.states as u64;
    transitions += r.transitions as u64;
    if cfg.guided {
        keep(p);
    }
    Step {
        decided: Decided::Full(r),
        states,
        transitions,
    }
}

/// Every minimal design that satisfies `cfg.props`, smallest first.
pub fn search(cfg: &Config) -> SearchReport {
    let start = Instant::now();
    let mut all = space_for(cfg);
    all.sort_by_key(|d| (d.size(), d.clone()));
    let total = all.len();
    let mut dominated: HashSet<Design> = HashSet::new();
    let mut by_size = Vec::new();
    let (mut checked, mut skipped, mut states, mut transitions) = (0, 0, 0u64, 0u64);
    let (mut pruned, mut one, mut full) = (0, 0, 0);
    let patterns: std::sync::RwLock<Vec<Pattern>> = std::sync::RwLock::new(Vec::new());
    let mut found: Vec<(Design, CheckReport)> = Vec::new();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let mut i = 0;
    while i < all.len() {
        let size = all[i].size();
        let j = i + all[i..].iter().take_while(|d| d.size() == size).count();
        let bucket = &all[i..j];
        let (todo, skip): (Vec<&Design>, Vec<&Design>) = bucket.iter().partition(|d| {
            !deletions(d)
                .iter()
                .any(|(_, smaller)| dominated.contains(smaller))
        });
        // Each thread takes the next design: the checks differ in cost by orders of
        // magnitude, so fixed shares leave threads idle.
        let next = std::sync::atomic::AtomicUsize::new(0);
        let mut results: Vec<(usize, &Design, Step)> = std::thread::scope(|sc| {
            let handles: Vec<_> = (0..threads)
                .map(|_| {
                    let (patterns, next, todo) = (&patterns, &next, &todo);
                    sc.spawn(move || {
                        let mut out = Vec::new();
                        loop {
                            let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&d) = todo.get(k) else { break };
                            out.push((k, d, evaluate(d, cfg, patterns)));
                        }
                        out
                    })
                })
                .collect();
            handles
                .into_iter()
                .flat_map(|h| h.join().expect("checker thread"))
                .collect()
        });
        results.sort_by_key(|(k, _, _)| *k);
        if std::env::var_os("KEEL_SKETCH_PROGRESS").is_some() {
            eprintln!(
                "size {size}: {} designs, {} checked, {:.1} s",
                bucket.len(),
                todo.len(),
                start.elapsed().as_secs_f64()
            );
        }
        let mut valid = 0;
        for (_, d, step) in results {
            states += step.states;
            transitions += step.transitions;
            match step.decided {
                Decided::Pruned => pruned += 1,
                Decided::OneMessage => one += 1,
                Decided::Full(r) => {
                    full += 1;
                    if r.valid() {
                        valid += 1;
                        dominated.insert(d.clone());
                        found.push((d.clone(), r));
                    }
                }
            }
        }
        for d in &skip {
            dominated.insert((*d).clone());
        }
        checked += todo.len();
        skipped += skip.len();
        by_size.push(SizeRow {
            size,
            designs: bucket.len(),
            checked: todo.len(),
            skipped: skip.len(),
            valid,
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
            recognition: recognize(&d, cfg.keyed_effect),
            bound_reached: r.bound_reached,
            needs: deletions(&d)
                .into_iter()
                .map(|(without, smaller)| {
                    let c = check(&smaller, cfg, true);
                    let f = c
                        .first_failure()
                        .expect("a solution is minimal: removing any operation breaks it");
                    Need {
                        without,
                        design: smaller.code(),
                        breaks: f.property,
                        trace: f.trace.clone(),
                        cycle: f.cycle.clone(),
                        steps: f.steps.clone(),
                        loop_steps: f.loop_steps.clone(),
                    }
                })
                .collect(),
        })
        .collect();
    let mut variants = String::new();
    if cfg.updates {
        variants.push_str(if cfg.deletes {
            ", two changes to one business row (the second deletes it)"
        } else {
            ", two changes to one business row"
        });
    }
    if cfg.consumers > 1 {
        variants.push_str(", two concurrent consumers (unique constraint available)");
    }
    if cfg.keyed_effect {
        variants.push_str(", effect keyed by the message");
    }
    if cfg.db_errors {
        variants.push_str(", one transient database error, the consumer's error handler a hole");
    }
    if cfg.state_effect {
        variants.push_str(if cfg.versioned {
            ", the effect sets a value (versioned write available)"
        } else {
            ", the effect sets a value"
        });
    }
    if cfg.fix_producer {
        variants.push_str(", producer fixed to tx(B+O) and scan(O){send; mark}");
    }
    match cfg.requeue {
        Requeue::Any => {}
        Requeue::Head => variants
            .push_str(", FIFO broker taking messages back at the head, scan in commit order"),
        Requeue::Tail => variants
            .push_str(", FIFO broker taking messages back at the tail, scan in commit order"),
    }
    SearchReport {
        messages: cfg.messages,
        business_row: cfg.business_row || cfg.updates,
        variants,
        properties: cfg.props.clone(),
        space: total,
        guided: cfg.guided,
        checked,
        pruned,
        rejected_on_one_message: one,
        full_checks: full,
        patterns: patterns.read().expect("patterns").len(),
        skipped,
        states,
        transitions,
        elapsed_ms,
        by_size,
        solutions,
        baseline: String::new(),
        fallen: Vec::new(),
    }
}

pub fn render_text(r: &SearchReport) -> String {
    use std::fmt::Write;
    let mut o = String::new();
    let props: Vec<&str> = r.properties.iter().map(|p| p.code()).collect();
    let _ = writeln!(
        o,
        "Sketch search: {} message(s), business row {}{}, properties: {}",
        r.messages,
        if r.business_row {
            "scannable"
        } else {
            "not scannable"
        },
        r.variants,
        props.join(", ")
    );
    let _ = writeln!(
        o,
        "Space: {} designs; skipped {} (contain a smaller valid design); decided {}: {} states, {} transitions; {} ms",
        r.space, r.skipped, r.checked, r.states, r.transitions, r.elapsed_ms
    );
    if r.guided {
        let _ = writeln!(
            o,
            "Counterexample-guided: {} replayed a stored counterexample ({} stored), {} failed on one message, {} checked in the full model",
            r.pruned, r.patterns, r.rejected_on_one_message, r.full_checks
        );
    } else {
        let _ = writeln!(o, "Exhaustive: every design checked in the full model");
    }
    let _ = writeln!(o, "\nsize  designs  checked  skipped  valid");
    for s in &r.by_size {
        let _ = writeln!(
            o,
            "{:>4}  {:>7}  {:>7}  {:>7}  {:>5}",
            s.size, s.designs, s.checked, s.skipped, s.valid
        );
    }
    if !r.baseline.is_empty() {
        let _ = writeln!(
            o,
            "\nMinimal {}, and not minimal here: {}",
            r.baseline,
            r.fallen.len()
        );
        for f in &r.fallen {
            let Some(b) = f.breaks else {
                let _ = writeln!(
                    o,
                    "\n  {}\n    still valid, but contains the smaller solution {}",
                    f.design,
                    f.contains.as_deref().unwrap_or("(none found)")
                );
                continue;
            };
            let _ = writeln!(o, "\n  {}\n    breaks {}", f.design, b.code());
            for t in &f.trace {
                let _ = writeln!(o, "        {t}");
            }
            if !f.cycle.is_empty() {
                let _ = writeln!(o, "        then forever:");
                for t in &f.cycle {
                    let _ = writeln!(o, "          {t}");
                }
            } else if !safety(b) {
                let _ = writeln!(o, "        then nothing more can happen");
            }
        }
    }
    let _ = writeln!(o, "\n{} minimal solution(s):", r.solutions.len());
    for (k, s) in r.solutions.iter().enumerate() {
        let _ = writeln!(o, "\n[{}] size {}: {}", k + 1, s.size, s.design);
        let _ = writeln!(
            o,
            "    verified: {} ({} states, {} transitions)",
            props.join(", "),
            s.states,
            s.transitions
        );
        if s.bound_reached {
            let _ = writeln!(
                o,
                "    (some run filled the broker's {QL} places: verified for that size)"
            );
        }
        let _ = writeln!(o, "    producer: {}", s.recognition.producer);
        let _ = writeln!(o, "    consumer: {}", s.recognition.consumer);
        if !s.recognition.names.is_empty() {
            let _ = writeln!(o, "    recognized: {}", s.recognition.names.join(" + "));
        } else {
            let _ = writeln!(o, "    recognized: no known pattern");
        }
        for n in &s.needs {
            let _ = writeln!(o, "    without {}: breaks {}", n.without, n.breaks.code());
            for t in &n.trace {
                let _ = writeln!(o, "        {t}");
            }
            if !n.cycle.is_empty() {
                let _ = writeln!(o, "        then forever:");
                for t in &n.cycle {
                    let _ = writeln!(o, "          {t}");
                }
            } else if !safety(n.breaks) {
                let _ = writeln!(o, "        then nothing more can happen");
            }
        }
    }
    o
}

// ---------------------------------------------------------------------------
// Mermaid

const PARTICIPANTS: [(&str, &str); 7] = [
    ("R1", "request 1"),
    ("R2", "request 2"),
    ("DB", "database"),
    ("Scan", "scan"),
    ("Broker", "broker"),
    ("C1", "consumer"),
    ("C2", "second consumer"),
];

/// Mermaid escapes for a message: `;` and `#` would end or break the line.
fn mermaid_text(t: &str) -> String {
    t.replace('#', "#35;").replace(';', "#59;")
}

fn span(ids: &[&str]) -> String {
    match ids {
        [] => "DB".to_string(),
        [one] => one.to_string(),
        [first, .., last] => format!("{first},{last}"),
    }
}

/// A counterexample to `broken` as a Mermaid sequence diagram: faults in red, the cycle
/// a fair run can repeat forever in a `loop`, and a closing note.
pub fn mermaid(steps: &[Event], loop_steps: &[Event], broken: Prop) -> String {
    use std::fmt::Write;
    let all: Vec<&Event> = steps.iter().chain(loop_steps).collect();
    let acts = |id: &str| {
        all.iter()
            .any(|e| e.from == id || e.to.as_deref() == Some(id))
    };
    let crash = all.iter().any(|e| e.from == "Service");
    let used: Vec<&str> = PARTICIPANTS
        .iter()
        .map(|(id, _)| *id)
        .filter(|id| acts(id) || (crash && *id == "R1"))
        .collect();
    let service: Vec<&str> = used
        .iter()
        .copied()
        .filter(|id| matches!(*id, "R1" | "R2" | "Scan"))
        .collect();
    let mut o = String::from("sequenceDiagram\n");
    for (id, label) in PARTICIPANTS {
        if used.contains(&id) {
            let _ = writeln!(o, "    participant {id} as {label}");
        }
    }
    let line = |o: &mut String, e: &Event, indent: &str| {
        let text = mermaid_text(&e.text);
        let body = match &e.to {
            Some(t) if e.fault => format!("{}-x{t}: {text}", e.from),
            Some(t) => format!("{}->>{t}: {text}", e.from),
            None if e.from == "Service" => format!("Note over {}: {text}", span(&service)),
            None => format!("Note over {}: {text}", e.from),
        };
        if e.fault {
            let _ = writeln!(o, "{indent}rect rgb(255, 221, 221)");
            let _ = writeln!(o, "{indent}    {body}");
            let _ = writeln!(o, "{indent}end");
        } else {
            let _ = writeln!(o, "{indent}{body}");
        }
    };
    for e in steps {
        line(&mut o, e, "    ");
    }
    let all_of = span(&used);
    if !loop_steps.is_empty() {
        let _ = writeln!(o, "    loop forever: {} never holds", broken.code());
        for e in loop_steps {
            line(&mut o, e, "        ");
        }
        let _ = writeln!(o, "    end");
    } else if safety(broken) {
        let _ = writeln!(
            o,
            "    Note over {all_of}: {} is broken here",
            broken.code()
        );
    } else {
        let _ = writeln!(
            o,
            "    Note over {all_of}: nothing more can happen, and {} never holds",
            broken.code()
        );
    }
    o
}

/// The search's counterexamples as Markdown with Mermaid sequence diagrams: each design
/// that fell, then each solution's "without …" lines.
pub fn render_mermaid(r: &SearchReport) -> String {
    use std::fmt::Write;
    let mut o = String::new();
    let props: Vec<&str> = r.properties.iter().map(|p| p.code()).collect();
    let _ = writeln!(
        o,
        "# Sketch counterexamples\n\n{} message(s){}; properties: {}.",
        r.messages,
        r.variants,
        props.join(", ")
    );
    let block = |o: &mut String, steps: &[Event], loop_steps: &[Event], p: Prop| {
        let _ = writeln!(o, "\n```mermaid\n{}```", mermaid(steps, loop_steps, p));
    };
    if r.fallen.iter().any(|f| f.breaks.is_some()) {
        let _ = writeln!(o, "\n## Minimal {}, and not minimal here", r.baseline);
        for f in &r.fallen {
            if let Some(p) = f.breaks {
                let _ = writeln!(o, "\n### `{}` breaks {}", f.design, p.code());
                block(&mut o, &f.steps, &f.loop_steps, p);
            }
        }
    }
    for (k, s) in r.solutions.iter().enumerate() {
        let _ = writeln!(o, "\n## [{}] size {}: `{}`", k + 1, s.size, s.design);
        for n in &s.needs {
            let _ = writeln!(o, "\n### Without {}: breaks {}", n.without, n.breaks.code());
            block(&mut o, &n.steps, &n.loop_steps, n.breaks);
        }
    }
    o
}
