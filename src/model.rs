//! Transition semantics of the primitives over an abstract state (P = (S, s0, T, A)).
//!
//! Durable and volatile state are kept apart: CRASH clears volatile state only.
//! Counters (published copies, consumed copies, business effects) saturate at 2,
//! which keeps the state space finite; 2 reads as "more than once".
//!
//! Fairness labelling: progress transitions are `fair` (if one is enabled again and again,
//! it eventually happens). Crashes, client retries, rollbacks, broker unavailability and
//! lost ACKs are `unfair`: they may happen, but the model never relies on them. The weaker
//! variants of the primitives (a commit that swallows errors, a relay that gives up or
//! does not wait for confirmation, a consumer that acknowledges failures) lose work only
//! through those same failures.
//!
//! Every exclusion a primitive makes is a named hypothesis (`hypotheses.rs`). Without
//! it the model takes the worst case: a replayed commit commits again, a commit or a send
//! can succeed while the handler sees a failure, a relay can mark a row it did not send,
//! a weaker relay can lose a row without an outage, a consumer can drop a failed
//! delivery, dedup records and append windows can lapse, a record that fails at every
//! read can stop the whole pass of a batched component, one that fails at every
//! processing can hold the records the pass reaches after it, and a message can get the id
//! of another operation's outbox row or dedup record.

use crate::exceptions::Behavior;
use crate::hypotheses::{Component, Hypothesis as H};
use crate::protocol::{Dedup, Protocol, Step, Worker};
use crate::spec::{Authority, Problem};

pub const SATURATION: u8 = 2;

fn inc(x: u8) -> u8 {
    (x + 1).min(SATURATION)
}

pub fn op_name(e: usize) -> String {
    format!("op{}", e + 1)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Row {
    #[default]
    Absent,
    Pending,
    Sent,
    /// A relay that gives up marked the row failed: the row still holds the event, but
    /// nothing sends it again.
    Failed,
    /// The row aged out of the read of a relay that skips aged rows (`skips_aged`): the
    /// row still holds the event and the relay never reads it again, but the handler's own
    /// DISPATCH, which reads its row by id, still sends it.
    Aged,
}

impl Row {
    /// A row the handler's DISPATCH sends: a pending one, or one only the relay's read
    /// leaves out because it aged.
    pub fn dispatchable(self) -> bool {
        matches!(self, Row::Pending | Row::Aged)
    }
}

/// Durable facts for one operation identity e. A, D and P are historical (never revoked).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Durable {
    /// A(e): authoritative decision committed.
    pub authorized: bool,
    /// Definitive rejection (ABORT) recorded durably.
    pub aborted: bool,
    /// The local transaction for this operation id committed (idempotency key).
    pub db_txn: bool,
    /// D(e): database business effect committed.
    pub db_effect: bool,
    pub outbox: Row,
    /// Invisible staged event present in the broker.
    pub staged: bool,
    /// Authoritative log entry retained in the broker.
    pub log: bool,
    /// Committed change history retained for CDC.
    pub history: bool,
    pub history_ckpt: bool,
    /// Visible copies accepted by the broker; P(e) = published > 0.
    pub published: u8,
    /// Copies acknowledged by the consumer.
    pub consumed: u8,
    /// N(e): consumer business effects.
    pub effects: u8,
    /// Consumer dedup record for this operation id.
    pub dedup: bool,
    /// Entry retained in the independent journal.
    pub journal: bool,
    /// The journal relay confirmed publication of this entry.
    pub journal_ckpt: bool,
    /// Authorization order (1 = first) when per-aggregate ordering is required; 0 when
    /// not authorized or when ordering is not checked (keeps the state space unchanged).
    pub seq: u8,
    /// A copy of this event was published after an event of the same aggregate that was
    /// authorized later had become visible, and the consumer will apply it (no dedup).
    /// Recorded only when per-aggregate ordering is required.
    pub stale_delivery: bool,
    /// Set by `publish` within one transition and cleared before the state is stored.
    pub just_published: bool,
    /// This operation's copy is the last one in its aggregate's log that the consumer
    /// will apply (with a per-key FIFO consumer, the event applied last). Recorded only
    /// when per-aggregate convergence is required.
    pub last_applied: bool,
    /// The append-deduplication window for this operation id has lapsed.
    pub window_lapsed: bool,
    /// A second authoritative record (log or journal entry) of the same decision exists.
    pub dup_entry: bool,
    /// The commit marker a cleaning resolver uses as evidence has been deleted.
    pub marker_deleted: bool,
    /// Times the decision's database transaction committed or its effect was projected;
    /// more than one is a double effect (INV-13).
    pub db_applied: u8,
    /// Cleaning resolver's progress on the staged event: 0 = to check, 1 = published,
    /// 2 = marker deleted, acknowledgement pending.
    pub stage_phase: u8,
    /// Batched components whose pass reaches this operation's record after a record that
    /// fails at every processing (one bit per `Component::ALL` index): it does not advance
    /// there.
    pub behind: u16,
    /// Without `message_ids_unique`: the operation whose outbox row has this operation's id,
    /// plus one (0: none). This operation's commit wrote no row because that row was there,
    /// so a read of its row by id gets the other operation's row.
    pub collided: u8,
}

impl Durable {
    /// One more visible copy accepted by the broker.
    pub fn publish(&mut self) {
        self.published = inc(self.published);
        self.just_published = true;
    }

