//! `keel_schema`: the shapes of the JSON documents Keel reads, for a model writing them.
//!
//! Enumerations, defaults, examples, required capabilities and the properties each
//! requirement enables are derived from the code; only the explanations are written here.

use crate::catalog;
use crate::protocol::{Dedup, Protocol, Step, Worker};
use crate::sim::config::{PRESETS, preset};
use crate::sim::stats::MetricId;
use crate::spec::{Authority, Capability, FailureModel, Limits, Problem, Tri};
use crate::synthesis::{step_code, worker_code};
use crate::verify::{PropId, properties_for};
use serde_json::{Map, Value, json};

pub const PARTS: [&str; 8] = [
    "all",
    "problem",
    "protocol",
    "evidence",
    "properties",
    "verdicts",
    "candidate_ids",
    "workload",
];

/// A part of the description and the function that builds it.
type Part = (&'static str, fn() -> Value);
/// A problem switch and how to turn it on.
type Toggle = (&'static str, fn(&mut Problem));

pub fn describe(part: &str) -> Result<Value, String> {
    if !PARTS.contains(&part) {
        return Err(format!(
            "unknown part '{part}'; one of {}",
            PARTS.join(", ")
        ));
    }
    let builders: [Part; 7] = [
        ("problem", problem),
        ("protocol", protocol),
        ("evidence", evidence),
        ("properties", properties),
        ("verdicts", verdicts),
        ("candidate_ids", candidate_ids),
        ("workload", workload),
    ];
    let out: Map<String, Value> = builders
        .iter()
        .filter(|(name, _)| part == "all" || part == *name)
        .map(|(name, build)| (name.to_string(), build()))
        .collect();
    Ok(Value::Object(out))
}

fn name_of<T: serde::Serialize>(x: &T) -> String {
    serde_json::to_value(x)
        .ok()
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_default()
}

fn capability_meaning(c: Capability) -> &'static str {
    match c {
        Capability::AtomicLocalTransaction => {
            "Several local writes (and an invariant check) commit atomically in the database."
        }
        Capability::DurableBrokerLog => {
            "The broker keeps a durable, replayable log and deduplicates appends by operation id."
        }
        Capability::ConditionalAppend => {
            "An append succeeds only if an expected version / invariant guard still holds."
        }
        Capability::DurableStaging => {
            "The broker can durably hold a message invisible until it is released."
        }
        Capability::CommittedChangeHistory => {
            "The database exposes retained, ordered committed change history (CDC)."
        }
        Capability::AtomicDeduplication => {
            "The consumer records the event's operation id and applies the business effect in one atomic step."
        }
        Capability::DurableJournal => {
            "An independent durable journal: appends are durable, deduplicated by operation id, ordered per aggregate, with an expected-version guard."
        }
    }
}

fn requirement_meaning(name: &str) -> &'static str {
    match name {
        "db_first_visibility" => {
            "The database effect is committed before the event becomes visible."
        }
        "at_most_once_effect" => "The consumer applies each event's business effect at most once.",
        "eventual_publication" => "Every authorized decision is eventually published.",
        "eventual_materialization" => {
            "Every authorized decision eventually reaches the database, and the gap stays recoverable meanwhile."
        }
        "eventual_consumer_effect" => {
            "The consumer eventually applies every authorized decision at least once."
        }
        "per_key_order" => {
            "Events of one aggregate become visible, and are applied, in the order their decisions were authorized (every physical copy included)."
        }
        "per_key_convergence" => {
            "The newest event of each aggregate is eventually the last one applied (an order-sensitive consumer converges)."
        }
        "broker_holds_confirmed" => {
            "A message the broker confirmed stays held by the broker until a consumer takes it (no broker restart drops it). Decided by the premise broker_keeps_accepted, which Keel does not model."
        }
        _ => "",
    }
}

/// Properties each requirement (or failure switch) adds to the always-checked ones.
fn enabled_by() -> (Vec<PropId>, Vec<(String, Vec<PropId>)>) {
    let mut base = catalog::db_first_problem();
    let r = &mut base.requirements;
    r.db_first_visibility = false;
    r.at_most_once_effect = false;
    r.eventual_publication = false;
    r.eventual_materialization = false;
    r.eventual_consumer_effect = false;
    r.per_key_order = false;
    r.per_key_convergence = false;
    r.broker_holds_confirmed = false;
    base.failures.append_dedup_window = false;
    let always = properties_for(&base);
    let toggles: [Toggle; 9] = [
        ("requirements.db_first_visibility", |p| {
            p.requirements.db_first_visibility = true
        }),
        ("requirements.at_most_once_effect", |p| {
            p.requirements.at_most_once_effect = true
        }),
        ("requirements.eventual_publication", |p| {
            p.requirements.eventual_publication = true
        }),
        ("requirements.eventual_materialization", |p| {
            p.requirements.eventual_materialization = true
        }),
        ("requirements.eventual_consumer_effect", |p| {
            p.requirements.eventual_consumer_effect = true
        }),
        ("requirements.per_key_order", |p| {
            p.requirements.per_key_order = true
        }),
        ("requirements.per_key_convergence", |p| {
            p.requirements.per_key_convergence = true
        }),
        ("requirements.broker_holds_confirmed", |p| {
            p.requirements.broker_holds_confirmed = true
        }),
        ("failures.append_dedup_window", |p| {
            p.failures.append_dedup_window = true
        }),
    ];
    let added = toggles
        .iter()
        .map(|(name, set)| {
            let mut p = base.clone();
            set(&mut p);
            let extra = properties_for(&p)
                .into_iter()
                .filter(|x| !always.contains(x))
                .collect();
            (name.to_string(), extra)
        })
        .collect();
    (always, added)
}

