//! Deterministic seeded discrete-event simulator (FR-06), independent of the checker.
//!
//! The simulator runs the candidate's actual protocol stages: the request-path steps in
//! order (each on the database or broker station), then the recovery workers it has
//! (outbox relay, CDC relay, projector, resolver) and the consumer. Time is an integer
//! number of microseconds; events at equal times run in insertion order. Separate
//! random streams for arrivals, service times and ACK losses give every design the
//! same arrival sequence for a seed (common random numbers).

use super::config::{Arrival, ServiceDistribution, Workload};
use super::stats::*;
use crate::protocol::{Dedup, Protocol, Step, Worker};
use crate::spec::Authority;
use crate::synthesis::commit_point;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, VecDeque};

/// SplitMix64: small, fast, and stable across platforms and toolchains.
#[derive(Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed)
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// Uniform in [0, 1).
    pub fn f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
    }
    pub fn exp(&mut self, mean: f64) -> f64 {
        -mean * (1.0 - self.f64()).ln()
    }
}

/// Derives an independent stream seed.
pub fn stream_seed(seed: u64, stream: u64) -> u64 {
    Rng::new(seed ^ stream.wrapping_mul(0xD1B5_4A32_D192_ED03)).next_u64()
}

/// What the simulator needs to know about a protocol.
#[derive(Clone, Debug)]
pub struct Plan {
    pub steps: Vec<Step>,
    pub commit_ix: usize,
    pub authority: Authority,
    pub relay: bool,
    pub outbox_cleanup: bool,
    pub cdc: bool,
    pub history_expiry: bool,
    pub projector: bool,
    pub log_expiry: bool,
    pub resolver: bool,
    pub dedup: bool,
    pub journal_projector: bool,
    pub journal_relay: bool,
    pub journal_relay_after_projection: bool,
    pub journal_expiry: bool,
    /// Some worker keeps per-aggregate order (head-of-line): after a lost ACK it holds
    /// back later operations on the same aggregate (`Workload::aggregates`) until the
    /// retried one is confirmed.
    pub ordered: bool,
}

impl Plan {
    pub fn from_protocol(p: &Protocol) -> Result<Plan, String> {
        let commit_ix = commit_point(p.authority, &p.steps)
            .ok_or_else(|| format!("{} has no commit point", p.id))?;
        let mut plan = Plan {
            steps: p.steps.clone(),
            commit_ix,
            authority: p.authority,
            relay: false,
            outbox_cleanup: false,
            cdc: false,
            history_expiry: false,
            projector: false,
            log_expiry: false,
            resolver: false,
            dedup: p.dedup == Dedup::Atomic,
            journal_projector: false,
            journal_relay: false,
            journal_relay_after_projection: false,
            journal_expiry: false,
            ordered: p.workers.iter().any(|w| w.is_ordered()),
        };
        for w in &p.workers {
            match *w {
                Worker::OutboxRelay { .. } => plan.relay = true,
                Worker::OutboxCleanup { require_sent: true } => plan.outbox_cleanup = true,
                Worker::HistoryRelay { .. } => plan.cdc = true,
                Worker::HistoryExpiry {
                    require_published: true,
                } => plan.history_expiry = true,
                Worker::Projector => plan.projector = true,
                Worker::LogExpiry {
                    require_projected: true,
                } => plan.log_expiry = true,
                Worker::Resolver { fence: true, .. } => plan.resolver = true,
                Worker::JournalProjector => plan.journal_projector = true,
                Worker::JournalRelay {
                    after_projection, ..
                } => {
                    plan.journal_relay = true;
                    plan.journal_relay_after_projection = after_projection;
                }
                Worker::JournalExpiry { require_done: true } => plan.journal_expiry = true,
                other => {
                    return Err(format!(
                        "{}: {} is unsafe and is not simulated (it is rejected by verification)",
                        p.id,
                        other.describe()
                    ));
                }
            }
        }
        Ok(plan)
    }
}