    pub fn a(&self) -> bool {
        self.authorized
    }
    pub fn d(&self) -> bool {
        self.db_effect
    }
    pub fn p(&self) -> bool {
        self.published > 0
    }
    /// R(e): durable information sufficient to publish the event later. A failed or aged
    /// outbox row still holds it, even though no worker sends it again (LIV-01 reports
    /// that).
    pub fn recoverable_publication(&self) -> bool {
        matches!(self.outbox, Row::Pending | Row::Failed | Row::Aged)
            || self.staged
            || self.history
            || self.log
            || self.journal
    }
    /// Durable information sufficient to materialize the database effect later.
    pub fn recoverable_materialization(&self) -> bool {
        self.log || self.journal
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HandlerStatus {
    #[default]
    Running,
    Completed,
    Rejected,
    Failed,
    Crashed,
}

/// Volatile request-handler state, lost on crash.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Volatile {
    pub pc: u8,
    pub status: HandlerStatus,
    /// Verdict remembered from an unlocked AUTHORIZE read.
    pub read_ok: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct State {
    pub durable: Vec<Durable>,
    pub volatile: Vec<Volatile>,
    pub crashes: u8,
    /// Batched components whose pass is stopped for good by a record that fails at every
    /// pass (one bit per `Component::ALL` index). Durable: the record stays, and a
    /// restarted component reads the same batch.
    pub blocked: u16,
    /// Batched components whose batch holds a record that fails at every processing (one
    /// bit per `Component::ALL` index). The records the pass reaches after it are
    /// `Durable::behind`; the others still advance.
    pub stalled: u16,
    /// Components whose read-failing record (the one in `blocked`) aged out of a relay's
    /// read (`skips_aged`): the stop ended, and no other record stops the pass in this run.
    pub block_aged: u16,
    /// Components whose processing-failing record (the one in `stalled`) aged out of a
    /// relay's read: the stall ended, and no other record stalls the pass in this run.
    pub stall_aged: u16,
}

fn bit(c: Component) -> u16 {
    1 << Component::ALL.iter().position(|&x| x == c).unwrap_or(0)
}

impl State {
    pub fn initial(p: &Problem) -> State {
        let n = p.domain.quantities.len();
        State {
            durable: vec![Durable::default(); n],
            volatile: vec![Volatile::default(); n],
            crashes: 0,
            blocked: 0,
            stalled: 0,
            block_aged: 0,
            stall_aged: 0,
        }
    }

    /// Units authorized on aggregate `key`.
    pub fn authorized_total(&self, p: &Problem, key: u8) -> u16 {
        self.durable
            .iter()
            .zip(&p.domain.quantities)
            .enumerate()
            .filter(|(e, (d, _))| d.authorized && p.domain.key(*e) == key)
            .map(|(_, (_, &q))| q as u16)
            .sum()
    }

    /// Units still available on the aggregate that operation `e` targets.
    pub fn available_for(&self, p: &Problem, e: usize) -> i32 {
        p.domain.stock as i32 - self.authorized_total(p, p.domain.key(e)) as i32
    }

    /// An operation of the same aggregate, authorized before `e`, is not yet visible.
    /// Ordered workers wait on it (head-of-line), unless a relay gave up on its row, or
    /// its row aged out of the relay's read, and the relay moved on.
    pub fn earlier_unpublished(&self, p: &Problem, e: usize) -> bool {
        let se = self.durable[e].seq;
        se > 0
            && self.durable.iter().enumerate().any(|(f, d)| {
                f != e
                    && p.domain.key(f) == p.domain.key(e)
                    && d.seq > 0
                    && d.seq < se
                    && !d.p()
                    && !matches!(d.outbox, Row::Failed | Row::Aged)
            })
    }

    /// An operation of the same aggregate, authorized before `e`, whose record the relay
    /// has not confirmed yet (`confirmed` says what counts as confirmed).
    pub fn earlier_unconfirmed(
        &self,
        p: &Problem,
        e: usize,
        confirmed: impl Fn(&Durable) -> bool,
    ) -> bool {
        let se = self.durable[e].seq;
        se > 0
            && self.durable.iter().enumerate().any(|(f, d)| {
                f != e
                    && p.domain.key(f) == p.domain.key(e)
                    && d.seq > 0
                    && d.seq < se
                    && !confirmed(d)
            })
    }

    /// Whether a failing record has stopped the batched pass of `c`.
    pub fn is_blocked(&self, c: Component) -> bool {
        self.blocked & bit(c) != 0
    }

    /// Whether a record that fails at every processing has entered the batch of `c`.
    pub fn is_stalled(&self, c: Component) -> bool {
        self.stalled & bit(c) != 0
    }

    /// Whether the record that stopped the pass of `c` aged out of its read.
    pub fn block_aged_out(&self, c: Component) -> bool {
        self.block_aged & bit(c) != 0
    }

    /// Whether the record that stalled the batch of `c` aged out of its read.
    pub fn stall_aged_out(&self, c: Component) -> bool {
        self.stall_aged & bit(c) != 0
    }

    /// Whether the pass of `c` reaches operation `e`'s record after the failing one.
    pub fn is_behind(&self, c: Component, e: usize) -> bool {
        self.durable[e].behind & bit(c) != 0
    }

    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        for (e, (d, v)) in self.durable.iter().zip(&self.volatile).enumerate() {
            let mut f: Vec<String> = Vec::new();
            if d.authorized {
                f.push("A".into());
            }
            if d.aborted {
                f.push("ABORTED".into());
            }
            if d.db_effect {
                f.push("D".into());
            }
            if d.published > 0 {
                f.push(format!("P×{}", count(d.published)));
            }
            match d.outbox {
                Row::Absent => {}
                Row::Pending => f.push("outbox:pending".into()),
                Row::Sent => f.push("outbox:sent".into()),
                Row::Failed => f.push("outbox:failed".into()),
                Row::Aged => f.push("outbox:aged".into()),
            }
            if d.staged {
                f.push("staged".into());
            }
            if d.log {
                f.push("log".into());
            }
            if d.history {
                f.push(
                    if d.history_ckpt {
                        "history:published"
                    } else {
                        "history"
                    }
                    .into(),
                );
            }
            if d.journal {
                f.push(
                    if d.journal_ckpt {
                        "journal:published"
                    } else {
                        "journal"
                    }
                    .into(),
                );
            }
            if d.effects > 0 {
                f.push(format!("N={}", count(d.effects)));
            }
            if d.seq > 0 {
                f.push(format!("#{}", d.seq));
            }
            if d.stale_delivery {
                f.push("STALE-COPY".into());
            }
            if d.last_applied {
                f.push("last-applied".into());
            }
            if d.dup_entry {
                f.push("DUPLICATE-RECORD".into());
            }
            if d.marker_deleted {
                f.push("marker-deleted".into());
            }
            if d.db_applied > 1 {
                f.push(format!("DB-APPLIED×{}", count(d.db_applied)));
            }
            match d.stage_phase {
                1 => f.push("resolver:published".into()),
                2 => f.push("resolver:ack-pending".into()),
                _ => {}
            }
            for c in Component::ALL.into_iter().filter(|&c| self.is_behind(c, e)) {
                f.push(format!("{}:BEHIND", c.key()));
            }
            if f.is_empty() {
                f.push("-".into());
            }
            let h = match v.status {
                HandlerStatus::Running => format!("running@{}", v.pc + 1),
                HandlerStatus::Completed => "completed".into(),
                HandlerStatus::Rejected => "rejected".into(),
                HandlerStatus::Failed => "failed".into(),
                HandlerStatus::Crashed => "crashed".into(),
            };
            parts.push(format!("{}[{} | {}]", op_name(e), f.join(" "), h));
        }
        let mut s = parts.join("  ");
        if self.crashes > 0 {
            s.push_str(&format!("  crashes={}", self.crashes));
        }
        for c in Component::ALL.into_iter().filter(|&c| self.is_blocked(c)) {
            s.push_str(&format!("  {}:BATCH-STOPPED", c.key()));
        }
        for c in Component::ALL.into_iter().filter(|&c| self.is_stalled(c)) {
            s.push_str(&format!("  {}:BATCH-ITEM-FAILING", c.key()));
        }
        for c in Component::ALL
            .into_iter()
            .filter(|&c| self.block_aged_out(c))
        {
            s.push_str(&format!("  {}:BATCH-STOP-AGED-OUT", c.key()));
        }
        for c in Component::ALL
            .into_iter()
            .filter(|&c| self.stall_aged_out(c))
        {
            s.push_str(&format!("  {}:BATCH-ITEM-AGED-OUT", c.key()));
        }
        s
    }
}

fn count(x: u8) -> String {
    if x >= SATURATION {
        format!("{SATURATION}+")
    } else {
        x.to_string()
    }
}

pub struct Transition {
    pub label: String,
    pub fair: bool,
    pub next: State,
}

/// Records A(e) and, when ordering is checked, its position in the authorization order.
fn authorize(p: &Problem, t: &mut State, e: usize) {
    if t.durable[e].authorized {
        return;
    }
    t.durable[e].authorized = true;
    if p.requirements.tracks_order() {
        // Positions are only compared within one aggregate, so they are counted per key:
        // authorizations on different aggregates then commute.
        let k = p.domain.key(e);
        let n = (0..t.durable.len())
            .filter(|&f| t.durable[f].seq > 0 && p.domain.key(f) == k)
            .count();
        t.durable[e].seq = n as u8 + 1;
    }
}

/// Ends the handler with a final status, canonicalizing volatile fields.
fn finish(t: &mut State, e: usize, status: HandlerStatus) {
    t.volatile[e] = Volatile {
        pc: 0,
        status,
        read_ok: false,
    };
}

/// A client retry of an append that already succeeded, arriving after the store's
/// deduplication window. A guarded append names the stream position it must occupy, so
/// the store finds the same event id there and treats the retry as idempotent ("strong"
/// idempotency in KurrentDB's commit check). An unguarded append can only be matched
/// against recently written events ("weak" idempotency), so after the window it is
/// written again: a second record.
fn late_retry(
    emit: &mut impl FnMut(String, bool, State),
    s: &State,
    e: usize,
    len: usize,
    guard: bool,
    what: &str,
    extra: impl Fn(&mut Durable),
) {
    let mut t = s.clone();
    if guard {
        advance(&mut t, e, len);
        emit(
            format!(
                "{what} retry after the dedup window: same event id at the expected position -> idempotent"
            ),
            true,
            t,
        );
    } else {
        t.durable[e].dup_entry = true;
        extra(&mut t.durable[e]);
        let mut lost = t.clone();
        advance(&mut t, e, len);
        let label = format!("{what} retry after the dedup window: appended again [second record]");
        emit(label.clone(), true, t);
        // As for the first append, whose response can be lost whenever the window is modeled.
        finish(&mut lost, e, HandlerStatus::Failed);
        emit(format!("{label}, response to client lost"), false, lost);
    }
}

fn advance(t: &mut State, e: usize, len: usize) {
    t.volatile[e].pc += 1;
    if t.volatile[e].pc as usize >= len {
        finish(t, e, HandlerStatus::Completed);
    }
}

/// One write of a DB_COMMIT: whether the step makes it, its name in labels, and what it
/// records.
type Write = (bool, &'static str, fn(&mut Durable));

/// A send that succeeds without its sender recording it (a relay recording its progress,
/// a consumer acknowledging), so it is made again: `f` applies the send. With lost ACKs,
/// the acknowledgement is lost. Without them, the sender can still crash between the send
/// and its record, which counts as one of the run's crashes. With lost ACKs the crash adds
/// nothing: the lost ACK reaches the same state without spending one.
fn unrecorded(
    p: &Problem,
    s: &State,
    e: usize,
    ack_lost: &str,
    crashed: &str,
    f: &dyn Fn(&mut Durable),
) -> Option<Transition> {
    let mut next = s.clone();
    f(&mut next.durable[e]);
    let label = if p.failures.lost_acks {
        ack_lost
    } else if s.crashes < p.failures.max_crashes {
        next.crashes += 1;
        crashed
    } else {
        return None;
    };
    Some(Transition {
        label: format!("{}: {label}", op_name(e)),
        fair: false,
        next,
    })
}

/// All transitions enabled in `s`, in a deterministic order.
pub fn successors(p: &Problem, proto: &Protocol, s: &State) -> Vec<Transition> {
    successors_of(p, proto, s, None)
}

/// Successors with only the operations in `active` taking steps (all when `None`). The
/// others stay in their initial state; a crash affects only active handlers. Used to
/// explore one aggregate group on its own (see `verify::aggregate_groups`).
pub fn successors_of(
    p: &Problem,
    proto: &Protocol,
    s: &State,
    active: Option<&[bool]>,
) -> Vec<Transition> {
    let on = |e: usize| active.is_none_or(|a| a[e]);
    let mut out = Vec::new();
    for e in (0..s.durable.len()).filter(|&e| on(e)) {
        handler(p, proto, s, e, &mut out);
    }
    if s.crashes < p.failures.max_crashes
        && s.volatile
            .iter()
            .enumerate()
            .any(|(e, v)| on(e) && v.status == HandlerStatus::Running)
    {
        let mut t = s.clone();
        t.crashes += 1;
        for (e, v) in t.volatile.iter_mut().enumerate() {
            if on(e) && v.status == HandlerStatus::Running {
                *v = Volatile {
                    pc: 0,
                    status: HandlerStatus::Crashed,
                    read_ok: false,
                };
            }
        }
        // A handler at its DISPATCH may have sent its row when the process crashes, before
        // marking it: the message is out, the row stays as it was (pending, or aged), and
        // the client has no answer. The crash is the same application crash as above.
        for e in (0..s.durable.len()).filter(|&e| on(e)) {
            let v = s.volatile[e];
            if v.status != HandlerStatus::Running || proto.steps[v.pc as usize] != Step::Dispatch {
                continue;
            }
            let row = s.durable[e].outbox;
            if row.dispatchable() {
                let mut sent = t.clone();
                sent.durable[e].publish();
                out.push(Transition {
                    label: format!(
                        "CRASH after {}'s DISPATCH sent its own outbox row, before marking (row stays {})",
                        op_name(e),
                        stays(row)
                    ),
                    fair: false,
                    next: sent,
                });
            } else if let Some(f) = s.durable[e]
                .collided
                .checked_sub(1)
                .map(usize::from)
                .filter(|_| row == Row::Absent)
            {
                // Its row was dropped by a collision: the read by id got the other
                // operation's row, and that message is out (again, if it was sent).
                let other = s.durable[f].outbox;
                if other.dispatchable() || other == Row::Sent {
                    let mut sent = t.clone();
                    sent.durable[f].publish();
                    out.push(Transition {
                        label: format!(
                            "CRASH after {}'s DISPATCH sent {}'s row (same id), before marking (that row stays {})",
                            op_name(e),
                            op_name(f),
                            if other == Row::Sent { "sent" } else { stays(other) }
                        ),
                        fair: false,
                        next: sent,
                    });
                }
            }
        }
        out.push(Transition {
            label: "CRASH: application process (volatile state lost)".into(),
            fair: false,
            next: t,
        });
    }
    // Without `batch_read_isolated`, a record that fails at every pass (one the code
    // cannot read) can enter the batch of a batched component. It is not one of the
    // operations: the model does not follow it, only what it does to the others. The pass
    // stops at it each time, so no record of the batch advances again.
    if !p.assumes(H::BatchReadIsolated) {
        for &c in proto.batched.iter().filter(|&&c| c.in_design(proto)) {
            if s.is_blocked(c) || s.block_aged_out(c) {
                continue;
            }
            let mut t = s.clone();
            t.blocked |= bit(c);
            out.push(Transition {
                label: format!(
                    "BATCH: a record that fails at every pass enters the {}'s batch; the pass stops at it, and no record of the batch advances",
                    c.label()
                ),
                fair: false,
                next: t,
            });
        }
    }
    // Without `batch_process_isolated`, a record that fails at every processing (one the
    // broker refuses for good, one whose apply always throws) can enter the batch. The
    // records the pass reaches after it do not advance; those before it still do. The read
    // order is not modeled, so any operation with work pending for the component may sort
    // after it, including one committed after the failing record entered.
    if !p.assumes(H::BatchProcessIsolated) {
        for &c in proto.batched.iter().filter(|&&c| c.in_design(proto)) {
            if s.stall_aged_out(c) {
                continue;
            }
            if !s.is_stalled(c) {
                let mut t = s.clone();
                t.stalled |= bit(c);
                out.push(Transition {
                    label: format!(
                        "BATCH: a record that fails at every processing enters the {}'s batch; the records the pass reaches after it do not advance",
                        c.label()
                    ),
                    fair: false,
                    next: t,
                });
                continue;
            }
            for e in (0..s.durable.len()).filter(|&e| on(e) && !s.is_behind(c, e)) {
                if !pending(p, proto, s, c, e) {
                    continue;
                }
                let mut t = s.clone();
                t.durable[e].behind |= bit(c);
                out.push(Transition {
                    label: format!(
                        "{}: its record sorts after the failing record in the {}'s batch",
                        op_name(e),
                        c.label()
                    ),
                    fair: false,
                    next: t,
                });
            }
        }
    }
    if proto.has_worker(|w| {
        matches!(
            w,
            Worker::OutboxRelay {
                skips_aged: true,
                ..
            }
        )
    }) && !p.excepts(Behavior::RelaySkipsAged)
    {
        aging(s, &on, &mut out);
    }
    for w in &proto.workers {
        let c = Component::of(w);
        if s.is_blocked(c) {
            continue;
        }
        for e in (0..s.durable.len()).filter(|&e| on(e) && !s.is_behind(c, e)) {
            worker(p, *w, s, e, &mut out);
        }
    }
    let consumer_stopped = s.is_blocked(Component::Consumer);
    for e in (0..s.durable.len()).filter(|&e| on(e)) {
        if !consumer_stopped && !s.is_behind(Component::Consumer, e) {
            consumer(p, proto, s, e, &mut out);
        }
        let d = s.durable[e];
        if p.append_window()
            && (d.log || d.journal)
            && !d.window_lapsed
            && s.volatile[e].status != HandlerStatus::Completed
        {
            let mut t = s.clone();
            t.durable[e].window_lapsed = true;
            out.push(Transition {
                label: format!("{}: append dedup window lapses", op_name(e)),
                fair: false,
                next: t,
            });
        }
        if p.dedup_expires() && s.durable[e].dedup {
            let mut t = s.clone();
            t.durable[e].dedup = false;
            out.push(Transition {
                label: format!(
                    "{}: consumer dedup record expires (retention lapsed)",
                    op_name(e)
                ),
                fair: false,
                next: t,
            });
        }
    }
    for t in &mut out {
        mark_last_applied(p, proto.dedup, s, &mut t.next);
        mark_stale_deliveries(p, proto.dedup, s, &mut t.next);
    }
    out
}

/// How a row a DISPATCH did not mark is left, in labels.
fn stays(row: Row) -> &'static str {
    if row == Row::Aged { "aged" } else { "pending" }
}

/// A relay with `skips_aged` leaves out of its read the rows older than an age. Keel does
/// not model time, so any pending row may reach its age at any moment (a relay slower than
/// the age, an age at or below the relay's minimum message age), including while the relay
/// is stopped, stalled or held at head-of-line. Aging is fair: a row that stays pending
/// eventually ages. An aged row stays in the outbox, marked so the relay never reads it
/// again (`Row::Aged`); the handler's DISPATCH, which reads its row by id, still sends it.
///
/// The record that stopped or stalled the relay's batch ages too, and then the stop or the
/// stall ends. That record is not one of the operations, so the model records only that it
/// aged out, and no other record stops (or stalls) the relay's pass in the same run: one
/// failing record of each kind per component per run. Without that bound, a record could
/// stop the pass again after each age-out, a cycle in which nothing is ever published and
/// the age-out never really ends the stop.
fn aging(s: &State, on: &impl Fn(usize) -> bool, out: &mut Vec<Transition>) {
    for e in (0..s.durable.len()).filter(|&e| on(e) && s.durable[e].outbox == Row::Pending) {
        let mut t = s.clone();
        t.durable[e].outbox = Row::Aged;
        out.push(Transition {
            label: format!(
                "{}: its outbox row ages out: the relay leaves it out of its read (row kept, the relay never sends it)",
                op_name(e)
            ),
            fair: true,
            next: t,
        });
    }
    let c = Component::OutboxRelay;
    if s.is_blocked(c) {
        let mut t = s.clone();
        t.blocked &= !bit(c);
        t.block_aged |= bit(c);
        out.push(Transition {
            label: format!(
                "BATCH: the failing record in the {}'s batch ages out; the pass reads past it",
                c.label()
            ),
            fair: true,
            next: t,
        });
    }
    if s.is_stalled(c) {
        let mut t = s.clone();
        t.stalled &= !bit(c);
        t.stall_aged |= bit(c);
        for d in &mut t.durable {
            d.behind &= !bit(c);
        }
        out.push(Transition {
            label: format!(
                "BATCH: the failing record in the {}'s batch ages out; the pass goes on past it",
                c.label()
            ),
            fair: true,
            next: t,
        });
    }
}

/// Whether component `c` has work to do on operation `e`'s record: one of its steps is
/// enabled for it.
fn pending(p: &Problem, proto: &Protocol, s: &State, c: Component, e: usize) -> bool {
    let mut steps = Vec::new();
    if c == Component::Consumer {
        consumer(p, proto, s, e, &mut steps);
    } else {
        for w in proto.workers.iter().filter(|w| Component::of(w) == c) {
            worker(p, *w, s, e, &mut steps);
        }
    }
    !steps.is_empty()
}

/// Per-aggregate convergence (LIV-04). A consumer reads one aggregate's log in order, so
/// the event it applies last is the one with the last copy it will apply: any copy
/// without dedup; with atomic dedup only the first copy (later ones are discarded),
/// unless dedup records can expire, in which case a later copy may apply again.
fn mark_last_applied(p: &Problem, dedup: Dedup, before: &State, next: &mut State) {
    if !p.requirements.per_key_convergence {
        return;
    }
    for e in 0..next.durable.len() {
        if !next.durable[e].just_published {
            continue;
        }
        let applies = dedup == Dedup::None || before.durable[e].published == 0 || p.dedup_expires();
        if !applies {
            continue;
        }
        let key = p.domain.key(e);
        for (f, d) in next.durable.iter_mut().enumerate() {
            if p.domain.key(f) == key {
                d.last_applied = f == e;
            }
        }
    }
}

/// Per-aggregate delivery order (INV-10). A consumer reads one aggregate's events in log
/// order, so a copy of `e` published while a later-authorized `f` of the same aggregate
/// is already visible reaches the consumer after `f`. Atomic dedup discards it (an
/// earlier copy of `e` was consumed first); without dedup it is applied out of order.
fn mark_stale_deliveries(p: &Problem, dedup: Dedup, before: &State, next: &mut State) {
    for e in 0..next.durable.len() {
        if !std::mem::take(&mut next.durable[e].just_published) {
            continue;
        }
        let se = next.durable[e].seq;
        if !p.requirements.per_key_order || dedup == Dedup::Atomic || se == 0 {
            continue;
        }
        let overtaken = before
            .durable
            .iter()
            .enumerate()
            .any(|(f, d)| f != e && p.domain.key(f) == p.domain.key(e) && d.seq > se && d.p());
        if overtaken {
            next.durable[e].stale_delivery = true;
        }
    }
}

fn handler(p: &Problem, proto: &Protocol, s: &State, e: usize, out: &mut Vec<Transition>) {
    let name = op_name(e);
    let v = s.volatile[e];
    let mut emit = |label: String, fair: bool, next: State| {
        out.push(Transition {
            label: format!("{name}: {label}"),
            fair,
            next,
        })
    };
    match v.status {
        HandlerStatus::Running => {}
        HandlerStatus::Failed | HandlerStatus::Crashed => {
            if p.failures.client_retries {
                let mut t = s.clone();
                t.volatile[e] = Volatile::default();
                emit("client retries with the same operation id".into(), false, t);
            }
            return;
        }
        HandlerStatus::Completed | HandlerStatus::Rejected => return,
    }

    let len = proto.steps.len();
    let d = s.durable[e];
    let q = p.domain.quantities[e] as i32;
    let avail = s.available_for(p, e);
    let broker_down = p.failures.broker_unavailable;

    match proto.steps[v.pc as usize] {
        Step::ReadCheck => {
            let mut t = s.clone();
            if avail >= q {
                t.volatile[e].read_ok = true;
                advance(&mut t, e, len);
                emit(
                    format!("AUTHORIZE reads available={avail} ≥ {q}: ok (no lock held)"),
                    true,
                    t,
                );
            } else {
                finish(&mut t, e, HandlerStatus::Rejected);
                emit(
                    format!("AUTHORIZE reads available={avail} < {q}: rejected"),
                    true,
                    t,
                );
            }
            let (down, store) = match proto.authority {
                Authority::Database => (p.failures.db_rollback, "database"),
                Authority::Broker => (broker_down, "broker"),
                Authority::Journal => (p.failures.journal_unavailable, "journal"),
            };
            if down {
                let mut t = s.clone();
                finish(&mut t, e, HandlerStatus::Failed);
                emit(
                    format!("AUTHORIZE fails: the {store} does not answer"),
                    false,
                    t,
                );
            }
        }
        Step::DbCommit {
            check,
            effect,
            outbox,
            history,
            swallows_errors,
        } => {
            if d.aborted {
                let mut t = s.clone();
                finish(&mut t, e, HandlerStatus::Rejected);
                emit(
                    "DB_COMMIT refused: ABORT already recorded for this id".into(),
                    true,
                    t,
                );
            } else if d.db_txn && p.assumes(H::CommitReplayIsNoop) {
                let mut t = s.clone();
                advance(&mut t, e, len);
                emit(
                    "DB_COMMIT skipped: operation id already committed".into(),
                    true,
                    t,
                );
            } else {
                // Without `commit_replay_is_noop`, a replay commits again: the check runs
                // against what the first commit already took, and the writes are made a
                // second time (an outbox row already sent is pending again).
                let replay = if d.db_txn { "DB_COMMIT replayed: " } else { "" };
                let swallows_errors = swallows_errors || !p.assumes(H::CommitErrorsPropagate);
                if check && avail < q {
                    let mut t = s.clone();
                    finish(&mut t, e, HandlerStatus::Rejected);
                    emit(
                        format!(
                            "{replay}DB_COMMIT rejected by in-transaction check (available={avail} < {q})"
                        ),
                        true,
                        t,
                    );
                } else {
                    let writes: [Write; 3] = [
                        (effect, "D", |d| d.db_effect = true),
                        (outbox, "outbox row", |d| {
                            d.outbox = Row::Pending;
                            d.collided = 0;
                        }),
                        (history, "change history", |d| d.history = true),
                    ];
                    let writes: Vec<_> = writes.iter().filter(|w| w.0).collect();
                    // Commits the writes in `kept` (one bit per write), with the decision:
                    // the next state, what it commits and what it loses.
                    let commit = |kept: usize| {
                        let mut t = s.clone();
                        let (mut done, mut lost) = (Vec::new(), Vec::new());
                        if proto.authority == Authority::Database {
                            authorize(p, &mut t, e);
                            done.push("A");
                        }
                        t.durable[e].db_txn = true;
                        t.durable[e].db_applied = inc(t.durable[e].db_applied);
                        for (i, (_, name, write)) in writes.iter().enumerate() {
                            if kept & (1 << i) != 0 {
                                write(&mut t.durable[e]);
                                done.push(*name);
                            } else {
                                lost.push(*name);
                            }
                        }
                        advance(&mut t, e, len);
                        (t, done.join(", "), lost.join(", "))
                    };
                    let all: usize = (1 << writes.len()) - 1;
                    let response_lost = !p.assumes(H::CommitOutcomeKnown);
                    let (t, done, _) = commit(all);
                    emit(format!("{replay}DB_COMMIT commits [{done}]"), true, t);
                    // Without `message_ids_unique`, the outbox row may get the id of
                    // another operation's row still in the outbox: the insert does nothing
                    // (an ignored conflict, a duplicate the store drops in silence), and the
                    // transaction commits the rest.
                    let row = writes.iter().position(|w| w.1 == "outbox row");
                    if let Some(i) = row.filter(|_| !p.assumes(H::MessageIdsUnique)) {
                        for f in (0..s.durable.len()).filter(|&f| f != e) {
                            if s.durable[f].outbox == Row::Absent {
                                continue;
                            }
                            let (mut t, done, _) = commit(all & !(1 << i));
                            // A replay keeps the row an earlier commit wrote: a read by id
                            // then gets that one.
                            if t.durable[e].outbox == Row::Absent {
                                t.durable[e].collided = f as u8 + 1;
                            }
                            let label = format!(
                                "{replay}DB_COMMIT commits [{done}]; its outbox row has {}'s id: the insert does nothing, no row",
                                op_name(f)
                            );
                            emit(label.clone(), false, t.clone());
                            if response_lost {
                                finish(&mut t, e, HandlerStatus::Failed);
                                emit(
                                    format!("{label}; the handler sees a failure (response lost)"),
                                    false,
                                    t,
                                );
                            }
                        }
                    }
                    if response_lost {
                        let (mut t, done, _) = commit(all);
                        finish(&mut t, e, HandlerStatus::Failed);
                        emit(
                            format!(
                                "{replay}DB_COMMIT commits [{done}], but the handler sees a failure (response lost)"
                            ),
                            false,
                            t,
                        );
                    }
                    if swallows_errors && p.failures.db_rollback {
                        // A write fails and the handler goes on: the transaction commits
                        // the writes made before it. Their order is not modeled, so any
                        // proper subset of them may be what was written before.
                        for kept in 0..all {
                            let (mut t, done, lost) = commit(kept);
                            let done = if done.is_empty() {
                                "nothing".to_string()
                            } else {
                                format!("[{done}]")
                            };
                            let label = format!(
                                "{replay}DB_COMMIT: a write fails, the error is swallowed and the transaction commits {done} without [{lost}]"
                            );
                            emit(label.clone(), false, t.clone());
                            if response_lost {
                                finish(&mut t, e, HandlerStatus::Failed);
                                emit(
                                    format!("{label}; the handler sees a failure (response lost)"),
                                    false,
                                    t,
                                );
                            }
                        }
                    }
                }
            }
            // Also when it would write nothing: the call can fail all the same.
            if p.failures.db_rollback {
                let mut t = s.clone();
                finish(&mut t, e, HandlerStatus::Failed);
                emit("DB_COMMIT rolls back (nothing persisted)".into(), false, t);
            }
        }
        Step::Append { guard } => {
            let deduplicated = d.log || (d.authorized && proto.authority == Authority::Broker);
            if deduplicated && d.window_lapsed {
                late_retry(&mut emit, s, e, len, guard, "APPEND", |d| {
                    d.publish();
                });
            } else if deduplicated {
                let mut t = s.clone();
                advance(&mut t, e, len);
                emit("APPEND deduplicated by operation id".into(), true, t);
            } else if guard && avail < q {
                let mut t = s.clone();
                finish(&mut t, e, HandlerStatus::Rejected);
                emit(
                    format!(
                        "APPEND rejected: expected-version guard failed (available={avail} < {q})"
                    ),
                    true,
                    t,
                );
            } else {
                let mut t = s.clone();
                {
                    let td = &mut t.durable[e];
                    td.log = true;
                    td.publish();
                }
                if proto.authority == Authority::Broker {
                    authorize(p, &mut t, e);
                }
                let mut lost = t.clone();
                advance(&mut t, e, len);
                let a = if proto.authority == Authority::Broker {
                    "A, "
                } else {
                    ""
                };
                emit(format!("APPEND accepted [{a}P, log entry]"), true, t);
                if p.append_window() || !p.assumes(H::SendOutcomeKnown) {
                    finish(&mut lost, e, HandlerStatus::Failed);
                    emit(
                        format!("APPEND accepted [{a}P, log entry], response to client lost"),
                        false,
                        lost,
                    );
                }
            }
            if broker_down {
                let mut t = s.clone();
                finish(&mut t, e, HandlerStatus::Failed);
                emit("APPEND fails: broker unavailable".into(), false, t);
            }
        }
        Step::Journal { guard } => {
            let deduplicated = d.journal || (d.authorized && proto.authority == Authority::Journal);
            if deduplicated && d.window_lapsed {
                late_retry(&mut emit, s, e, len, guard, "JOURNAL", |_| {});
            } else if deduplicated {
                let mut t = s.clone();
                advance(&mut t, e, len);
                emit(
                    "JOURNAL append deduplicated by operation id".into(),
                    true,
                    t,
                );
            } else if guard && avail < q {
                let mut t = s.clone();
                finish(&mut t, e, HandlerStatus::Rejected);
                emit(
                    format!(
                        "JOURNAL append rejected: expected-version guard failed (available={avail} < {q})"
                    ),
                    true,
                    t,
                );
            } else {
                let mut t = s.clone();
                t.durable[e].journal = true;
                let a = if proto.authority == Authority::Journal {
                    authorize(p, &mut t, e);
                    "A, "
                } else {
                    ""
                };
                let mut lost = t.clone();
                advance(&mut t, e, len);
                emit(
                    format!("JOURNAL append accepted [{a}journal entry]"),
                    true,
                    t,
                );
                if p.append_window() || !p.assumes(H::SendOutcomeKnown) {
                    finish(&mut lost, e, HandlerStatus::Failed);
                    emit(
                        format!(
                            "JOURNAL append accepted [{a}journal entry], response to client lost"
                        ),
                        false,
                        lost,
                    );
                }
            }
            if p.failures.journal_unavailable {
                let mut t = s.clone();
                finish(&mut t, e, HandlerStatus::Failed);
                emit("JOURNAL append fails: journal unavailable".into(), false, t);
            }
        }
        Step::Publish => {
            let mut t = s.clone();
            t.durable[e].publish();
            advance(&mut t, e, len);
            emit("PUBLISH accepted [P]".into(), true, t);
            if !p.assumes(H::SendOutcomeKnown) {
                let mut t = s.clone();
                t.durable[e].publish();
                finish(&mut t, e, HandlerStatus::Failed);
                emit(
                    "PUBLISH accepted [P], but the handler sees a failure (response lost)".into(),
                    false,
                    t,
                );
            }
            if broker_down {
                let mut t = s.clone();
                finish(&mut t, e, HandlerStatus::Failed);
                emit(
                    "PUBLISH fails: broker unavailable (no recovery record)".into(),
                    false,
                    t,
                );
            }
        }
        Step::Stage => {
            let mut t = s.clone();
            t.durable[e].staged = true;
            advance(&mut t, e, len);
            emit("STAGE invisible event".into(), true, t);
            if !p.assumes(H::SendOutcomeKnown) {
                let mut t = s.clone();
                t.durable[e].staged = true;
                finish(&mut t, e, HandlerStatus::Failed);
                emit(
                    "STAGE accepted, but the handler sees a failure (response lost)".into(),
                    false,
                    t,
                );
            }
            if broker_down {
                let mut t = s.clone();
                finish(&mut t, e, HandlerStatus::Failed);
                emit("STAGE fails: broker unavailable".into(), false, t);
            }
        }
        Step::Release => {
            if !d.authorized {
                let mut t = s.clone();
                finish(&mut t, e, HandlerStatus::Failed);
                emit("RELEASE refused: no commit evidence".into(), true, t);
            } else if !d.staged {
                let mut t = s.clone();
                if d.published > 0 {
                    advance(&mut t, e, len);
                    emit("RELEASE skipped: already released".into(), true, t);
                    if broker_down {
                        let mut t = s.clone();
                        finish(&mut t, e, HandlerStatus::Failed);
                        emit(
                            "RELEASE fails: broker unavailable (event already released)".into(),
                            false,
                            t,
                        );
                    }
                } else {
                    finish(&mut t, e, HandlerStatus::Failed);
                    emit(
                        "RELEASE fails: staged event no longer exists".into(),
                        true,
                        t,
                    );
                }
            } else {
                let mut t = s.clone();
                t.durable[e].staged = false;
                t.durable[e].publish();
                advance(&mut t, e, len);
                emit("RELEASE staged event [P]".into(), true, t);
                if !p.assumes(H::SendOutcomeKnown) {
                    let mut t = s.clone();
                    t.durable[e].staged = false;
                    t.durable[e].publish();
                    finish(&mut t, e, HandlerStatus::Failed);
                    emit(
                        "RELEASE accepted [P], but the handler sees a failure (response lost)"
                            .into(),
                        false,
                        t,
                    );
                }
                if broker_down {
                    let mut t = s.clone();
                    finish(&mut t, e, HandlerStatus::Failed);
                    emit(
                        "RELEASE fails: broker unavailable (event stays staged)".into(),
                        false,
                        t,
                    );
                }
            }
        }
        // The handler sends its own row by id, outside any batch: a stopped or stalled
        // batch of the relay does not hold it. Whatever happens to the send, the handler
        // goes on and answers success. A crash before the send is the ordinary crash
        // transition; a crash after it, before the mark, is in `successors_of`.
        Step::Dispatch => {
            let relay = proto.has_worker(|w| matches!(w, Worker::OutboxRelay { .. }));
            // An aged row is sent as a pending one: only the relay's read leaves it out.
            if d.outbox.dispatchable() {
                let left = stays(d.outbox);
                let mut t = s.clone();
                t.durable[e].publish();
                t.durable[e].outbox = Row::Sent;
                advance(&mut t, e, len);
                emit(
                    "DISPATCH own outbox row -> broker, ACK received [P]".into(),
                    true,
                    t,
                );
                if broker_down {
                    let mut t = s.clone();
                    advance(&mut t, e, len);
                    emit(
                        format!("DISPATCH fails: broker unavailable (row stays {left})"),
                        false,
                        t,
                    );
                }
                if p.failures.lost_acks {
                    let mut t = s.clone();
                    t.durable[e].publish();
                    advance(&mut t, e, len);
                    emit(
                        format!("DISPATCH own outbox row -> broker, ACK lost (row stays {left})"),
                        false,
                        t,
                    );
                }
            } else {
                let mut t = s.clone();
                advance(&mut t, e, len);
                emit(
                    "DISPATCH skipped: own outbox row not pending".into(),
                    true,
                    t.clone(),
                );
                // The relay picked the row while the dispatch was sending it: the dispatch
                // read it pending, the relay sent it and marked it, and the dispatch sends
                // it again.
                if relay && d.outbox == Row::Sent {
                    t.durable[e].publish();
                    emit(
                        "DISPATCH own outbox row -> broker, read pending before the relay marked it sent: sent again [P]"
                            .into(),
                        false,
                        t,
                    );
                }
                // Without `message_ids_unique`, the commit wrote no row because another
                // operation's row has this operation's id. The dispatch reads its row by id
                // and gets that one, whatever its state (Brighter's `GetAsync` does not
                // filter on it), and sends that operation's message: again, if it was sent.
                // A broker outage leaves the state as the skip above does.
                if let Some(f) = d
                    .collided
                    .checked_sub(1)
                    .map(usize::from)
                    .filter(|_| d.outbox == Row::Absent)
                {
                    let row = s.durable[f].outbox;
                    let other = op_name(f);
                    let gets =
                        format!("DISPATCH reads its row by id and gets {other}'s row (same id)");
                    if row.dispatchable() {
                        let mut t = s.clone();
                        t.durable[f].publish();
                        t.durable[f].outbox = Row::Sent;
                        advance(&mut t, e, len);
                        emit(
                            format!(
                                "{gets}: {other}'s message -> broker, ACK received, that row marked sent [P of {other}]"
                            ),
                            false,
                            t,
                        );
                        if p.failures.lost_acks {
                            let mut t = s.clone();
                            t.durable[f].publish();
                            advance(&mut t, e, len);
                            emit(
                                format!(
                                    "{gets}: {other}'s message -> broker, ACK lost (that row stays {}) [P of {other}]",
                                    stays(row)
                                ),
                                false,
                                t,
                            );
                        }
                    } else if row == Row::Sent {
                        let mut t = s.clone();
                        t.durable[f].publish();
                        advance(&mut t, e, len);
                        emit(
                            format!(
                                "{gets}, already sent: {other}'s message -> broker again [P of {other}]"
                            ),
                            false,
                            t,
                        );
                    }
                }
            }
        }
    }
}

fn worker(p: &Problem, w: Worker, s: &State, e: usize, out: &mut Vec<Transition>) {
    let d = s.durable[e];
    if w.is_ordered() && s.earlier_unpublished(p, e) {
        return; // head-of-line: an earlier event of this aggregate goes first
    }
    let name = op_name(e);
    let mut emit = |label: String, fair: bool, f: &dyn Fn(&mut Durable)| {
        let mut t = s.clone();
        f(&mut t.durable[e]);
        out.push(Transition {
            label: format!("{name}: {label}"),
            fair,
            next: t,
        });
    };
    match w {
        Worker::OutboxRelay {
            unconfirmed,
            gives_up,
            ..
        } => {
            let behind =
                w.is_positional() && s.earlier_unconfirmed(p, e, |d| d.outbox != Row::Pending);
            if d.outbox == Row::Pending && !(behind && d.p()) {
                // Without `relay_marks_only_sent_rows`, marking this row sent may mark
                // another pending row too (a range, a batch, a watermark that a late commit
                // fell behind), though that row was never sent. It does whether the broker
                // took the message or dropped it: the mark is the same.
                let mut ranged = Vec::new();
                let mut mark_range = |sent: bool, what: &str| {
                    if behind || p.assumes(H::RelayMarksOnlySentRows) {
                        return;
                    }
                    for f in (0..s.durable.len()).filter(|&f| f != e) {
                        if s.durable[f].outbox != Row::Pending {
                            continue;
                        }
                        let mut t = s.clone();
                        if sent {
                            t.durable[e].publish();
                        }
                        t.durable[e].outbox = Row::Sent;
                        t.durable[f].outbox = Row::Sent;
                        ranged.push(Transition {
                            label: format!(
                                "{name}: RELAY outbox row -> broker, {what}; the range it marks sent also covers {}'s row, never sent",
                                op_name(f)
                            ),
                            fair: false,
                            next: t,
                        });
                    }
                };
                if behind {
                    // The recorded position cannot move past an unconfirmed earlier row:
                    // this row is re-sent with it when the relay replays.
                    emit(
                        "RELAY outbox row -> broker, ACK received; position held at an earlier row [P]"
                            .into(),
                        true,
                        &|d| d.publish(),
                    );
                } else {
                    emit(
                        "RELAY outbox row -> broker, ACK received [P]".into(),
                        true,
                        &|d| {
                            d.publish();
                            d.outbox = Row::Sent;
                        },
                    );
                    mark_range(true, "ACK received [P]");
                }
                // The weaker relays lose the row while the broker is down: one marks it
                // sent though the broker dropped it, the other stops retrying it. Without
                // `relay_loses_only_in_outage`, they may lose it without an outage.
                let loses = p.failures.broker_unavailable || !p.assumes(H::RelayLosesOnlyInOutage);
                if loses && !behind {
                    if unconfirmed && !p.excepts(Behavior::RelayUnconfirmed) {
                        emit(
                            "RELAY outbox row -> broker, no confirmation awaited: the broker drops it, row marked sent"
                                .into(),
                            false,
                            &|d| d.outbox = Row::Sent,
                        );
                        mark_range(
                            false,
                            "no confirmation awaited: the broker drops it, row marked sent",
                        );
                    }
                    if gives_up && !p.excepts(Behavior::RelayGivesUp) {
                        emit(
                            "RELAY outbox row: every retry fails (broker unavailable), row marked failed and never sent again"
                                .into(),
                            false,
                            &|d| d.outbox = Row::Failed,
                        );
                    }
                }
                out.extend(unrecorded(
                    p,
                    s,
                    e,
                    "RELAY outbox row -> broker, ACK lost (row stays pending)",
                    "RELAY outbox row -> broker, relay crashes before marking it (row stays pending)",
                    &|d| d.publish(),
                ));
                out.extend(ranged);
            }
        }
        Worker::OutboxCleanup { require_sent } => {
            if d.outbox == Row::Sent
                || (matches!(d.outbox, Row::Pending | Row::Failed | Row::Aged)
                    && !require_sent
                    && !p.excepts(Behavior::ExpiryBeforeDone))
            {
                let what = if d.outbox == Row::Sent {
                    "sent"
                } else {
                    "UNSENT"
                };
                emit(format!("EXPIRE {what} outbox row"), true, &|d| {
                    d.outbox = Row::Absent
                });
            }
        }
        Worker::Projector => {
            if d.log && !d.db_effect {
                emit(
                    "PROJECT log entry -> database [D] + checkpoint".into(),
                    true,
                    &|d| {
                        d.db_effect = true;
                        d.db_applied = inc(d.db_applied);
                    },
                );
            }
        }
        Worker::LogExpiry { require_projected } => {
            if d.log
                && (d.db_effect || !require_projected && !p.excepts(Behavior::ExpiryBeforeDone))
            {
                let what = if d.db_effect {
                    "projected"
                } else {
                    "UNPROJECTED"
                };
                emit(format!("EXPIRE {what} log entry"), true, &|d| d.log = false);
            }
        }
        Worker::HistoryRelay { .. } => {
            let behind =
                w.is_positional() && s.earlier_unconfirmed(p, e, |d| !d.history || d.history_ckpt);
            if d.history && !d.history_ckpt && !(behind && d.p()) {
                if behind {
                    emit(
                        "RECONSTRUCT + RELAY, ACK received; position held at an earlier change [P]"
                            .into(),
                        true,
                        &|d| d.publish(),
                    );
                } else {
                    emit(
                        "RECONSTRUCT from history + RELAY, ACK received [P]".into(),
                        true,
                        &|d| {
                            d.publish();
                            d.history_ckpt = true;
                        },
                    );
                }
                out.extend(unrecorded(
                    p,
                    s,
                    e,
                    "RECONSTRUCT from history + RELAY, ACK lost",
                    "RECONSTRUCT from history + RELAY, relay crashes before its checkpoint",
                    &|d| d.publish(),
                ));
            }
        }
        Worker::HistoryExpiry { require_published } => {
            if d.history
                && (d.history_ckpt || !require_published && !p.excepts(Behavior::ExpiryBeforeDone))
            {
                let what = if d.history_ckpt {
                    "published"
                } else {
                    "UNPUBLISHED"
                };
                emit(format!("EXPIRE {what} change history"), true, &|d| {
                    d.history = false
                });
            }
        }
        Worker::Resolver {
            fence,
            wait,
            cleanup,
            ..
        } => {
            if !d.staged {
                return;
            }
            match d.stage_phase {
                1 => {
                    emit("RESOLVE: delete commit marker".into(), true, &|d| {
                        d.marker_deleted = true;
                        d.stage_phase = 2;
                    });
                    out.extend(unrecorded(
                        p,
                        s,
                        e,
                        "RESOLVE: stops before cleanup; staged event redelivered",
                        "RESOLVE: crashes before cleanup; staged event redelivered",
                        &|d| d.stage_phase = 0,
                    ));
                }
                2 => {
                    emit("RESOLVE: acknowledge staged event".into(), true, &|d| {
                        d.staged = false;
                        d.stage_phase = 0;
                    });
                    out.extend(unrecorded(
                        p,
                        s,
                        e,
                        "RESOLVE: ACK lost; staged event redelivered",
                        "RESOLVE: crashes before its ACK; staged event redelivered",
                        &|d| d.stage_phase = 0,
                    ));
                }
                _ => {
                    let evidence = d.authorized && !d.marker_deleted;
                    if evidence && cleanup {
                        emit(
                            "RESOLVE: commit marker found -> PUBLISH [P]".into(),
                            true,
                            &|d| {
                                d.publish();
                                d.stage_phase = 1;
                            },
                        );
                    } else if evidence {
                        emit(
                            "RESOLVE: commit evidence found -> RELEASE [P]".into(),
                            true,
                            &|d| {
                                d.staged = false;
                                d.publish();
                            },
                        );
                    } else if d.aborted {
                        emit(
                            "RESOLVE: ABORT recorded -> DISCARD staged event".into(),
                            true,
                            &|d| {
                                d.staged = false;
                            },
                        );
                    } else if fence {
                        emit(
                            "RESOLVE: no commit yet -> ABORT fence recorded in database".into(),
                            true,
                            &|d| {
                                d.aborted = true;
                            },
                        );
                    } else if wait {
                        emit(
                            "RESOLVE: no commit evidence -> reject, staged event redelivered later"
                                .into(),
                            true,
                            &|_| {},
                        );
                    } else {
                        emit(
                            "RESOLVE: timeout, no commit seen -> DISCARD staged event".into(),
                            true,
                            &|d| {
                                d.staged = false;
                            },
                        );
                    }
                }
            }
        }
        Worker::JournalProjector => {
            if d.journal && !d.db_effect {
                emit(
                    "PROJECT journal entry -> database [D] + checkpoint".into(),
                    true,
                    &|d| {
                        d.db_effect = true;
                        d.db_applied = inc(d.db_applied);
                    },
                );
            }
        }
        Worker::JournalRelay {
            after_projection, ..
        } => {
            if d.journal && !d.journal_ckpt && (d.db_effect || !after_projection) {
                emit(
                    "RELAY journal entry -> broker, ACK received [P]".into(),
                    true,
                    &|d| {
                        d.publish();
                        d.journal_ckpt = true;
                    },
                );
                out.extend(unrecorded(
                    p,
                    s,
                    e,
                    "RELAY journal entry -> broker, ACK lost (no checkpoint)",
                    "RELAY journal entry -> broker, relay crashes before its checkpoint",
                    &|d| d.publish(),
                ));
            }
        }
        Worker::JournalExpiry { require_done } => {
            let done = d.db_effect && d.journal_ckpt;
            if d.journal && (done || !require_done && !p.excepts(Behavior::ExpiryBeforeDone)) {
                let what = if done {
                    "projected and published"
                } else {
                    "UNFINISHED"
                };
                emit(format!("EXPIRE {what} journal entry"), true, &|d| {
                    d.journal = false
                });
            }
        }
    }
}

fn consumer(p: &Problem, proto: &Protocol, s: &State, e: usize, out: &mut Vec<Transition>) {
    let d = s.durable[e];
    if d.published <= d.consumed {
        return;
    }
    let name = op_name(e);
    let mut emit = |label: &str, fair: bool, f: &dyn Fn(&mut Durable)| {
        let mut t = s.clone();
        f(&mut t.durable[e]);
        out.push(Transition {
            label: format!("{name}: {label}"),
            fair,
            next: t,
        });
    };
    // A handler that fails rolls its effect back. A consumer that acknowledges the failed
    // delivery anyway drops the copy; otherwise the copy is delivered again later.
    // Without `consumer_redelivers_failures`, any consumer may do so.
    let acks_failures = (proto.acks_failures || !p.assumes(H::ConsumerRedeliversFailures))
        && !p.excepts(Behavior::ConsumerAcksFailures);
    let drops = acks_failures && p.failures.db_rollback;
    match proto.dedup {
        Dedup::None => {
            emit("CONSUME: business effect + ACK [N+1]", true, &|d| {
                d.effects = inc(d.effects);
                d.consumed = inc(d.consumed);
            });
            if drops {
                emit(
                    "CONSUME: handler fails, ACK sent anyway (copy dropped, no effect)",
                    false,
                    &|d| d.consumed = inc(d.consumed),
                );
            }
            out.extend(unrecorded(
                p,
                s,
                e,
                "CONSUME: business effect, ACK lost -> redelivery [N+1]",
                "CONSUME: business effect, consumer crashes before its ACK -> redelivery [N+1]",
                &|d| d.effects = inc(d.effects),
            ));
        }
        Dedup::Atomic => {
            if d.dedup {
                emit(
                    "CONSUME: duplicate id detected, ACK (no effect)",
                    true,
                    &|d| {
                        d.consumed = inc(d.consumed);
                    },
                );
            } else {
                emit(
                    "CONSUME: atomic {record id + business effect} + ACK [N+1]",
                    true,
                    &|d| {
                        d.effects = inc(d.effects);
                        d.dedup = true;
                        d.consumed = inc(d.consumed);
                    },
                );
                if drops {
                    emit(
                        "CONSUME: handler fails, {record id + effect} rolled back, ACK sent anyway (copy dropped)",
                        false,
                        &|d| d.consumed = inc(d.consumed),
                    );
                }
                // Without `message_ids_unique`, the copy may carry the id of another
                // operation's message, already recorded: it is taken for a duplicate.
                if !p.assumes(H::MessageIdsUnique) {
                    for f in (0..s.durable.len()).filter(|&f| f != e && s.durable[f].dedup) {
                        emit(
                            &format!(
                                "CONSUME: its id is {}'s, already recorded: taken for a duplicate, ACK (no effect)",
                                op_name(f)
                            ),
                            false,
                            &|d| d.consumed = inc(d.consumed),
                        );
                    }
                }
                out.extend(unrecorded(
                    p,
                    s,
                    e,
                    "CONSUME: atomic {record id + effect}, ACK lost -> redelivery",
                    "CONSUME: atomic {record id + effect}, consumer crashes before its ACK -> redelivery",
                    &|d| {
                        d.effects = inc(d.effects);
                        d.dedup = true;
                    },
                ));
            }
        }
    }
}
