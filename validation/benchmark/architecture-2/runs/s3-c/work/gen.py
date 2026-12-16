import json, sys, os
W = "/home/claude/archbench2/runs/s3-c/work"
SRC = "cases.md"
def ev(line, end, quote, note):
    d = {"source": SRC, "line": line, "note": note}
    if end and end != line: d["end_line"] = end
    if quote: d["quote"] = quote
    return [d]
def problem(name, caps, dom, req_extra=None, fail_extra=None, pev=None, auth=("database",)):
    p = {"schema": "keel.problem/0.1", "name": name, "allowed_authorities": list(auth),
         "capabilities": {c: "unknown" for c in ["atomic_local_transaction","durable_broker_log","conditional_append","durable_staging","committed_change_history","atomic_deduplication","durable_journal"]},
         "domain": dom,
         "requirements": {"db_first_visibility": True, "at_most_once_effect": True, "eventual_publication": True, "eventual_materialization": True, "eventual_consumer_effect": True, "per_key_order": False},
         "failures": {"max_crashes": 1, "client_retries": True, "lost_acks": True, "db_rollback": True, "broker_unavailable": True, "journal_unavailable": True}}
    p["capabilities"].update(caps)
    if req_extra: p["requirements"].update(req_extra)
    if fail_extra: p["failures"].update(fail_extra)
    if pev: p["evidence"] = pev
    return p
def save(fn, obj):
    with open(os.path.join(W, fn), "w") as f: json.dump(obj, f, indent=1)

ALT = ev(15, 17, "The database is a relational database with READ COMMITTED isolation.", "a relational database: local transactions are atomic")
NOSTOCK = {"stock": 2, "quantities": [1, 1]}

# ---------- 3.1
save("c31.problem.json", problem("3.1 batched outbox relay",
    {"atomic_local_transaction": "yes", "atomic_deduplication": "yes"}, NOSTOCK,
    pev={"capability.atomic_local_transaction": ALT + ev(30, 30, "writes the business change and an outbox row in one transaction", "one transaction"),
         "capability.atomic_deduplication": ev(41, 42, "records the operation id and applies the effect in one local transaction", "consumer dedup is atomic, ids kept forever")}))
s31 = {"authority": "database", "steps": [{"primitive": "db_commit", "check": False, "effect": True, "outbox": True, "history": False}],
       "dedup": "atomic"}
e31 = {"design.authority": ev(30, 30, "writes the business change and an outbox row in one transaction", "the database transaction is the commit point"),
       "design.steps[0]": ev(30, 32, "writes the business change and an outbox row in one transaction", "effect and outbox row commit together; no rule can refuse (none described)"),
       "design.workers[0]": ev(34, 39, "UPDATE outbox SET sent = true WHERE sent = false AND id <= <largest id in the batch>", "single relay, publishes in id order, waits for confirmation; marks a RANGE of ids sent, not the rows it sent"),
       "design.workers[1]": ev(41, 41, "Sent rows are deleted after a week.", "cleanup deletes sent rows only"),
       "design.dedup": ev(41, 42, "records the operation id and applies the effect in one local transaction", "atomic dedup by operation id, kept forever")}
d = dict(s31, id="c31-as-keel-sees", workers=[{"worker": "outbox_relay", "ordered": False}, {"worker": "outbox_cleanup", "require_sent": True}], evidence=e31)
save("c31.design.json", d)
d = dict(s31, id="c31-range-mark-approx", workers=[{"worker": "outbox_relay", "ordered": False, "unconfirmed": True}, {"worker": "outbox_cleanup", "require_sent": True}],
         evidence=dict(e31, **{"design.workers[0]": ev(38, 39, "UPDATE outbox SET sent = true WHERE sent = false AND id <= <largest id in the batch>", "closest conservative choice: a row committed late with a smaller id is marked sent without its own send being confirmed (unconfirmed)")}))
save("c31.approx.design.json", d)
# alternatives: exact-id marking (= correct relay) is c31.design.json; CDC/positional
save("c31.cdc.problem.json", problem("3.1 alt CDC", {"atomic_local_transaction": "yes", "atomic_deduplication": "yes", "committed_change_history": "unknown"}, NOSTOCK))
save("c31.cdc.design.json", {"id": "c31-cdc", "authority": "database", "steps": [{"primitive": "db_commit", "check": False, "effect": True, "outbox": True, "history": True}],
     "workers": [{"worker": "history_relay", "ordered": True, "positional": True}, {"worker": "history_expiry", "require_published": True}], "dedup": "atomic"})

# ---------- 3.2
p32 = problem("3.2 inbox in its own transaction", {"atomic_local_transaction": "yes", "atomic_deduplication": "yes"}, NOSTOCK,
    pev={"capability.atomic_deduplication": ev(53, 56, "Transaction 1: `INSERT INTO processed(op_id)`", "the consumer's own relational database runs both writes in local transactions, so one transaction holding both is available; the design does not use it"), "capability.atomic_local_transaction": ALT + ev(48, 49, "the business change and the outbox row commit together", "one transaction")})
