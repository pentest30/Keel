//! The failures of a step follow the same rules for every step (slice 0b of
//! `docs/superpowers/specs/2026-12-23-declarative-primitives-design.md`):
//!
//! - a call can fail whenever its store can, even when it would write nothing;
//! - the response of what a commit or a send wrote can be lost, whatever it wrote;
//! - a relay that does not look at the broker's answer marks what it would have marked.
//!
//! They are checked on the reachable states of the reference designs, not on examples.

use keel::catalog;
use keel::explore::explore;
use keel::hypotheses::Hypothesis;
use keel::model::{HandlerStatus, Row, State, Transition, successors};
use keel::protocol::{Dedup, Protocol, Step, Worker};
use keel::spec::{Authority, Problem};

/// How many states of each graph are read, breadth first.
const STATES: usize = 1_500;

/// Every failure on, with or without the hypotheses.
fn worst(scenario: &str, assumed: bool) -> Problem {
    let mut p = catalog::scenario(scenario).unwrap();
    p.failures.max_crashes = 1;
    p.failures.client_retries = true;
    p.failures.lost_acks = true;
    p.failures.db_rollback = true;
    p.failures.broker_unavailable = true;
    p.failures.journal_unavailable = true;
    if !assumed {
        p.assumes.clear();
    }
    p
}

/// The reference designs, and the ones where a relay does not wait for the broker.
fn designs() -> Vec<Protocol> {
    let mut out = catalog::all();
    for mut d in catalog::all() {
        let mut changed = false;
        for w in &mut d.workers {
            if let Worker::OutboxRelay { unconfirmed, .. } = w {
                *unconfirmed = true;
                changed = true;
            }
        }
        if changed {
            d.id += " (unconfirmed)";
            out.push(d);
        }
    }
    out
}

/// What a rule says of one step: the design, the state, the operation, its step and that
/// operation's transitions. A text reports what breaks the rule.
type Check<'a> = dyn Fn(&Protocol, &State, usize, Step, &[&Transition]) -> Option<String> + 'a;

/// Calls `check` with every state read, the operation whose handler runs in it, its step
/// and the transitions of that operation. Returns what `check` reports, once per design.
fn on_every_step(p: &Problem, designs: &[Protocol], check: &Check) -> (usize, Vec<String>) {
    let (mut checked, mut found) = (0, Vec::new());
    for d in designs {
        let g = explore(p, d, STATES);
        let mut first = None;
        for s in &g.states {
            let all = successors(p, d, s);
            for e in 0..s.volatile.len() {
                if s.volatile[e].status != HandlerStatus::Running {
                    continue;
                }
                let step = d.steps[s.volatile[e].pc as usize];
                let name = format!("op{}: ", e + 1);
                let own: Vec<&Transition> =
                    all.iter().filter(|t| t.label.starts_with(&name)).collect();
                checked += 1;
                if first.is_none() {
                    first = check(d, s, e, step, &own);
                }
            }
        }
        found.extend(first.map(|x| format!("{}: {x}", d.id)));
    }
    (checked, found)
}

/// Same state but for the handler of `e`, which stopped on an error.
fn failed_like(t: &State, like: &State, e: usize) -> bool {
    let mut t = t.clone();
    let failed = t.volatile[e].status == HandlerStatus::Failed;
    t.volatile[e] = like.volatile[e];
    failed && t == *like
}

#[test]
fn a_call_can_fail_whenever_its_store_can() {
    // Without the hypotheses a response can be lost, so a retry finds its entry already there.
    for (scenario, assumed) in ["db-first", "journal", "ordered-db-first"]
        .into_iter()
        .flat_map(|s| [(s, true), (s, false)])
    {
        let p = worst(scenario, assumed);
        let (checked, found) = on_every_step(&p, &designs(), &|_, s, e, step, own| {
            // A DISPATCH that fails goes on, which its own test covers.
            if step == Step::Dispatch || own.iter().any(|t| failed_like(&t.next, s, e)) {
                return None;
            }
            let labels: Vec<&str> = own.iter().map(|t| t.label.as_str()).collect();
            Some(format!("{step:?} cannot fail: {labels:?}"))
        });
        assert!(checked > 1_000, "{checked}");
        assert!(
            found.is_empty(),
            "{scenario}, assumed {assumed}:\n{}",
            found.join("\n")
        );
    }
}