const DB: usize = 0;
const BROKER: usize = 1;
const RELAY: usize = 2;
const CDC: usize = 3;
const PROJ: usize = 4;
const CONS: usize = 5;
const JOURNAL: usize = 6;
const SERVERS: usize = 7;
const DEP_DB: usize = 0;
const DEP_BROKER: usize = 1;
const DEP_JOURNAL: usize = 2;
/// Which infrastructure each station needs to make progress.
const SERVER_DEP: [Option<usize>; SERVERS] = [
    Some(DEP_DB),
    Some(DEP_BROKER),
    Some(DEP_BROKER),
    Some(DEP_BROKER),
    Some(DEP_DB),
    None,
    Some(DEP_JOURNAL),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Step(u8),
    Relay,
    Cdc,
    Project,
    JProject,
    JRelay,
    Release,
    Consume,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Job {
    op: u32,
    kind: Kind,
    attempt: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Ev {
    Arrival,
    Free(u8),
    Done(Job),
    Enqueue(u8, Job),
    Dep(u8, bool),
    ResolverTick,
    Sample,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Reject {
    None,
    Unavailable,
    Timeout,
    Storage,
}

#[derive(Clone)]
struct OpRec {
    arrival: u64,
    accepted: Option<u64>,
    p: Option<u64>,
    d: Option<u64>,
    n1: Option<u64>,
    effects: u32,
    deliveries: u32,
    reject: Reject,
    committed: bool,
    staged: bool,
    releasing: bool,
    jstored: bool,
    jproj: bool,
    jpub: bool,
    /// The handler's DISPATCH sent the outbox row and marked it sent: the relay skips it.
    dispatched: bool,
    /// Aggregate this operation targets.
    key: u32,
}

struct Server {
    mean_us: f64,
    latency_us: u64,
    queue: VecDeque<Job>,
    busy: bool,
    served: u64,
    /// Ordered workers: aggregate -> operation whose retry holds it back.
    blocked: HashMap<u32, u32>,
    /// Ordered workers: jobs held back behind a retry, in queue order.
    held: HashMap<u32, VecDeque<Job>>,
}

struct Outage {
    resource: usize,
    start: u64,
    end: u64,
    level: u64,
    peak: u64,
    accepted_during: u64,
    active: bool,
    awaiting: bool,
    recovered_at: Option<u64>,
}

fn us(s: f64) -> u64 {
    (s * 1e6).round().max(0.0) as u64
}

struct Sim<'a> {
    w: &'a Workload,
    plan: &'a Plan,
    heap: BinaryHeap<Reverse<(u64, u64, Ev)>>,
    seq: u64,
    now: u64,
    end: u64,
    arrivals_end: u64,
    warmup: u64,
    rng_arrival: Rng,
    rng_service: Rng,
    rng_ack: Rng,
    rng_key: Rng,
    next_arrival_k: u64,
    next_arrival_t: f64,
    servers: Vec<Server>,
    dep_up: [bool; 3],
    ops: Vec<OpRec>,
    staged_list: Vec<u32>,
    event_bytes: u64,
    // Counters over all operations.
    pending_pub: u64,
    pending_mat: u64,
    gap_open: u64,
    storage: u64,
    peak_pub: u64,
    peak_mat: u64,
    peak_backlog: u64,
    peak_storage: u64,
    storage_integral: f64,
    gap_integral: f64,
    last_t: u64,
    accepted_total: u64,
    rejected_total: u64,
    retries: u64,
    physical: u64,
    stuck: u64,
    events: u64,
    outages: Vec<Outage>,
    series: Vec<Sample>,
}

/// Runs one simulation of `plan` under `w` with `seed`.
pub fn simulate(plan: &Plan, w: &Workload, seed: u64) -> RunMetrics {
    let station = |s: &super::config::Station| Server {
        mean_us: s.capacity_per_s.map_or(0.0, |c| 1e6 / c),
        latency_us: us(s.latency_ms / 1000.0),
        queue: VecDeque::new(),
        busy: false,
        served: 0,
        blocked: HashMap::new(),
        held: HashMap::new(),
    };
    let sim = Sim {
        w,
        plan,
        heap: BinaryHeap::new(),
        seq: 0,
        now: 0,
        end: us(w.end_s()),
        arrivals_end: us(w.duration_s),
        warmup: us(w.warmup_s),
        rng_arrival: Rng::new(stream_seed(seed, 1)),
        rng_service: Rng::new(stream_seed(seed, 2)),
        rng_ack: Rng::new(stream_seed(seed, 3)),
        rng_key: Rng::new(stream_seed(seed, 4)),
        next_arrival_k: 0,
        next_arrival_t: 0.0,
        servers: vec![
            station(&w.db),
            station(&w.broker),
            station(&w.relay),
            station(&w.cdc),
            station(&w.projector),
            station(&w.consumer),
            station(&w.journal),
        ],
        dep_up: [true, true, true],
        ops: Vec::new(),
        staged_list: Vec::new(),
        event_bytes: w.sizes.payload_bytes + w.sizes.metadata_bytes,
        pending_pub: 0,
        pending_mat: 0,
        gap_open: 0,
        storage: 0,
        peak_pub: 0,
        peak_mat: 0,
        peak_backlog: 0,
        peak_storage: 0,
        storage_integral: 0.0,
        gap_integral: 0.0,
        last_t: 0,
        accepted_total: 0,
        rejected_total: 0,
        retries: 0,
        physical: 0,
        stuck: 0,
        events: 0,
        outages: Vec::new(),
        series: Vec::new(),
    };
    sim.run(seed)
}

impl Sim<'_> {
    fn schedule(&mut self, t: u64, ev: Ev) {
        self.seq += 1;
        self.heap.push(Reverse((t, self.seq, ev)));
    }

    fn run(mut self, seed: u64) -> RunMetrics {
        self.schedule(0, Ev::Arrival);
        for w in &self.w.failures.broker_outages {
            self.schedule(us(w.start_s), Ev::Dep(DEP_BROKER as u8, false));
            self.schedule(us(w.end_s), Ev::Dep(DEP_BROKER as u8, true));
        }
        for w in &self.w.failures.db_outages {
            self.schedule(us(w.start_s), Ev::Dep(DEP_DB as u8, false));
            self.schedule(us(w.end_s), Ev::Dep(DEP_DB as u8, true));
        }
        for w in &self.w.failures.journal_outages {
            self.schedule(us(w.start_s), Ev::Dep(DEP_JOURNAL as u8, false));
            self.schedule(us(w.end_s), Ev::Dep(DEP_JOURNAL as u8, true));
        }
        self.schedule(0, Ev::Sample);
        if self.plan.resolver {
            self.schedule(us(self.w.resolver_interval_ms / 1000.0), Ev::ResolverTick);
        }
        while let Some(Reverse((t, _, ev))) = self.heap.pop() {
            if t > self.end {
                break;
            }
            self.advance_integrals(t);
            self.now = t;
            self.events += 1;
            match ev {
                Ev::Arrival => self.on_arrival(),
                Ev::Free(s) => {
                    self.servers[s as usize].busy = false;
                    self.try_start(s as usize);
                }
                Ev::Done(job) => self.on_done(job),
                Ev::Enqueue(s, job) => self.enqueue(s as usize, job),
                Ev::Dep(d, up) => self.on_dep(d as usize, up),
                Ev::ResolverTick => self.on_resolver_tick(),
                Ev::Sample => {
                    self.sample();
                    let next = self.now + us(self.w.sample_interval_ms / 1000.0);
                    if next <= self.end {
                        self.schedule(next, Ev::Sample);
                    }
                }
            }
        }
        self.advance_integrals(self.end);
        self.now = self.end;
        self.finish(seed)
    }

    fn advance_integrals(&mut self, t: u64) {
        if t > self.last_t {
            let dt = (t - self.last_t) as f64;
            self.storage_integral += self.storage as f64 * dt;
            self.gap_integral += self.gap_open as f64 * dt;
            self.last_t = t;
        }
    }

    // ------------------------------------------------------------------ arrivals

    fn on_arrival(&mut self) {
        let op = self.ops.len() as u32;
        self.ops.push(OpRec {
            arrival: self.now,
            accepted: None,
            p: None,
            d: None,
            n1: None,
            effects: 0,
            deliveries: 0,
            reject: Reject::None,
            committed: false,
            staged: false,
            releasing: false,
            jstored: false,
            jproj: false,
            jpub: false,
            dispatched: false,
            key: if self.w.aggregates > 1 {
                (self.rng_key.next_u64() % self.w.aggregates as u64) as u32
            } else {
                0
            },
        });
        let first = self.server_of(0);
        self.enqueue(
            first,
            Job {
                op,
                kind: Kind::Step(0),
                attempt: 0,
            },
        );

        let next = match self.w.arrival {
            Arrival::Constant { rate_per_s } => {
                self.next_arrival_k += 1;
                (self.next_arrival_k as f64 * 1e6 / rate_per_s).round()
            }
            Arrival::Poisson { rate_per_s } => {
                self.next_arrival_t += self.rng_arrival.exp(1e6 / rate_per_s);
                self.next_arrival_t.round()
            }
        } as u64;
        if next < self.arrivals_end {
            self.schedule(next.max(self.now), Ev::Arrival);
        }
    }

    fn server_of(&self, i: usize) -> usize {
        match self.plan.steps[i] {
            Step::ReadCheck | Step::DbCommit { .. } => DB,
            Step::Journal { .. } => JOURNAL,
            _ => BROKER,
        }
    }

    // ------------------------------------------------------------------ stations

    fn dep_ok(&self, srv: usize) -> bool {
        SERVER_DEP[srv].is_none_or(|d| self.dep_up[d])
    }

    fn enqueue(&mut self, srv: usize, job: Job) {
        if matches!(job.kind, Kind::Step(_)) && !self.dep_ok(srv) {
            self.fail(job.op, Reject::Unavailable);
            return;
        }
        self.servers[srv].queue.push_back(job);
        self.try_start(srv);
    }

    fn step_bytes(&self, step: Step) -> u64 {
        let b = self.event_bytes;
        match step {
            Step::DbCommit {
                outbox, history, ..
            } => b * (outbox as u64 + history as u64),
            Step::Append { .. } | Step::Stage | Step::Journal { .. } => b,
            _ => 0,
        }
    }

    fn try_start(&mut self, srv: usize) {
        loop {
            if self.servers[srv].busy {
                return;
            }
            let Some(&job) = self.servers[srv].queue.front() else {
                return;
            };
            if let Kind::Step(i) = job.kind {
                if !self.dep_ok(srv) {
                    self.servers[srv].queue.pop_front();
                    self.fail(job.op, Reject::Unavailable);
                    continue;
                }
                let waited = self.now - self.ops[job.op as usize].arrival;
                if self
                    .w
                    .request_timeout_ms
                    .is_some_and(|t| waited > us(t / 1000.0))
                {
                    self.servers[srv].queue.pop_front();
                    self.fail(job.op, Reject::Timeout);
                    continue;
                }
                let need = self.step_bytes(self.plan.steps[i as usize]);
                if need > 0
                    && self
                        .w
                        .storage_capacity_bytes
                        .is_some_and(|cap| self.storage + need > cap)
                {
                    self.servers[srv].queue.pop_front();
                    self.fail(job.op, Reject::Storage);
                    continue;
                }
            } else if !self.dep_ok(srv) {
                return; // worker paused until its dependency recovers
            } else {
                let key = self.ops[job.op as usize].key;
                if self.servers[srv]
                    .blocked
                    .get(&key)
                    .is_some_and(|&o| o != job.op)
                {
                    // Head-of-line: wait behind the retry of an earlier operation.
                    self.servers[srv].queue.pop_front();
                    self.servers[srv]
                        .held
                        .entry(key)
                        .or_default()
                        .push_back(job);
                    continue;
                }
            }
            self.servers[srv].queue.pop_front();
            let mean = self.servers[srv].mean_us;
            let service = if mean == 0.0 {
                0
            } else {
                match self.w.service_times {
                    ServiceDistribution::Deterministic => mean.round() as u64,
                    ServiceDistribution::Exponential => self.rng_service.exp(mean).round() as u64,
                }
            };
            let s = &mut self.servers[srv];
            s.busy = true;
            s.served += 1;
            let latency = s.latency_us;
            self.schedule(self.now + service, Ev::Free(srv as u8));
            self.schedule(self.now + service + latency, Ev::Done(job));
            return;
        }
    }

    fn fail(&mut self, op: u32, why: Reject) {
        let o = &mut self.ops[op as usize];
        if o.accepted.is_some() || o.reject != Reject::None {
            return; // post-commit step failed: recovery workers take over
        }
        o.reject = why;
        self.rejected_total += 1;
    }

    // ------------------------------------------------------------------ state changes

    fn flags(&self, op: u32) -> (bool, bool, bool) {
        let o = &self.ops[op as usize];
        let acc = o.accepted.is_some();
        (
            acc && o.p.is_none(),
            acc && o.d.is_none(),
            acc && (o.p.is_some() != o.d.is_some()),
        )
    }

    /// Applies a change to an operation and updates backlog/gap counters and recoveries.
    fn change(&mut self, op: u32, f: impl FnOnce(&mut OpRec, u64)) {
        let before = self.flags(op);
        let was_accepted = self.ops[op as usize].accepted.is_some();
        f(&mut self.ops[op as usize], self.now);
        let after = self.flags(op);
        let adj = |c: &mut u64, b: bool, a: bool| match (b, a) {
            (false, true) => *c += 1,
            (true, false) => *c -= 1,
            _ => {}
        };
        adj(&mut self.pending_pub, before.0, after.0);
        adj(&mut self.pending_mat, before.1, after.1);
        adj(&mut self.gap_open, before.2, after.2);
        if !was_accepted && self.ops[op as usize].accepted.is_some() {
            self.accepted_total += 1;
            for o in self.outages.iter_mut().filter(|o| o.active) {
                o.accepted_during += 1;
            }
        }
        self.peak_pub = self.peak_pub.max(self.pending_pub);
        self.peak_mat = self.peak_mat.max(self.pending_mat);
        let backlog = self.pending_pub + self.pending_mat;
        self.peak_backlog = self.peak_backlog.max(backlog);
        let now = self.now;
        for o in self.outages.iter_mut().filter(|o| o.active || o.awaiting) {
            o.peak = o.peak.max(backlog);
            if o.awaiting && backlog <= o.level + 1 {
                o.awaiting = false;
                o.recovered_at = Some(now);
            }
        }
    }

    fn storage_add(&mut self, b: u64) {
        self.storage += b;
        self.peak_storage = self.peak_storage.max(self.storage);
    }

    fn storage_sub(&mut self, b: u64) {
        self.storage -= b;
    }

    fn deliver(&mut self, op: u32) {
        self.physical += 1;
        self.enqueue(
            CONS,
            Job {
                op,
                kind: Kind::Consume,
                attempt: 0,
            },
        );
    }

    fn ack_lost(&mut self, p: f64) -> bool {
        p > 0.0 && self.rng_ack.f64() < p
    }

    fn retry_later(&mut self, srv: usize, job: Job) -> bool {
        if (job.attempt as u32) < self.w.retry.max_retries {
            if self.plan.ordered && srv != CONS {
                // Head-of-line: nothing on the same aggregate passes the retried job.
                let key = self.ops[job.op as usize].key;
                self.servers[srv].blocked.insert(key, job.op);
            }
            let t = self.now + us(self.w.retry.backoff_ms / 1000.0);
            self.schedule(
                t,
                Ev::Enqueue(
                    srv as u8,
                    Job {
                        attempt: job.attempt + 1,
                        ..job
                    },
                ),
            );
            true
        } else {
            false
        }
    }

    /// The retry of `op` is confirmed (or abandoned): jobs held behind it on its
    /// aggregate go back to the head of the queue, in their original order.
    fn unblock(&mut self, srv: usize, op: u32) {
        let key = self.ops[op as usize].key;
        if self.servers[srv].blocked.get(&key) != Some(&op) {
            return;
        }
        self.servers[srv].blocked.remove(&key);
        if let Some(held) = self.servers[srv].held.remove(&key) {
            for job in held.into_iter().rev() {
                self.servers[srv].queue.push_front(job);
            }
        }
        self.try_start(srv);
    }

    // ------------------------------------------------------------------ completions

    fn on_done(&mut self, job: Job) {
        let op = job.op;
        let b = self.event_bytes;
        match job.kind {
            Kind::Step(i) => {
                let i = i as usize;
                let is_commit = i == self.plan.commit_ix;
                match self.plan.steps[i] {
                    Step::ReadCheck => {}
                    Step::DbCommit {
                        effect,
                        outbox,
                        history,
                        ..
                    } => {
                        self.ops[op as usize].committed = true;
                        self.change(op, |o, t| {
                            if is_commit {
                                o.accepted = Some(t);
                            }
                            if effect {
                                o.d = Some(t);
                            }
                        });
                        if outbox {
                            self.storage_add(b);
                            if self.plan.relay {
                                self.enqueue(
                                    RELAY,
                                    Job {
                                        op,
                                        kind: Kind::Relay,
                                        attempt: 0,
                                    },
                                );
                            }
                        }
                        if history {
                            self.storage_add(b);
                            if self.plan.cdc {
                                self.enqueue(
                                    CDC,
                                    Job {
                                        op,
                                        kind: Kind::Cdc,
                                        attempt: 0,
                                    },
                                );
                            }
                        }
                    }
                    Step::Append { .. } => {
                        self.change(op, |o, t| {
                            if is_commit {
                                o.accepted = Some(t);
                            }
                            o.p.get_or_insert(t);
                        });
                        self.storage_add(b);
                        self.deliver(op);
                        if self.plan.projector {
                            self.enqueue(
                                PROJ,
                                Job {
                                    op,
                                    kind: Kind::Project,
                                    attempt: 0,
                                },
                            );
                        }
                    }
                    Step::Publish => {
                        self.change(op, |o, t| {
                            o.p.get_or_insert(t);
                        });
                        self.deliver(op);
                    }
                    Step::Stage => {
                        self.ops[op as usize].staged = true;
                        self.storage_add(b);
                        self.staged_list.push(op);
                    }
                    Step::Release => self.release(op),
                    // Runs only once the broker is up (a failed dispatch leaves the row to
                    // the relay); a row the relay already published is not sent again.
                    Step::Dispatch => {
                        if self.ops[op as usize].p.is_none() {
                            self.ops[op as usize].dispatched = true;
                            self.change(op, |o, t| {
                                o.p.get_or_insert(t);
                            });
                            self.deliver(op);
                        }
                    }
                    Step::Journal { .. } => {
                        if !self.ops[op as usize].jstored {
                            self.ops[op as usize].jstored = true;
                            self.change(op, |o, t| {
                                if is_commit {
                                    o.accepted = Some(t);
                                }
                            });
                            self.storage_add(b);
                            if self.plan.journal_projector {
                                self.enqueue(
                                    PROJ,
                                    Job {
                                        op,
                                        kind: Kind::JProject,
                                        attempt: 0,
                                    },
                                );
                            }
                            if self.plan.journal_relay && !self.plan.journal_relay_after_projection
                            {
                                self.enqueue(
                                    RELAY,
                                    Job {
                                        op,
                                        kind: Kind::JRelay,
                                        attempt: 0,
                                    },
                                );
                            }
                        }
                    }
                }
                if i + 1 < self.plan.steps.len() {
                    let next = self.server_of(i + 1);
                    self.enqueue(
                        next,
                        Job {
                            op,
                            kind: Kind::Step(i as u8 + 1),
                            attempt: 0,
                        },
                    );
                }
            }
            Kind::Relay | Kind::Cdc => {
                let (srv, expire) = if job.kind == Kind::Relay {
                    (RELAY, self.plan.outbox_cleanup)
                } else {
                    (CDC, self.plan.history_expiry)
                };
                if job.kind == Kind::Relay && self.ops[op as usize].dispatched {
                    // The handler's dispatch already sent and marked this row.
                    self.unblock(srv, op);
                    if expire {
                        self.storage_sub(b);
                    }
                    return;
                }
                self.change(op, |o, t| {
                    o.p.get_or_insert(t);
                });
                self.deliver(op);
                if self.ack_lost(self.w.failures.relay_ack_loss_probability) {
                    if self.retry_later(srv, job) {
                        self.retries += 1;
                    } else {
                        self.stuck += 1;
                        self.unblock(srv, op);
                    }
                } else {
                    self.unblock(srv, op);
                    if expire {
                        self.storage_sub(b);
                    }
                }
            }
            Kind::Project => {
                self.change(op, |o, t| {
                    o.d.get_or_insert(t);
                });
                if self.plan.log_expiry {
                    self.storage_sub(b);
                }
            }
            Kind::JProject => {
                self.ops[op as usize].jproj = true;
                self.change(op, |o, t| {
                    o.d.get_or_insert(t);
                });
                if self.plan.journal_relay && self.plan.journal_relay_after_projection {
                    self.enqueue(
                        RELAY,
                        Job {
                            op,
                            kind: Kind::JRelay,
                            attempt: 0,
                        },
                    );
                }
                self.maybe_expire_journal(op);
            }
            Kind::JRelay => {
                self.change(op, |o, t| {
                    o.p.get_or_insert(t);
                });
                self.deliver(op);
                if self.ack_lost(self.w.failures.relay_ack_loss_probability) {
                    if self.retry_later(RELAY, job) {
                        self.retries += 1;
                    } else {
                        self.stuck += 1;
                        self.unblock(RELAY, op);
                    }
                } else {
                    self.unblock(RELAY, op);
                    self.ops[op as usize].jpub = true;
                    self.maybe_expire_journal(op);
                }
            }
            Kind::Release => self.release(op),
            Kind::Consume => {
                let dedup = self.plan.dedup;
                {
                    let o = &mut self.ops[op as usize];
                    o.deliveries += 1;
                    if !(dedup && o.effects > 0) {
                        o.effects += 1;
                        o.n1.get_or_insert(self.now);
                    }
                }
                if self.ack_lost(self.w.failures.consumer_ack_loss_probability) {
                    self.retry_later(CONS, job);
                }
            }
        }
    }

    /// Expiry removes a journal entry only once it is both projected and published.
    fn maybe_expire_journal(&mut self, op: u32) {
        let o = &self.ops[op as usize];
        if self.plan.journal_expiry && o.jstored && o.jproj && o.jpub {
            self.ops[op as usize].jstored = false;
            self.storage_sub(self.event_bytes);
        }
    }

    fn release(&mut self, op: u32) {
        if !self.ops[op as usize].staged {
            return;
        }
        self.ops[op as usize].staged = false;
        self.storage_sub(self.event_bytes);
        self.change(op, |o, t| {
            o.p.get_or_insert(t);
        });
        self.deliver(op);
    }

    fn on_resolver_tick(&mut self) {
        let list = std::mem::take(&mut self.staged_list);
        // Ordered resolver: aggregates with an earlier undecided operation.
        let mut blocked = std::collections::HashSet::new();
        for op in list {
            let o = &self.ops[op as usize];
            if !o.staged || o.releasing {
                continue;
            }
            if blocked.contains(&o.key) {
                // Nothing passes an earlier undecided operation on the same aggregate.
                self.staged_list.push(op);
                continue;
            }
            if o.committed {
                self.ops[op as usize].releasing = true;
                self.enqueue(
                    BROKER,
                    Job {
                        op,
                        kind: Kind::Release,
                        attempt: 0,
                    },
                );
            } else if o.reject != Reject::None {
                // Fence the operation (no commit can follow) and discard its staged event.
                self.ops[op as usize].staged = false;
                self.storage_sub(self.event_bytes);
            } else {
                self.staged_list.push(op);
                if self.plan.ordered {
                    blocked.insert(self.ops[op as usize].key);
                }
            }
        }
        let next = self.now + us(self.w.resolver_interval_ms / 1000.0);
        if next <= self.end {
            self.schedule(next, Ev::ResolverTick);
        }
    }

    fn on_dep(&mut self, dep: usize, up: bool) {
        self.dep_up[dep] = up;
        let backlog = self.pending_pub + self.pending_mat;
        if up {
            let now = self.now;
            for o in self
                .outages
                .iter_mut()
                .filter(|o| o.active && o.resource == dep)
            {
                o.active = false;
                o.end = now;
                o.awaiting = true;
                if backlog <= o.level + 1 {
                    o.awaiting = false;
                    o.recovered_at = Some(now);
                }
            }
            for (srv, d) in SERVER_DEP.iter().enumerate() {
                if *d == Some(dep) {
                    self.try_start(srv);
                }
            }
        } else {
            self.outages.push(Outage {
                resource: dep,
                start: self.now,
                end: self.now,
                level: backlog,
                peak: backlog,
                accepted_during: 0,
                active: true,
                awaiting: false,
                recovered_at: None,
            });
            // Fail queued request-path work fast; workers keep their place in the queue.
            for (srv, d) in SERVER_DEP.iter().enumerate() {
                if *d != Some(dep) {
                    continue;
                }
                let queue = std::mem::take(&mut self.servers[srv].queue);
                for job in queue {
                    if matches!(job.kind, Kind::Step(_)) {
                        self.fail(job.op, Reject::Unavailable);
                    } else {
                        self.servers[srv].queue.push_back(job);
                    }
                }
            }
        }
    }

    fn sample(&mut self) {
        self.series.push(Sample {
            t_s: self.now as f64 / 1e6,
            publication_backlog: self.pending_pub,
            materialization_backlog: self.pending_mat,
            outstanding_gap: self.gap_open,
            storage_bytes: self.storage,
            accepted_total: self.accepted_total,
            rejected_total: self.rejected_total,
        });
    }

    // ------------------------------------------------------------------ results

    fn finish(self, seed: u64) -> RunMetrics {
        let ms = |a: u64, b: u64| (b.saturating_sub(a)) as f64 / 1000.0;
        let measured: Vec<&OpRec> = self
            .ops
            .iter()
            .filter(|o| o.arrival >= self.warmup)
            .collect();
        let offered = measured.len() as u64;
        let mut rejected = Rejections::default();
        let (mut acc_lat, mut conv, mut pub_lag, mut mat_lag, mut gap) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut unfinished = Unfinished::default();
        let (mut accepted, mut dup_deliveries, mut dup_effects) = (0u64, 0u64, 0u64);
        for o in &measured {
            match o.reject {
                Reject::Unavailable => rejected.unavailable += 1,
                Reject::Timeout => rejected.timeout += 1,
                Reject::Storage => rejected.storage_full += 1,
                Reject::None => {}
            }
            dup_deliveries += o.deliveries.saturating_sub(1) as u64;
            dup_effects += o.effects.saturating_sub(1) as u64;
            let Some(a) = o.accepted else { continue };
            accepted += 1;
            acc_lat.push(ms(o.arrival, a));
            if let Some(p) = o.p {
                pub_lag.push(ms(a, p));
            } else {
                unfinished.unpublished += 1;
            }
            if let Some(d) = o.d {
                mat_lag.push(ms(a, d));
            } else {
                unfinished.unmaterialized += 1;
            }
            if o.n1.is_none() {
                unfinished.unconsumed += 1;
            }
            if let (Some(p), Some(d)) = (o.p, o.d) {
                gap.push(ms(p.min(d), p.max(d)));
            }
            match (o.p, o.d, o.n1) {
                (Some(p), Some(d), Some(n)) => conv.push(ms(o.arrival, p.max(d).max(n))),
                _ => unfinished.not_converged += 1,
            }
        }
        let window_s = self.w.duration_s - self.w.warmup_s;
        let c = &self.w.costs;
        let served = |i: usize| self.servers[i].served as f64;
        let cost = c.per_db_op * (served(DB) + served(PROJ))
            + c.per_broker_op * (served(BROKER) + served(RELAY) + served(CDC))
            + c.per_worker_op * (served(RELAY) + served(CDC) + served(PROJ))
            + c.per_consumer_op * served(CONS)
            + c.per_journal_op * served(JOURNAL)
            + c.per_gb_hour_storage * self.storage_integral / 1e9 / 3.6e9;
        let end_us = self.end.max(1) as f64;
        let recoveries = self
            .outages
            .iter()
            .map(|o| {
                let status = match o.recovered_at {
                    Some(t) if t <= self.arrivals_end => RecoveryStatus::Recovered,
                    Some(_) => RecoveryStatus::RecoveredAfterArrivalsStopped,
                    None => RecoveryStatus::NotRecovered,
                };
                Recovery {
                    resource: match o.resource {
                        DEP_DB => "database",
                        DEP_BROKER => "broker",
                        _ => "journal",
                    }
                    .into(),
                    start_s: o.start as f64 / 1e6,
                    end_s: o.end as f64 / 1e6,
                    accepted_during_outage: o.accepted_during,
                    backlog_at_start: o.level,
                    peak_backlog: o.peak,
                    status,
                    recovery_s: o.recovered_at.map(|t| (t - o.end) as f64 / 1e6),
                }
            })
            .collect();
        RunMetrics {
            seed,
            offered,
            accepted,
            acceptance_rate: if offered == 0 {
                0.0
            } else {
                accepted as f64 / offered as f64
            },
            accepted_throughput_per_s: accepted as f64 / window_s,
            rejected,
            acceptance_latency_ms: Percentiles::from_samples(acc_lat),
            convergence_latency_ms: Percentiles::from_samples(conv),
            publication_lag_ms: Percentiles::from_samples(pub_lag),
            materialization_lag_ms: Percentiles::from_samples(mat_lag),
            consistency_gap_ms: Percentiles::from_samples(gap),
            peak_publication_backlog: self.peak_pub,
            peak_materialization_backlog: self.peak_mat,
            peak_backlog: self.peak_backlog,
            avg_outstanding_gap_ops: self.gap_integral / end_us,
            peak_storage_bytes: self.peak_storage,
            avg_storage_bytes: self.storage_integral / end_us,
            retries: self.retries,
            physical_publications: self.physical,
            duplicate_deliveries: dup_deliveries,
            duplicate_effects: dup_effects,
            stuck_events: self.stuck,
            recoveries,
            unfinished,
            cost,
            events_processed: self.events,
            series: self.series,
        }
    }
}