save("c32.problem.json", p32)
e32 = {"design.authority": ev(48, 49, "the business change and the outbox row commit together", "database commit point"),
       "design.steps[0]": ev(48, 49, "the business change and the outbox row commit together", "correct transactional outbox"),
       "design.workers[0]": ev(49, 50, "marks a row sent only after the broker's durable confirmation, retrying without limit", "confirmed relay, never gives up"),
       "design.dedup": ev(53, 55, "INSERT INTO processed(op_id)", "copies are discarded by the unique processed(op_id) record; NOT atomic with the effect (separate transaction 2): modeled as atomic for duplicate discarding, and the loss expressed with acks_failures"),
       "design.acks_failures": ev(53, 57, "Transaction 2: apply the effect (update the customer's invoice) and commit.", "the duplicate marker commits before the effect: if transaction 2 fails or the consumer crashes, every redelivery is acknowledged as a duplicate without the effect, i.e. a failed handler's delivery is effectively acknowledged")}
d32 = {"id": "c32-current", "authority": "database", "steps": [{"primitive": "db_commit", "check": False, "effect": True, "outbox": True, "history": False}],
       "workers": [{"worker": "outbox_relay", "ordered": False}], "dedup": "atomic", "acks_failures": True, "evidence": e32}
save("c32.design.json", d32)
p32b = problem("3.2 fixed", {"atomic_local_transaction": "yes", "atomic_deduplication": "yes"}, NOSTOCK)
save("c32.fix.problem.json", p32b)
save("c32.fix.design.json", {"id": "c32-merged-tx", "authority": "database", "steps": [{"primitive": "db_commit", "check": False, "effect": True, "outbox": True, "history": False}],
       "workers": [{"worker": "outbox_relay", "ordered": False}], "dedup": "atomic"})
save("c32.cdc.design.json", {"id": "c32-cdc-merged", "authority": "database", "steps": [{"primitive": "db_commit", "check": False, "effect": True, "outbox": False, "history": True}],
       "workers": [{"worker": "history_relay", "ordered": False}], "dedup": "atomic"})

# ---------- 3.3 flow A: OrderPlaced -> invoice
p33 = problem("3.3 OrderPlaced -> invoice", {"atomic_local_transaction": "yes", "atomic_deduplication": "yes"}, NOSTOCK,
    pev={"capability.atomic_local_transaction": ALT + ev(65, 65, "commits the order in one transaction", "one transaction"),
         "capability.atomic_deduplication": ev(68, 69, "records the operation id and creates the invoice in one local transaction (ids are kept forever)", "billing dedup atomic")})
save("c33.problem.json", p33)
d33 = {"id": "c33-orderplaced", "authority": "database",
       "steps": [{"primitive": "db_commit", "check": False, "effect": True, "outbox": True, "history": False}, {"primitive": "publish"}],
       "workers": [{"worker": "outbox_relay", "ordered": False}], "dedup": "atomic",
       "evidence": {"design.authority": ev(65, 65, "commits the order in one transaction", "commit point"),
                    "design.steps[0]": ev(65, 77, "still has `billed = false`", "the order row waiting with billed = false is what the sweeper reads: it plays the outbox row"),
                    "design.steps[1]": ev(65, 66, "then publishes `OrderPlaced` right after the commit, in the request", "direct publish, failure ignored"),
                    "design.workers[0]": ev(75, 77, "It republishes `OrderPlaced`, with the same operation id, for every order older than one hour that still has `billed = false`.", "the sweeper is the relay; its 'sent' mark is billed = true, an end-to-end acknowledgement (stronger than a broker ack)"),
                    "design.dedup": ev(68, 71, "records the operation id and creates the invoice in one local transaction", "atomic dedup, ids forever")}}
save("c33.design.json", d33)
# flow B: OrderBilled (decides R6)
p33b = problem("3.3 OrderBilled (R6)", {"atomic_local_transaction": "yes", "atomic_deduplication": "unknown"}, NOSTOCK,
    pev={"capability.atomic_local_transaction": ALT + ev(68, 69, "creates the invoice in one local transaction", "one transaction")})
save("c33b.problem.json", p33b)
d33b = {"id": "c33-orderbilled", "authority": "database",
        "steps": [{"primitive": "db_commit", "check": False, "effect": True, "outbox": False, "history": False}, {"primitive": "publish"}],
        "workers": [], "dedup": "none",
        "evidence": {"design.authority": ev(68, 69, "creates the invoice in one local transaction", "billing's commit point"),
                     "design.steps[0]": ev(68, 69, "records the operation id and creates the invoice in one local transaction", "invoice + dedup record; no outbox row for OrderBilled"),
                     "design.steps[1]": ev(69, 70, "then publishes `OrderBilled` right after its commit", "direct publish"),
                     "design.workers": ev(70, 71, "When billing receives an `OrderPlaced` it has already processed, it acknowledges it and does nothing else.", "nothing re-sends OrderBilled: the duplicate path does not republish it"),
                     "design.dedup": ev(73, 73, "sets `billed = true` on the order", "idempotent overwrite, no dedup record: conservative 'none' (a repeat redoes a harmless effect)")}}