fn codes(ps: &[PropId]) -> Vec<&'static str> {
    ps.iter().map(|p| p.code()).collect()
}

fn problem() -> Value {
    let (_, added) = enabled_by();
    let enables = |field: &str| -> Vec<&'static str> {
        added
            .iter()
            .find(|(n, _)| n == &format!("requirements.{field}"))
            .map(|(_, ps)| codes(ps))
            .unwrap_or_default()
    };
    let requirements: Vec<Value> = [
        ("db_first_visibility", true),
        ("at_most_once_effect", true),
        ("eventual_publication", true),
        ("eventual_materialization", true),
        ("eventual_consumer_effect", true),
        ("per_key_order", false),
        ("per_key_convergence", false),
        ("broker_holds_confirmed", false),
    ]
    .iter()
    .map(|(name, required)| {
        json!({
            "name": name,
            "type": "boolean",
            "required": required,
            "meaning": requirement_meaning(name),
            "enables": enables(name),
        })
    })
    .collect();
    let f = FailureModel::default();
    let l = Limits::default();
    json!({
        "about": "A keel.problem/0.1 document: where the decision may be committed, what the infrastructure guarantees, what must hold, the finite domain explored and the failures injected. Unknown fields are rejected.",
        "fields": {
            "schema": "\"keel.problem/0.1\". Optional over MCP (filled in when absent).",
            "name": "Free text. Optional over MCP.",
            "allowed_authorities": "Non-empty array of authorities (below): where the authoritative business decision may be committed.",
            "capabilities": "Object {capability: \"yes\" | \"no\" | \"unknown\"}. A missing capability is \"unknown\". Keel never assumes one: a design needing an unknown capability is CONDITIONAL, one needing a \"no\" capability is REJECTED. Start from unknown, as the example does; declare yes or no only with evidence.",
            "requirements": "Object of booleans (below). The first five are required.",
            "domain": "The finite business domain explored (below).",
            "failures": "Optional; the failures injected (below, with defaults).",
            "limits": "Optional; exploration and search budgets (below, with defaults).",
            "evidence": "Optional; what supports each fact of the problem (keel_schema part=evidence). A source for a hypothesis (evidence[\"assumes.<name>\"]) is what keel_verify's main verdict needs: a property is VERIFIED only when each hypothesis it may need has one.",
            "assumes": "Optional array of hypothesis names (below), including single_instance(<component>) for any component (handler, outbox_relay, outbox_cleanup, projector, log_expiry, history_relay, history_expiry, resolver, journal_projector, journal_relay, journal_expiry, consumer). Each one excludes traces the system could take; without it Keel takes the worst case. A modeled hypothesis, left out, adds those traces to the model (a design that needs it is REJECTED with a counterexample). An unmodeled one, left out, makes the properties it affects UNKNOWN wherever the model finds no violation; single_instance is unmodeled: Keel runs one instance of each component. keel_verify's main verdict does not read this list: it asserts every hypothesis, withdraws each in turn (and each pair of modeled ones), and asks the sources (evidence, contradicted_by) about every hypothesis a property may need. The list is what keel_synthesize, keel_repair and keel_ablate's columns rest on.",
            "exceptions": "Optional array of {\"property\": property id, \"behavior\": relay_gives_up | relay_unconfirmed | expiry_before_done | consumer_acks_failures | relay_skips_aged, \"description\": text, optional, \"sources\": [evidence items]}: documented exceptions, traces a property accepts (a library that gives up after N retries, or deletes failed records after a delay, and says so). Keel checks that property on the system without the behavior, so a known cause no longer hides the others; the behavior stays for every other property. The verdict lists the exceptions applied; one without sources is a premise without a source (CONDITIONAL at best). relay_gives_up: an outbox relay with gives_up stops retrying a row. relay_unconfirmed: an outbox relay with unconfirmed counts a dropped message as sent. expiry_before_done: an expiry worker without its condition deletes a record not yet sent, projected or published. consumer_acks_failures: the consumer acknowledges a failed delivery. relay_skips_aged: an outbox relay with skips_aged leaves an aged row out of its read and never sends it. Only these five, which lose work, can be excepted: validation refuses any other name (a hypothesis, a component, a retry or redelivery mechanism). A liveness counterexample found with exceptions lists in `until` the excepted behaviors that would end it in the real system.",
            "contradicted_by": "Optional object {hypothesis name: [evidence items]}: hypotheses the sources contradict (a case sentence, file:line, a documentation URL), with what contradicts each. keel_verify REJECTS a property that needs one (with the trace it excluded), and gives UNKNOWN when the contradicted hypothesis is not modeled. A contradicted hypothesis cannot be asserted in assumes nor have a source in evidence.",
        },
        "hypotheses": crate::hypotheses::Hypothesis::ALL.iter().map(|h| json!({
            "name": h.key(),
            "statement": h.statement(),
            "modeled": h.modeled(),
            "without_it": h.worst_case(),
            "affects": h.affects().iter().map(|x| x.code()).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "authorities": Authority::ALL.iter().map(|a| json!({
            "value": name_of(a),
            "label": a.label(),
            "commit_point": match a {
                Authority::Database => "a db_commit step",
                Authority::Broker => "an append step",
                Authority::Journal => "a journal step",
            },
        })).collect::<Vec<_>>(),
        "capabilities": Capability::ALL.iter().map(|c| json!({
            "name": name_of(c),
            "label": c.label(),
            "meaning": capability_meaning(*c),
        })).collect::<Vec<_>>(),
        "requirements": requirements,
        "domain": [
            {"name": "stock", "type": "integer 0..255", "required": true, "meaning": "Units available on each aggregate (e.g. stock)."},
            {"name": "stock_max", "type": "integer 0..255", "required": false, "meaning": "Makes the initial stock any value from stock to stock_max (at most 32 values), each explored: a verdict that depends on the stock, such as a replayed debit refused below twice the amount and accepted above, then covers every regime. Costs one exploration per value."},
            {"name": "quantities", "type": "array of 1 to 3 integers >= 1", "required": true, "meaning": "Units requested by each concurrent operation: one entry per operation (op1, op2, ...)."},
            {"name": "keys", "type": "array of integers 0..2, one per operation", "required": false, "meaning": "Aggregate targeted by each operation; capacity and ordering apply per aggregate. Omit for a single aggregate."},
        ],
        "failures": [
            {"name": "max_crashes", "type": "integer 0..3", "default": f.max_crashes, "meaning": "Crashes per run (volatile state lost, durable state kept): of the application, or of a relay or consumer between a send and its record."},
            {"name": "client_retries", "type": "boolean", "default": f.client_retries, "meaning": "Clients may retry a failed request with the same operation id."},
            {"name": "lost_acks", "type": "boolean", "default": f.lost_acks, "meaning": "A send can succeed without its sender recording it, with no crash, so it is sent again: the acknowledgement is lost, or the write that records the send fails, also when the transport has no acknowledgement (a file drop). Applies to relays (the row is re-sent) and consumers (the copy is redelivered). A crash between a send and its record does the same even with this off, within max_crashes; turn both off only if every send is recorded atomically with it."},
            {"name": "db_rollback", "type": "boolean", "default": f.db_rollback, "meaning": "A local database transaction can fail and roll back: the request's commit or its read, or a consumer's effect. What a db_commit with swallows_errors and a consumer with acks_failures lose."},
            {"name": "broker_unavailable", "type": "boolean", "default": f.broker_unavailable, "meaning": "The broker can be temporarily unavailable: a send on the request path fails, and an outbox_relay with gives_up or unconfirmed loses rows."},
            {"name": "journal_unavailable", "type": "boolean", "default": f.journal_unavailable, "meaning": "An independent journal can be temporarily unavailable to the request path."},
            {"name": "dedup_expiry", "type": "boolean", "default": f.dedup_expiry, "meaning": "Consumer dedup records can expire while copies can still be redelivered."},
            {"name": "append_dedup_window", "type": "boolean", "default": f.append_dedup_window, "meaning": "Broker and journal appends are deduplicated only within a window: a late client retry is a new append (enables INV-11, INV-12)."},
        ],
        "limits": [
            {"name": "max_states", "type": "integer >= 1", "default": l.max_states, "meaning": "State budget per candidate model; beyond it the verdict is INCONCLUSIVE."},
            {"name": "max_steps", "type": "integer 1..4", "default": l.max_steps, "meaning": "Request-path steps per synthesized candidate (keel_synthesize, keel_compare)."},
            {"name": "max_candidates", "type": "integer", "default": l.max_candidates, "meaning": "Candidates verified per synthesis; beyond it the search is truncated."},
            {"name": "explore_product", "type": "boolean", "default": l.explore_product, "meaning": "Explore independent aggregates together instead of separately (same verdicts, more states)."},
        ],
        "example": example_problem(),
    })
}

/// The example problem: the db-first scenario with its capabilities unknown, as a model of
/// a running system starts them (each yes or no needs evidence).
fn example_problem() -> Problem {
    let mut p = catalog::db_first_problem();
    for v in p.capabilities.values_mut() {
        *v = Tri::Unknown;
    }
    // Nothing asserted: the worst case, as a model of a running system starts.
    p.assumes.clear();
    p
}

fn needs(steps: Vec<Step>, workers: Vec<Worker>, dedup: Dedup) -> Vec<String> {
    let p = Protocol {
        id: String::new(),
        name: String::new(),
        pattern: None,
        authority: Authority::Database,
        steps,
        workers,
        dedup,
        acks_failures: false,
        batched: Vec::new(),
        outside_model: Vec::new(),
        description: String::new(),
        evidence: Default::default(),
    };
    p.required_capabilities().keys().map(name_of).collect()
}

fn step_entry(example: Step, fields: Value, meaning: &str) -> Value {
    json!({
        "primitive": serde_json::to_value(example).unwrap()["primitive"],
        "fields": fields,
        "meaning": meaning,
        "example": example,
        "example_needs": needs(vec![example], vec![], Dedup::None),
    })
}

fn worker_entry(example: Worker, fields: Value, meaning: &str) -> Value {
    json!({
        "worker": serde_json::to_value(example).unwrap()["worker"],
        "fields": fields,
        "meaning": meaning,
        "example": example,
        "example_needs": needs(vec![], vec![example], Dedup::None),
    })
}

fn protocol() -> Value {
    let flag = |m: &str| json!({"type": "boolean", "required": true, "meaning": m});
    let opt =
        |m: &str| json!({"type": "boolean", "required": false, "default": false, "meaning": m});
    let steps = vec![
        step_entry(
            Step::ReadCheck,
            json!({}),
            "AUTHORIZE outside any transaction: read the authoritative state and remember the verdict in memory (check-then-act; not concurrency-safe on its own). Only meaningful first, before a commit point that does not re-check.",
        ),
        step_entry(
            Step::DbCommit {
                check: true,
                effect: true,
                outbox: true,
                history: false,
                swallows_errors: false,
            },
            json!({
                "check": flag("Re-validate the domain invariant inside the transaction."),
                "effect": flag("Write the business effect D(e)."),
                "outbox": flag("Write a durable outbox record, read by an outbox_relay worker."),
                "history": flag("Make the change visible in committed change history (CDC), read by a history_relay worker."),
                "swallows_errors": opt("Weaker than a commit should be, never synthesized: the handler catches a failure inside the transaction and goes on, so the writes made before it commit (an outbox row without its effect, for example)."),
            }),
            "DB_COMMIT: one local transaction (an atomicity boundary). The commit point under database authority.",
        ),
        step_entry(
            Step::Append { guard: true },
            json!({"guard": flag("Conditional append: the expected version is re-validated atomically with the append.")}),
            "APPEND the event to the broker log, making it visible. The commit point under broker authority.",
        ),
        step_entry(
            Step::Publish,
            json!({}),
            "Direct publish with no durable recovery record (a dual write).",
        ),
        step_entry(
            Step::Stage,
            json!({}),
            "STAGE: durably hold the event in the broker, invisible to consumers.",
        ),
        step_entry(
            Step::Release,
            json!({}),
            "RELEASE a staged event (make it visible), only with commit evidence.",
        ),
        step_entry(
            Step::Journal { guard: true },
            json!({"guard": flag("Expected-version append on the aggregate's journal stream.")}),
            "APPEND the decision to an independent durable journal (not visible to consumers). The commit point under journal authority.",
        ),
        step_entry(
            Step::Dispatch,
            json!({}),
            "DISPATCH: the handler sends its own outbox row right after the commit, outside any batch, and marks it sent on ACK (an immediate publish, a ClearOutbox call). Needs an earlier db_commit with outbox = true. A failed dispatch leaves the row pending for the relay and the handler still answers success; a crash during it leaves the client without an answer; the relay may send the row the dispatch is sending, so the message can go out twice. Never synthesized: it trades latency, it fixes nothing.",
        ),
    ];
    let relay_fields = json!({
        "ordered": opt("Rows of one aggregate are relayed in commit order (head-of-line)."),
        "positional": opt("Progress is one recorded position per aggregate; after a lost ACK everything from it is re-sent, in order (log-tailing connectors). Requires ordered = true."),
    });
    let mut outbox_relay_fields = relay_fields.clone();
    outbox_relay_fields["unconfirmed"] = opt(
        "Weaker than a relay should be, never synthesized: marks a row sent without waiting for the broker's confirmation, so a message the broker drops counts as sent.",
    );
    outbox_relay_fields["gives_up"] = opt(
        "Weaker than a relay should be, never synthesized: stops retrying a row once its retries fail and marks it failed, so it is never sent again.",
    );
    outbox_relay_fields["skips_aged"] = opt(
        "Never synthesized: the relay's read leaves out rows older than an age (a MaxAge). Time is not modeled, so a pending row may age out at any moment, and eventually does if it stays pending: it stays in the outbox and the relay never sends it (behavior relay_skips_aged); a dispatch of the operation's own row, which reads it by id, still sends it. A record that stops or stalls the relay's batch ages out too, which ends the stop.",
    );
    let workers = vec![
        worker_entry(
            Worker::OutboxRelay {
                ordered: false,
                positional: false,
                unconfirmed: false,
                gives_up: false,
                skips_aged: false,
            },
            outbox_relay_fields,
            "RELAY: publish pending outbox records, mark them sent on ACK; retries until acknowledged.",
        ),
        worker_entry(
            Worker::OutboxCleanup { require_sent: true },
            json!({"require_sent": flag("Delete an outbox record only after a confirmed send (false = any time: unsafe).")}),
            "EXPIRE outbox records.",
        ),
        worker_entry(
            Worker::Projector,
            json!({}),
            "PROJECT broker log entries into the database (effect and checkpoint atomic).",
        ),
        worker_entry(
            Worker::LogExpiry {
                require_projected: true,
            },
            json!({"require_projected": flag("Expire a log entry only after it was projected.")}),
            "EXPIRE broker log entries.",
        ),
        worker_entry(
            Worker::HistoryRelay {
                ordered: false,
                positional: false,
            },
            relay_fields,
            "RECONSTRUCT the event from retained change history and RELAY it; checkpoint on ACK.",
        ),
        worker_entry(
            Worker::HistoryExpiry {
                require_published: true,
            },
            json!({"require_published": flag("Expire history only after the publication checkpoint.")}),
            "EXPIRE change history.",
        ),
        worker_entry(
            Worker::Resolver {
                fence: true,
                ordered: false,
                wait: false,
                cleanup: false,
            },
            json!({
                "fence": flag("Without commit evidence, record an ABORT in the database atomically so a late commit is refused (needs atomic_local_transaction). false = decide without a fence."),
                "ordered": opt("Releases of one aggregate follow commit order."),
                "wait": opt("Without a fence: when there is no commit evidence yet, leave the event staged and check again instead of discarding it. Requires fence = false."),
                "cleanup": opt("The commit evidence is a marker row the resolver deletes after publishing, before acknowledging the staged event."),
            }),
            "RESOLVE staged events: release with commit evidence, discard with a recorded abort; otherwise fence, wait or discard on timeout.",
        ),
        worker_entry(
            Worker::JournalProjector,
            json!({}),
            "PROJECT journal entries into the database (effect and checkpoint atomic).",
        ),
        worker_entry(
            Worker::JournalRelay {
                ordered: false,
                after_projection: false,
            },
            json!({
                "ordered": flag("Relay one aggregate's entries in journal order."),
                "after_projection": flag("Publish only once the database effect exists."),
            }),
            "RELAY journal entries to the broker; checkpoint on ACK.",
        ),
        worker_entry(
            Worker::JournalExpiry { require_done: true },
            json!({"require_done": flag("Expire an entry only after projection and publication.")}),
            "EXPIRE journal entries.",
        ),
    ];
    json!({
        "about": "A protocol (design): the request handler's steps, each one atomic; background workers that relay, project, resolve or expire durable records; and how the consumer deduplicates and acknowledges. Worker sets hold at most one worker of each kind.",
        "fields": {
            "id": "String. Optional over MCP (default \"custom\").",
            "name": "String. Optional over MCP (default: the id).",
            "description": "String. Optional over MCP.",
            "pattern": "Optional classification label; never used to decide validity.",
            "authority": "database | broker | journal: where the decision is committed (keel_schema part=problem, authorities).",
            "steps": "Array of 1 to 8 steps, executed in order by the request handler. Each is {\"primitive\": ..., fields}.",
            "workers": "Array of background workers, possibly empty. Each is {\"worker\": ..., fields}.",
            "dedup": "\"none\" | \"atomic\": the consumer's deduplication.",
            "acks_failures": "Optional boolean, default false. Weaker than a consumer should be, never synthesized: the consumer acknowledges a delivery even when its handler fails, so the failed effect is never applied.",
            "batched": "Optional array of component names (outbox_relay, outbox_cleanup, projector, log_expiry, history_relay, history_expiry, resolver, journal_projector, journal_relay, journal_expiry, consumer), each one the design has: the components whose pass reads a batch of records and processes it in one go (a retry job that fetches its waiting rows, a consumer that takes a batch of messages). Without assumes.batch_read_isolated, one record that cannot be read stops the whole pass: no record of the batch advances. Without assumes.batch_process_isolated, one record whose processing (its send, its apply) always fails holds the records the pass reaches after it.",
            "outside_model": "Optional array of {\"mechanism\": text, \"affects\": [property ids, optional]}: what the system does that no primitive expresses (a lease that can expire mid-send, a compensation, several targets per send). Never approximate such a mechanism with a primitive whose traces do not include all of its traces: declare it here. Every property it affects (all of them when affects is empty) is UNKNOWN unless a counterexample rejects it.",
            "evidence": "Optional; what supports each fact of the design (keel_schema part=evidence). Never changes a verdict.",
        },
        "commit_point": "The step that commits the decision: the first db_commit (database authority), append (broker) or journal (journal). keel_verify checks any composition and reports what goes wrong; keel_synthesize only builds candidates that have one.",
        "steps": steps,
        "workers": workers,
        "dedup": [
            {"value": "none", "meaning": "Every delivery applies the business effect."},
            {"value": "atomic", "meaning": "The consumer records the event's operation id and applies the effect in one atomic step; redelivered copies of the same operation are discarded.", "needs": needs(vec![], vec![], Dedup::Atomic)},
        ],
        "constraints": [
            "steps: 1 to 8 entries.",
            "A positional relay requires ordered = true.",
            "A fenced resolver never waits (wait requires fence = false).",
            "evidence: every key is a fact of this design (design.steps[i] needs a step i).",
        ],
        "example": catalog::get("outbox").expect("the outbox is in the catalog"),
    })
}

fn evidence() -> Value {
    json!({
        "about": "Optional, in a problem and in a design: what supports each fact of the model, so a reviewer can check it. Evidence never changes a verdict; keel_verify reports the facts that cite evidence and the claims about the system that none supports.",
        "shape": "Object {fact: [item, ...]}: each list names at least one item, each key a fact of the document that holds the map.",
        "item": [
            {"name": "source", "type": "string", "required": true, "meaning": "A repository path, a document, or who confirmed the fact."},
            {"name": "line", "type": "integer >= 1", "required": false, "meaning": "First line cited in source."},
            {"name": "end_line", "type": "integer >= line", "required": false, "meaning": "Last line cited, for a range; needs line."},
            {"name": "quote", "type": "string", "required": false, "meaning": "A short excerpt of source at those lines."},
            {"name": "note", "type": "string", "required": false, "meaning": "Why the source supports the fact."},
        ],
        "design_facts": [
            "design.authority",
            "design.steps[i] (i from 0, one per step)",
            "design.workers[i] (i from 0, one per worker)",
            "design.workers (a design without workers: what shows that nothing else does the work, such as no job reading the outbox)",
            "design.dedup (how the consumer deduplicates)",
            "design.acks_failures (whether the consumer acknowledges a delivery whose handler failed: where it acknowledges, and what a failure does before that)",
            "design.batched (when the design declares a batched pass: the code that reads the batch)",
            "design.outside_model[i] (i from 0, one per mechanism outside the model)",
        ],
        "problem_facts": crate::evidence::problem_facts(),
        "claims": "Reported without evidence when their document cites some: every fact of a design (a design that cites evidence describes a running system); in a problem, each capability declared yes or no, each failure declared less likely than its default (a fault turned off, fewer crashes) and each hypothesis asserted in assumes. Requirements and allowed authorities are the question, not claims. A capability nothing supports should stay unknown.",
        "names": "The same names as keel_unknowns facts (design.dedup, design.acks_failures, failures.<name>, capability.<name>, assumes.<name>).",
        "example": {
            "design.steps[0]": [{
                "source": "src/orders/place_order.rs",
                "line": 42,
                "end_line": 57,
                "quote": "let tx = db.begin()?; insert_order(&tx, &order)?; insert_outbox(&tx, &event)?; tx.commit()?;",
                "note": "the order and its outbox row commit in one transaction",
            }],
            "design.workers[0]": [{
                "source": "src/outbox/relay.rs",
                "line": 18,
                "note": "polls unsent rows and marks them sent once the broker acknowledges",
            }],
        },
    })
}

fn properties() -> Value {
    let (always, added) = enabled_by();
    let list: Vec<Value> = PropId::ALL
        .iter()
        .map(|p| {
            let by: Vec<&str> = if always.contains(p) {
                vec!["always checked"]
            } else {
                added
                    .iter()
                    .filter(|(_, ps)| ps.contains(p))
                    .map(|(n, _)| n.as_str())
                    .collect()
            };
            json!({
                "property": p.code(),
                "kind": if p.is_liveness() { "liveness" } else { "safety" },
                "title": p.title(),
                "formula": p.formula(),
                "origin": p.origin(),
                "checked_when": by,
            })
        })
        .collect();
    json!({
        "about": "Safety properties (INV) must hold in every reachable state; a violation comes with the shortest trace to it. Liveness properties (LIV) must hold on every fair run; a violation comes with a lasso (a prefix, then a cycle or a stop). Notation: A(e) decision authorized, D(e) database effect, P(e) event visible, N(e) consumer effects, R(e) durable record to publish from.",
        "list": list,
    })
}

fn verdicts() -> Value {
    json!({
        "main_verdict": "keel_verify's verdict comes from the hypothesis ablation: the design is verified with every hypothesis asserted, then with each one withdrawn and each pair of modeled ones. A hypothesis whose withdrawal rejects a property (needed), leaves it inconclusive, or makes it UNKNOWN (unmodeled) is a premise of that property; the problem's sources decide whether it may rest on it. worst_case, every hypothesis withdrawn, is reported as information. keel_synthesize, keel_repair and keel_ablate verify under the hypotheses the problem asserts in assumes.",
        "VERIFIED": "Every checked property holds in the complete finite model (model scope only: not a proof about deployed code), and each of its premises has a source (evidence[\"assumes.<name>\"]). Each verified property lists what it depends on (depends_on): its sourced premises, the capabilities the design needs, the failures turned off, and the model's bounds.",
        "UNKNOWN": "No violation in the model, but the model leaves out traces the system may take and that Keel cannot represent: the design declares a mechanism outside the vocabulary (outside_model), or the sources contradict a hypothesis Keel does not model. Keel never lets an approximation pass.",
        "CONDITIONAL": "The design holds with every hypothesis, but rests on premises without a source (conditional[] lists them per property), or needs a capability declared \"unknown\". Each is a question to settle in the code, the documentation or with whoever runs the infrastructure.",
        "REJECTED": "A property is violated with every hypothesis asserted, or needs a hypothesis the sources contradict (contradicted_by); the counterexample is the trace it excludes. Also: a needed capability is declared \"no\", or the authority is not allowed.",
        "INCONCLUSIVE": "The state budget (limits.max_states) was reached before exhaustion; raise it or shrink the domain.",
        "NOT_EVALUATED": "Property level only, in synthesis: screening stopped at an earlier safety violation that already rejects the candidate.",
        "synthesis_outcomes": {
            "solutions": "At least one design is VERIFIED.",
            "conditional_only": "No VERIFIED design, but some are CONDITIONAL.",
            "no_valid_solution": "No admissible design: see relaxations.",
            "inconclusive": "Budgets were reached before a conclusion, or the designs that hold in the model are UNKNOWN.",
        },
    })
}

fn all_workers() -> Vec<Worker> {
    let mut v = Vec::new();
    for (ordered, positional) in [(false, false), (true, false), (true, true)] {
        v.push(Worker::OutboxRelay {
            ordered,
            positional,
            unconfirmed: false,
            gives_up: false,
            skips_aged: false,
        });
    }
    v.push(Worker::OutboxCleanup { require_sent: true });
    v.push(Worker::OutboxCleanup {
        require_sent: false,
    });
    v.push(Worker::Projector);
    v.push(Worker::LogExpiry {
        require_projected: true,
    });
    v.push(Worker::LogExpiry {
        require_projected: false,
    });
    for (ordered, positional) in [(false, false), (true, false), (true, true)] {
        v.push(Worker::HistoryRelay {
            ordered,
            positional,
        });
    }
    v.push(Worker::HistoryExpiry {
        require_published: true,
    });
    v.push(Worker::HistoryExpiry {
        require_published: false,
    });
    for fence in [true, false] {
        for ordered in [false, true] {
            v.push(Worker::Resolver {
                fence,
                ordered,
                wait: false,
                cleanup: false,
            });
        }
    }
    v.push(Worker::JournalProjector);
    for ordered in [false, true] {
        for after_projection in [false, true] {
            v.push(Worker::JournalRelay {
                ordered,
                after_projection,
            });
        }
    }
    v.push(Worker::JournalExpiry { require_done: true });
    v.push(Worker::JournalExpiry {
        require_done: false,
    });
    v
}

fn candidate_ids() -> Value {
    let steps: Vec<Value> = [
        Step::ReadCheck,
        Step::Append { guard: false },
        Step::Append { guard: true },
        Step::Publish,
        Step::Stage,
        Step::Release,
        Step::Journal { guard: false },
        Step::Journal { guard: true },
        Step::Dispatch,
    ]
    .iter()
    .map(|s| json!({"code": step_code(s), "step": s.describe()}))
    .collect();
    let workers: Vec<Value> = all_workers()
        .iter()
        .map(|w| json!({"code": worker_code(w), "worker": w.describe(), "json": w}))
        .collect();
    json!({
        "grammar": "<authority>:<step codes joined by '>'>|<worker codes joined by ',' or '-'>|<dedup or nodedup>",
        "example": "db:C.ceo|orelay,oexp+|dedup = database authority; DB_COMMIT[check+effect+outbox]; RELAY(outbox) and EXPIRE(outbox, after ACK); atomic consumer dedup.",
        "authorities": {"db": "database", "br": "broker", "jr": "journal"},
        "db_commit": "C.<flags>, flags in this order: c = check, e = effect, o = outbox, h = history (e.g. C.ce, C.ceo, C.eo).",
        "weaker_variants": "Never synthesized: their codes, marked with '!', only name a design given to Keel. C.<flags>! (swallows_errors), orelay!u (unconfirmed), orelay!g (gives_up), orelay!a (skips_aged). D (dispatch) is never synthesized either.",
        "steps": steps,
        "workers": workers,
        "usage": "Pass a candidate id as keel_verify protocol_id to verify it fully, with every property's evidence.",
    })
}

fn workload() -> Value {
    let presets: Vec<Value> = PRESETS
        .iter()
        .map(|n| json!({"name": n, "title": preset(n).expect("listed presets exist").name}))
        .collect();
    let metrics: Vec<Value> = MetricId::ALL
        .iter()
        .map(
            |m| json!({"key": m.key(), "unit": m.unit(), "higher_is_better": m.higher_is_better()}),
        )
        .collect();
    let defaults: Vec<&str> = crate::pareto::default_objectives()
        .iter()
        .map(|o| o.metric.key())
        .collect();
    json!({
        "about": "keel_compare simulates verified designs under a keel.workload/0.1 document (a preset name or an inline object; unknown fields are rejected). Start from a preset and change what differs.",
        "presets": presets,
        "metrics": metrics,
        "default_objectives": defaults,
        "objectives": "Array of \"metric\" (natural direction) or \"metric:min\" / \"metric:max\".",
        "weights": "Object {metric: weight >= 0} over selected objectives; at least one positive.",
        "example": preset("outage-benchmark").expect("the default preset exists"),
    })
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn examples_round_trip_through_the_real_types() {
        let v = describe("all").unwrap();
        for s in v["protocol"]["steps"].as_array().unwrap() {
            serde_json::from_value::<Step>(s["example"].clone()).unwrap();
        }
        for w in v["protocol"]["workers"].as_array().unwrap() {
            serde_json::from_value::<Worker>(w["example"].clone()).unwrap();
        }
        serde_json::from_value::<Protocol>(v["protocol"]["example"].clone()).unwrap();
        serde_json::from_value::<Problem>(v["problem"]["example"].clone()).unwrap();
        serde_json::from_value::<crate::sim::config::Workload>(v["workload"]["example"].clone())
            .unwrap();
    }

    #[test]
    fn every_primitive_worker_and_property_is_described() {
        let v = describe("all").unwrap();
        let described = |key: &str, tag: &str| -> Vec<String> {
            v["protocol"][key]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x[tag].as_str().unwrap().to_string())
                .collect()
        };
        let steps = described("steps", "primitive");
        for s in crate::synthesis::step_vocabulary() {
            let tag = serde_json::to_value(s).unwrap()["primitive"].clone();
            assert!(steps.iter().any(|x| tag == *x), "{tag} not described");
        }
        let workers = described("workers", "worker");
        for w in all_workers() {
            let tag = serde_json::to_value(w).unwrap()["worker"].clone();
            assert!(workers.iter().any(|x| tag == *x), "{tag} not described");
        }
        let props = v["properties"]["list"].as_array().unwrap();
        assert_eq!(props.len(), PropId::ALL.len());
        assert!(
            props
                .iter()
                .all(|p| !p["checked_when"].as_array().unwrap().is_empty())
        );
        let hypotheses: Vec<&str> = v["problem"]["hypotheses"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| h["name"].as_str().unwrap())
            .collect();
        assert_eq!(hypotheses.len(), crate::hypotheses::Hypothesis::ALL.len());
        for h in [
            "batch_read_isolated",
            "batch_process_isolated",
            "message_ids_unique",
        ] {
            assert!(hypotheses.contains(&h), "{h} not described");
        }
        assert!(!hypotheses.contains(&"batch_items_isolated"));
        let caps = v["problem"]["capabilities"].as_array().unwrap();
        assert_eq!(caps.len(), Capability::ALL.len());
        assert!(describe("nope").is_err());
        assert_eq!(describe("verdicts").unwrap().as_object().unwrap().len(), 1);
    }
}
