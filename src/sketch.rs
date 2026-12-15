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
            format!("tx({}{bang})", writes(m & 3, "E", "I"))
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
        h + s + c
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
        format!(
            "handler: {} | scan: {} | consumer: {}",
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
}

impl Model {
    fn of(cfg: &Config) -> Model {
        Model {
            n: cfg.messages,
            consumers: cfg.consumers,
            updates: cfg.updates,
            deletes: cfg.deletes,
            keyed: cfg.keyed_effect,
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
        consumers(cfg.consumers > 1),
    );
    let mut out = Vec::with_capacity(hs.len() * ss.len() * cs.len());
    for h in &hs {
        for s in &ss {
            for c in &cs {
                out.push(Design {
                    handler: h.clone(),
                    scan: s.clone(),
                    consumer: c.clone(),
                });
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
    for (i, &o) in d.consumer.iter().enumerate() {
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
    /// 3 tx skipped, 4 the unique constraint aborts the transaction.
    Consume(u8, u8, u8, u8),
    Finish(u8, u8, bool),
    CrashService,
    CrashConsumer(u8),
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
            Act::Consume(_, _, _, 1) => None,
            Act::Consume(c, ..) | Act::Finish(c, ..) => Some(7 + c),
            Act::CrashService | Act::CrashConsumer(_) => None,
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

/// The messages the scan can pick: one per unmarked row; with `updates`, the last
/// change of the shared business row while it is unmarked.
fn picks(t: Table, s: &St, m: &Model) -> Vec<u8> {
    match t {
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
    }
}

fn successors(d: &Design, md: &Model, s: &St, out: &mut Vec<(Act, St)>) {
    let n = md.n;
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
                }
            }
            HOp::Send => t.q[r] = inc(t.q[r]),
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
            match sc.body[i] {
                SOp::Send => t.q[r] = inc(t.q[r]),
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
            if i + 1 == sc.body.len() {
                t.lrow = NONE;
                t.lpc = 0;
            } else {
                t.lpc += 1;
            }
            out.push((Act::ScanStep(i as u8, r as u8, shared), t));
        }
    }

    if s.crash > 0 && ((0..n).any(|r| s.h[r] < DONE) || s.lrow != NONE) {
        let mut t = s.clone();
        t.crash -= 1;
        for r in 0..n {
            if t.h[r] < DONE {
                t.h[r] = DEAD;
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
        for m in 0..md.n {
            if s.q[m] == 0 {
                continue;
            }
            let mut t = s.clone();
            t.cmsg[c] = m as u8;
            t.cpc[c] = 0;
            t.cskip[c] = false;
            t.cacked[c] = false;
            t.dun[m] = true;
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
                    t.cskip[c] = true;
                    note = 4;
                } else {
                    if w & EFF != 0 {
                        t.eff[m] = if md.keyed { 1 } else { (t.eff[m] + 1).min(2) };
                    }
                    if w & SEEN != 0 {
                        t.seen[m] = true;
                    }
                }
            }
            COp::Ack => {
                if t.eff[m] == 0 {
                    t.bad_ack = true;
                }
                t.cacked[c] = true;
                if s.lost > 0 {
                    let mut l = t.clone();
                    l.lost -= 1;
                    l.q[m] = inc(l.q[m]);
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
            t.q[m] = inc(t.q[m]);
        }
        reset(&mut t);
        out.push((Act::Finish(cu, m as u8, redeliver), t));
    }
    if s.crash > 0 {
        let mut t = s.clone();
        t.crash -= 1;
        if !s.cacked[c] {
            t.q[m] = inc(t.q[m]);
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

    fn trace_to(&self, d: &Design, mut i: u32) -> Vec<String> {
        let mut out = Vec::new();
        while let Some((p, a)) = self.parent[i as usize] {
            out.push(a.describe(d));
            i = p;
        }
        out.reverse();
        out
    }

    /// A way back from `s` to itself inside `comp` that takes every fairness class
    /// the component takes inside, so that repeating it is a fair run.
    fn cycle(&self, d: &Design, s: u32, comp: &HashSet<u32>) -> Vec<String> {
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
        path.into_iter().map(|a| a.describe(d)).collect()
    }
}

fn explore(d: &Design, md: &Model) -> Graph {
    explore_until(d, md, &|_| false).0
}

/// Breadth-first exploration that stops at the first state where `stop` holds, and
/// returns its index: the shortest run to it is then in `parent`.
fn explore_until(d: &Design, md: &Model, stop: &dyn Fn(&St) -> bool) -> (Graph, Option<u32>) {
    let init = St::initial(md.n);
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
        Prop::NoLoss | Prop::Quiescence | Prop::RowsSettle | Prop::EveryChange => false,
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
}

impl Pattern {
    fn from_run(d: &Design, n: usize, property: Prop, acts: &[Act]) -> Pattern {
        let (mut h, mut c, mut c_exact) = (0usize, 0usize, false);
        let mut scan: Option<(usize, bool)> = None;
        for a in acts {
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
                verdicts: vec![Verdict {
                    property: p,
                    holds: false,
                    trace: acts.iter().map(|a| a.describe(d)).collect(),
                    cycle: vec![],
                }],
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
                None => Verdict {
                    property: p,
                    holds: true,
                    trace: vec![],
                    cycle: vec![],
                },
                Some(i) => Verdict {
                    property: p,
                    holds: false,
                    trace: g.trace_to(d, i as u32),
                    cycle: vec![],
                },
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
                    .map(|r| g.states.iter().map(|s| s.biz[r] && s.eff[r] == 0).collect())
                    .collect()
            } else {
                // Each delivered message until acknowledged, each O row until marked.
                (0..n)
                    .map(|m| g.states.iter().map(|s| s.dun[m]).collect())
                    .chain((0..n).map(|r| g.states.iter().map(|s| s.rec[r] == 1).collect()))
                    .collect()
            };
            match pendings.iter().find_map(|pend| fair_stuck(&g, en, pend)) {
                None => Verdict {
                    property: p,
                    holds: true,
                    trace: vec![],
                    cycle: vec![],
                },
                Some(Stuck::Dead(s)) => Verdict {
                    property: p,
                    holds: false,
                    trace: g.trace_to(d, s),
                    cycle: vec![],
                },
                Some(Stuck::Cycle(comp)) => {
                    let s = *comp.iter().min().expect("non-empty");
                    let set: HashSet<u32> = comp.into_iter().collect();
                    Verdict {
                        property: p,
                        holds: false,
                        trace: g.trace_to(d, s),
                        cycle: g.cycle(d, s, &set),
                    }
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
        let chunk = todo.len().div_ceil(threads).max(1);
        let results: Vec<(&Design, Step)> = std::thread::scope(|sc| {
            let handles: Vec<_> = todo
                .chunks(chunk)
                .map(|part| {
                    let patterns = &patterns;
                    sc.spawn(move || {
                        part.iter()
                            .map(|&d| (d, evaluate(d, cfg, patterns)))
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            handles
                .into_iter()
                .flat_map(|h| h.join().expect("checker thread"))
                .collect()
        });
        let mut valid = 0;
        for (d, step) in results {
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