save("c33b.design.json", d33b)
save("c33b.fix.design.json", {"id": "c33-orderbilled-outbox", "authority": "database",
        "steps": [{"primitive": "db_commit", "check": False, "effect": True, "outbox": True, "history": False}],
        "workers": [{"worker": "outbox_relay", "ordered": False}, {"worker": "outbox_cleanup", "require_sent": True}], "dedup": "atomic"})
save("c33.outbox.design.json", {"id": "c33-orderplaced-outbox", "authority": "database",
        "steps": [{"primitive": "db_commit", "check": False, "effect": True, "outbox": True, "history": False}],
        "workers": [{"worker": "outbox_relay", "ordered": False}, {"worker": "outbox_cleanup", "require_sent": True}], "dedup": "atomic"})

# ---------- 3.4
p34 = problem("3.4 broker transaction before db commit", {"atomic_local_transaction": "yes", "atomic_deduplication": "yes", "durable_staging": "yes"},
    {"stock": 1, "quantities": [1, 1]},
    pev={"capability.atomic_local_transaction": ALT + ev(94, 94, "Commit the database transaction (order and stock).", "one transaction"),
         "capability.atomic_deduplication": ev(102, 103, "The consumer deduplicates by operation id atomically with its effect, and keeps the ids forever.", "atomic dedup"),
         "capability.durable_staging": ev(87, 89, "A transaction left open stays open until it is committed or aborted.", "broker transactions hold messages invisible until commit")})
save("c34.problem.json", p34)
d34 = {"id": "c34-current", "authority": "database",
       "steps": [{"primitive": "stage"}, {"primitive": "db_commit", "check": True, "effect": True, "outbox": False, "history": False}, {"primitive": "release"}],
       "workers": [{"worker": "resolver", "fence": False, "ordered": False}], "dedup": "atomic",
       "evidence": {"design.authority": ev(94, 94, "Commit the database transaction (order and stock).", "the order is decided by the DB commit"),
                    "design.steps[0]": ev(93, 93, "Open a broker transaction and publish `OrderPlaced` into it.", "event held invisible in an open broker transaction"),
                    "design.steps[1]": ev(94, 94, "Commit the database transaction (order and stock).", "stock checked and decremented in the transaction"),
                    "design.steps[2]": ev(95, 97, "Commit the broker transaction.", "release; aborted if step 2 fails"),
                    "design.workers[0]": ev(99, 100, "it aborts every broker transaction that is still open for its producer id", "recovery discards staged events without looking for commit evidence in the database"),
                    "design.dedup": ev(102, 103, "deduplicates by operation id atomically with its effect", "atomic dedup")}}
save("c34.design.json", d34)
save("c34.fenced.design.json", dict(d34, id="c34-fenced-resolver", workers=[{"worker": "resolver", "fence": True, "ordered": False}], evidence={}))
save("c34.outbox.design.json", {"id": "c34-outbox", "authority": "database",
       "steps": [{"primitive": "db_commit", "check": True, "effect": True, "outbox": True, "history": False}],
       "workers": [{"worker": "outbox_relay", "ordered": False}, {"worker": "outbox_cleanup", "require_sent": True}], "dedup": "atomic"})

# ---------- 3.5
p35 = problem("3.5 consumer ordering with gap timeout", {"atomic_local_transaction": "yes", "atomic_deduplication": "yes"},
    {"stock": 2, "quantities": [1, 1], "keys": [0, 0]}, req_extra={"per_key_order": True},
    pev={"capability.atomic_local_transaction": ALT + ev(109, 109, "assigned in the business transaction", "one transaction"),
         "capability.atomic_deduplication": ev(113, 115, "The consumer keeps `last` per customer, in the same transaction as each effect", "last is a per-key watermark committed with the effect")})
save("c35.problem.json", p35)
d35 = {"id": "c35-current", "authority": "database",
       "steps": [{"primitive": "db_commit", "check": False, "effect": True, "outbox": True, "history": False}],
       "workers": [{"worker": "outbox_relay", "ordered": False}], "dedup": "atomic",
       "evidence": {"design.authority": ev(109, 110, "assigned in the business transaction", "db commit point"),
                    "design.steps[0]": ev(109, 110, "published by a correct confirmed outbox relay", "outbox row in the business transaction"),
                    "design.workers[0]": ev(110, 111, "without any ordering guarantee", "unordered confirmed relay"),
                    "design.dedup": ev(113, 115, "an event with number `≤ last` is a duplicate or stale, and is discarded", "watermark committed with the effect; the skill says a watermark reader is dedup none, but here last only advances by +1 or by the give-up, so copies of applied events are discarded: modeled atomic; the resequencing buffer and the give-up are outside the model")}}
save("c35.design.json", d35)
save("c35.ordered.design.json", dict(d35, id="c35-ordered-relay", workers=[{"worker": "outbox_relay", "ordered": True}], evidence={}))
save("c35.positional.design.json", dict(d35, id="c35-positional", workers=[{"worker": "outbox_relay", "ordered": True, "positional": True}], evidence={}))
print("ok")