/// The store a step calls.
fn store(d: &Protocol, step: Step) -> Authority {
    match step {
        Step::ReadCheck => d.authority,
        Step::DbCommit { .. } => Authority::Database,
        Step::Journal { .. } => Authority::Journal,
        Step::Append { .. } | Step::Publish | Step::Stage | Step::Release | Step::Dispatch => {
            Authority::Broker
        }
    }
}

#[test]
fn a_call_does_not_fail_when_its_store_cannot() {
    for on in [
        None,
        Some(Authority::Database),
        Some(Authority::Broker),
        Some(Authority::Journal),
    ] {
        let mut p = worst("journal", true);
        p.failures.db_rollback = on == Some(Authority::Database);
        p.failures.broker_unavailable = on == Some(Authority::Broker);
        p.failures.journal_unavailable = on == Some(Authority::Journal);
        let (checked, found) = on_every_step(&p, &designs(), &|d, s, e, step, own| {
            own.iter()
                .find(|t| !t.fair && failed_like(&t.next, s, e) && Some(store(d, step)) != on)
                .map(|t| format!("{step:?}: {}", t.label))
        });
        assert!(checked > 1_000, "{checked}");
        assert!(found.is_empty(), "{on:?} down:\n{}", found.join("\n"));
    }
}

/// Each store fails with its own switch: the database for a commit, the authority for a
/// read, the broker for a send, the journal for its appends.
#[test]
fn a_read_fails_with_the_store_of_the_authority() {
    let reads = |p: &Problem, d: &Protocol| {
        let s = State::initial(p);
        successors(p, d, &s)
            .iter()
            .any(|t| t.label.starts_with("op1: AUTHORIZE fails"))
    };
    let mut d = catalog::get("outbox").unwrap();
    d.steps.insert(0, Step::ReadCheck);
    for authority in [Authority::Database, Authority::Broker, Authority::Journal] {
        d.authority = authority;
        for on in [Authority::Database, Authority::Broker, Authority::Journal] {
            let mut p = catalog::scenario("db-first").unwrap();
            p.failures.db_rollback = on == Authority::Database;
            p.failures.broker_unavailable = on == Authority::Broker;
            p.failures.journal_unavailable = on == Authority::Journal;
            assert_eq!(
                reads(&p, &d),
                on == authority,
                "{authority:?} read, {on:?} down"
            );
        }
    }
}

#[test]
fn the_response_of_whatever_was_written_can_be_lost() {
    for scenario in ["db-first", "journal", "ordered-db-first"] {
        let p = worst(scenario, false);
        let (checked, found) = on_every_step(&p, &designs(), &|_, s, e, step, own| {
            if matches!(step, Step::ReadCheck | Step::Dispatch) {
                return None;
            }
            own.iter()
                .filter(|t| {
                    // A worker's step on the same operation leaves the handler where it is.
                    if t.next.volatile[e] == s.volatile[e] {
                        return false;
                    }
                    let status = t.next.volatile[e].status;
                    let goes_on =
                        matches!(status, HandlerStatus::Running | HandlerStatus::Completed);
                    goes_on && t.next.durable != s.durable
                })
                .find(|t| !own.iter().any(|l| failed_like(&l.next, &t.next, e)))
                .map(|t| format!("{step:?}: no lost response for: {}", t.label))
        });
        assert!(checked > 1_000, "{checked}");
        assert!(found.is_empty(), "{scenario}:\n{}", found.join("\n"));
    }
}

