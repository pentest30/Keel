import json
S="cases.md"
def ev(line,end,quote,note): return [{"source":S,"line":line,"end_line":end,"quote":quote,"note":note}]
caps_all=["atomic_local_transaction","durable_broker_log","conditional_append","durable_staging","committed_change_history","atomic_deduplication","durable_journal"]
def problem(name, domain, extra_fail=None, pko=False, pevid=None):
    caps={c:"unknown" for c in caps_all}
    caps["atomic_local_transaction"]="yes"; caps["atomic_deduplication"]="yes"
    f={"max_crashes":1,"client_retries":True,"lost_acks":True,"db_rollback":True,"broker_unavailable":True,"journal_unavailable":True}
    if extra_fail: f.update(extra_fail)
    e={"capability.atomic_local_transaction":ev(13,13,"There are no distributed (XA / two-phase) transactions.","the case describes a local database transaction wrapping the commit's writes; only distributed transactions are excluded"),
       "capability.atomic_deduplication":ev(34,36,"records the operation id and applies its effect in one local transaction","the consumer's record and effect commit together (case 1.1, referenced by the other cases)")}
    if pevid: e.update(pevid)
    return {"name":name,"allowed_authorities":["database"],"capabilities":caps,"domain":domain,"failures":f,
      "requirements":{"db_first_visibility":True,"at_most_once_effect":True,"eventual_publication":True,"eventual_materialization":True,"eventual_consumer_effect":True,"per_key_order":pko},
      "evidence":e}
def w(path,obj): json.dump(obj,open(path,"w"),indent=1)

# 1.1
w("c11.problem.json",problem("1.1 order service",{"stock":100,"quantities":[60,60]}))
w("c11.design.json",{"id":"c11","authority":"database","dedup":"atomic",
 "steps":[{"primitive":"db_commit","check":True,"effect":True,"outbox":False,"history":False},{"primitive":"publish"}],"workers":[],
 "evidence":{"design.authority":ev(27,28,"In one database transaction it checks stock, writes the order and decrements the stock","the decision is committed in the database"),
  "design.steps[0]":ev(27,28,"checks stock, writes the order and decrements the stock, then commits","stock check and effect in one transaction, no outbox row"),
  "design.steps[1]":ev(29,30,"Right after the commit, still in the request, it publishes `OrderPlaced`","direct publish after the commit, no durable record of the send"),
  "design.workers":ev(33,34,"returns success without doing anything else","no job and no retry path ever publishes a missing event; nothing else is described"),
  "design.dedup":ev(34,36,"records the operation id and applies its effect in one local transaction","atomic dedup by operation id"),
  "design.acks_failures":ev(34,36,"ignores an id it has already recorded","nothing says the consumer acknowledges failed deliveries; the case says no bug (line 4)")}})

# 1.2
nb={"stock":2,"quantities":[1,1]}
w("c12.problem.json",problem("1.2 outbox fast relay",nb))
w("c12.design.json",{"id":"c12","authority":"database","dedup":"atomic",
 "steps":[{"primitive":"db_commit","check":False,"effect":True,"outbox":True,"history":False}],
 "workers":[{"worker":"outbox_relay","ordered":False,"unconfirmed":True},{"worker":"outbox_cleanup","require_sent":True}],
 "evidence":{"design.authority":ev(40,40,"writes the business change and an outbox row in one database transaction","database authority"),
  "design.steps[0]":ev(40,40,"writes the business change and an outbox row in one database transaction","effect and outbox row atomic; no business rule described, so check=false"),
  "design.workers[0]":ev(41,46,"It does not wait for the broker to confirm that it stored the message.","relay marks sent when the library returns, before broker confirmation: unconfirmed"),
  "design.workers[1]":ev(42,43,"Sent rows are deleted after a day.","cleanup deletes sent rows only"),
  "design.dedup":ev(47,48,"The consumer deduplicates as in case 1.1, atomically and by operation id.","atomic dedup"),
  "design.acks_failures":ev(3,4,"Assume every component is implemented exactly as described, with no bug.","no failed-delivery ack described")}})

# 1.3
w("c13.problem.json",problem("1.3 short-lived inbox",nb,{"dedup_expiry":True},pevid={"failures.dedup_expiry":ev(58,59,"recorded ids are deleted **5 minutes** after they were recorded. Broker outages of several hours have happened.","dedup records expire while copies can still be redelivered")}))
w("c13.design.json",{"id":"c13","authority":"database","dedup":"atomic",
 "steps":[{"primitive":"db_commit","check":False,"effect":True,"outbox":True,"history":False}],
 "workers":[{"worker":"outbox_relay","ordered":False}],
 "evidence":{"design.authority":ev(52,52,"writes the business change and an outbox row in one transaction","database authority"),
  "design.steps[0]":ev(52,52,"writes the business change and an outbox row in one transaction","effect and outbox row atomic"),
  "design.workers[0]":ev(52,55,"waits for the broker's durable confirmation, then marks it sent","confirmed relay that retries forever and resumes after a crash"),
  "design.dedup":ev(57,58,"records each operation id and applies the effect in one local transaction","atomic dedup (records expire: failures.dedup_expiry)"),
  "design.acks_failures":ev(3,4,"Assume every component is implemented exactly as described, with no bug.","no failed-delivery ack described")}})

# 1.4
w("c14.problem.json",problem("1.4 per-customer order",{"stock":2,"quantities":[1,1],"keys":[0,0]},pko=True))
w("c14.design.json",{"id":"c14","authority":"database","dedup":"atomic",
 "steps":[{"primitive":"db_commit","check":False,"effect":True,"outbox":True,"history":False}],
 "workers":[{"worker":"outbox_relay","ordered":False}],
 "evidence":{"design.authority":ev(66,66,"writes the business change and an outbox row in one transaction","database authority"),
  "design.steps[0]":ev(66,67,"writes the business change and an outbox row in one transaction","effect and outbox row atomic"),
  "design.workers[0]":ev(67,70,"when a publish fails the relay **skips that row** and continues with the next ones","confirmed relay; skipping a failed row lets later rows of the same customer overtake it, so modeled as not ordered (closest)"),
  "design.dedup":ev(72,72,"The consumer deduplicates as in case 1.1.","atomic dedup"),
  "design.acks_failures":ev(3,4,"Assume every component is implemented exactly as described, with no bug.","no failed-delivery ack described")}})