/// A relay that waits for no confirmation, and whose mark covers a range: the broker drops
/// the message, and the whole range is marked sent.
#[test]
fn a_dropped_message_marks_the_same_range_as_a_sent_one() {
    let mut p = worst("db-first", true);
    // Both operations fit in the stock, so two rows can be pending at once.
    p.domain.quantities = vec![30, 30];
    let mut d = catalog::get("outbox").unwrap();
    d.dedup = Dedup::Atomic;
    // A step in which the broker drops op1's message, and op2's row is marked sent too.
    let both_marked_none_sent = |p: &Problem, d: &Protocol| {
        let g = explore(p, d, 200_000);
        assert!(g.complete);
        g.states.iter().any(|s| {
            let all = |s: &State, row| {
                s.durable
                    .iter()
                    .all(|x| x.outbox == row && x.published == 0)
            };
            all(s, Row::Pending) && successors(p, d, s).iter().any(|t| all(&t.next, Row::Sent))
        })
    };
    let unconfirmed = |d: &Protocol| {
        let mut d = d.clone();
        for w in &mut d.workers {
            if let Worker::OutboxRelay { unconfirmed, .. } = w {
                *unconfirmed = true;
            }
        }
        d
    };
    assert!(!both_marked_none_sent(&p, &unconfirmed(&d)), "asserted");
    p.assumes.remove(&Hypothesis::RelayMarksOnlySentRows);
    assert!(!both_marked_none_sent(&p, &d), "a relay that waits");
    assert!(both_marked_none_sent(&p, &unconfirmed(&d)));
}

/// The default budget was raised with these traces: at 500,000 states it cut graphs that
/// finished without them, one of which decides INV-01, INV-02 and INV-07 of its design.
#[test]
fn the_default_budget_finishes_the_graphs_it_was_chosen_for() {
    let append = Hypothesis::AppendDedupUnbounded;
    for (scenario, design, without) in [
        (
            "ordered-db-first",
            "event-sourcing-journal-unguarded",
            Some(append),
        ),
        // The largest: every hypothesis withdrawn.
        (
            "converging-idempotent",
            "listen-to-yourself-unchecked",
            None,
        ),
    ] {
        let mut p = catalog::scenario(scenario).unwrap();
        match without {
            Some(h) => assert!(p.assumes.remove(&h), "{scenario} asserts it"),
            None => p.assumes.clear(),
        }
        let g = explore(&p, &catalog::get(design).unwrap(), p.limits.max_states);
        assert!(
            g.complete,
            "{design} on {scenario}: {} states",
            g.states.len()
        );
        assert!(g.states.len() > 500_000, "{design}: {}", g.states.len());
    }
}

/// A relay whose mark covers a range: each other row in turn, sent then dropped. The
/// declarative version lists an outcome with its failures, then the next one.
#[test]
fn a_ranged_mark_lists_each_row_with_its_failures() {
    let mut p = worst("db-first", true);
    p.domain.quantities = vec![10, 10, 10];
    p.assumes.remove(&Hypothesis::RelayMarksOnlySentRows);
    let mut d = catalog::get("outbox").unwrap();
    for w in &mut d.workers {
        if let Worker::OutboxRelay { unconfirmed, .. } = w {
            *unconfirmed = true;
        }
    }
    let g = explore(&p, &d, 50_000);
    let pending = |s: &&State| s.durable.iter().all(|x| x.outbox == Row::Pending);
    let s = g.states.iter().find(pending).expect("three pending rows");
    let found: Vec<(&str, &str)> = successors(&p, &d, s)
        .iter()
        .filter(|t| t.label.starts_with("op1: ") && t.label.contains("the range it marks sent"))
        .map(|t| {
            let row = if t.label.contains("op2's row") {
                "op2"
            } else {
                "op3"
            };
            let what = if t.label.contains("ACK received") {
                "sent"
            } else {
                "dropped"
            };
            (row, what)
        })
        .collect();
    assert_eq!(
        found,
        [
            ("op2", "sent"),
            ("op2", "dropped"),
            ("op3", "sent"),
            ("op3", "dropped")
        ]
    );
}
