# Saga variant of the sketch (`keel sketch --saga`)

The same experiment as `REPORT.md`, on another case: a contract creation that calls two
external systems, L then P, then commits locally. When an attempt fails, its catch block
compensates. A retry job scans the transactions still Planned, makes at most N attempts,
then marks them Failed. The question: is that design sound, and what are the smallest
designs that are?

The variant lives in `src/sketch_saga.rs`, runs with `keel sketch --saga`, and is kept by
`tests/sketch_saga.rs`. The outbox sketch (`src/sketch.rs`) is untouched: its search is not
reused, because its model, its stored counterexamples and its fairness analysis are written
for that sketch's components (handler, scan, broker, consumer). The saga space has 608
designs, so a plain search does: smallest first, every design not skipped is checked in full.

## The sketch

**Fixed.** One transaction, already recorded Planned. The attempt `call(L); call(P); tx(B)`:
`tx(B)` commits the contract with the ids of its two resources and marks the transaction
Complete, in one transaction. The retry job: when no attempt runs, it runs what it owes (see
below), else starts the next attempt, else gives up and marks the transaction Failed.

| Hole | Primitives |
|---|---|
| is each call idempotent | `call(L,key)`: the call carries a key chosen by the caller (the transaction's); a second call returns the live resource created under it, and a compensation can find the resource by the key |
| is each id recorded | `tx(S:L)` right after `call(L)`: the id is recorded in its own transaction; a later attempt does not call L again, it reuses the recorded id |
| which resources are compensated | `comp(L)`, `comp(P)`: a deletion, in reverse order (P, then L) |
| where compensation runs | in the catch of each failed attempt, and/or by the retry job when it gives up |
| what happens to a failed compensation | swallowed (tried once); or the compensation owed is recorded (`tx(S:owe ...)`) and the job retries it until it succeeds, before its next attempt or before marking Failed |
| is there a reconciliation | `reconcile(L,P)`: once the transaction is final, it compares L and P with the local state and deletes what no active contract holds |

**Size** is the number of operations: the three fixed ones, plus one per key, record,
`comp`, place where compensation runs, owed record and reconciliation. The current design
(`comp(P); comp(L)` in the catch) has size 6. The space has 4 × 4 × 19 × 2 = **608 designs**
(152 without keys).

**The current design**, as described: `attempt: call(L); call(P); tx(B) | catch: comp(P);
comp(L) | give-up: tx(Failed)`, with the keys as a hole.

## Readings

The description leaves these open. The flagged readings are stated in every output, and
were also run the other way.

| Open question | Reading chosen | Other reading |
|---|---|---|
| Who makes the first attempt? | The handler; the retry job makes the next ones. Both run the same program and catch. | – |
| Can the job start an attempt while another one runs (a slow handler)? | No: it takes a transaction only when no attempt runs on it (a lease, or a delay longer than any attempt). | Not modeled; see Limits. |
| Does the retry re-run the calls? | Yes, from the top, except a call whose id is recorded by `tx(S:X)`. | – |
| Does an unknown outcome count as created? | The fault "lost reply" creates the resource and loses the reply; the fault "refusal" creates nothing. The caller sees the same error in both. | – |
| Is a crashed attempt counted? | Yes: the job counts an attempt when it starts it. | `--count-in-catch`: the catch counts it, as its last step, so a crashed attempt is retried without being counted. |
| What does the catch compensate? | The resources whose id the attempt holds (from a reply, or a record), and, for a call with a key, whatever is live under the key, even after a lost reply or for a call this attempt never reached. | `--comp-by-id`: only what it holds an id for, key or not (`if (id != null) delete(id)`). |
| What is an idempotent call? | Create-or-return by key. A key whose resource was deleted creates a new one. | – |
| What does at-most-once ask? | In every state, at most one live resource per system. Deleting, then creating again, is allowed. | `--props ...,created-once`: each system creates at most one resource, ever. |
| When the job gives up and compensates once, in which order? | It compensates, then marks Failed; a crash in between makes it give up again, so a crash there is not modeled. | Marking Failed first would lose the compensation on a crash. |
| What can the reconciliation see? | Every resource of the transaction at L and P (by the key, or by a reference stored at L and P); it acts only once the transaction is final. | – |
| Can `tx(B)` fail? | No. | Not modeled; see Limits. |

## Faults

Each at most twice per run (`--budget 1|2`, default 2):

- **crash**: the service stops between any two operations of an attempt, including inside
  its catch. The catch does not run. The job's own steps work from recorded state, so a
  crash there only delays them, and is not modeled.
- **refusal**: a call fails; nothing is created.
- **lost-reply**: a call creates its resource, but the reply is lost; the attempt fails
  without the id. With a key and a live resource, nothing new is created.
- **delete-fails**: a deletion (a compensation, or the reconciliation's) fails; the
  resource stays.

N = 2 attempts (`--attempts 1|2|3`). **Why two of each fault:** with one, two artifacts
appeared. Under `--count-in-catch`, a design that compensates in the catch and again at
give-up, each once, passed: the last attempt's catch and the give-up both try, and only one
deletion could fail. And with refusals and failed deletions only (the known-ids run), two
attempts could not both fail, so a design that never compensates passed. With two of each,
both fall; `tests/sketch_saga.rs` keeps the first. Under the default reading, one or two of
each give the same minimal designs.

**Every run ends.** Attempts, faults and resources are bounded, and each step moves one of
them one way: every design's state graph is acyclic (`check` asserts it; a test checks all
608 designs under every reading, with 3 attempts). No fairness is needed: the liveness
properties are checked on the states where runs end.

## Properties

| Code | Statement | Kind |
|---|---|---|
| `no-orphan` | every resource created at L or P ends attached to an active contract, or deleted | checked where runs end |
| `no-loss` | every transaction ends Complete, its contract holding a live resource at L and at P, or Failed with no resource left at either | checked where runs end |
| `at-most-once` | in every state, at most one live resource of the transaction at each system | safety |
| `created-once` | each system creates at most one resource for the transaction (on request) | safety |

## The current design

`keel sketch --saga` (`saga.txt`). For each choice of keys, the smallest sets of faults that
break it: remove any fault from one of these sets, and it holds every property.

| Keys | Breaks | Smallest sets of faults |
|---|---|---|
| none | no-orphan, no-loss, at-most-once | {crash}, {lost-reply}, {refusal, delete-fails} |
| L only, or P only | no-orphan, no-loss, at-most-once | {crash}, {lost-reply}, {refusal, delete-fails} |
| L and P | no-orphan, no-loss | {crash}, {refusal, delete-fails}, {lost-reply, delete-fails} |

**A call without a key: a lost reply alone leaves an orphan.**

```
the handler starts attempt 1 of 2
call(L) creates L#1, but the reply is LOST: the attempt fails without its id
catch: comp(P): no id for P, deletes nothing
catch: comp(L): no id for L, deletes nothing
the retry job starts attempt 2 of 2
call(L) creates L#2
call(P) creates P#1
tx(B): the contract commits with L#2 and P#1; the transaction is Complete
end: the transaction is Complete, its contract holding L#2 and P#1; still live, held by no active contract: L#1
```

The transaction succeeds, and L keeps a resource nobody knows. A crash after `call(L)` does
the same (the catch does not run), and with the crash on the last attempt the transaction
ends Failed with L#1 live.

**Without a key, a failed compensation on any attempt leaves an orphan, not only on the
last.** The retry creates another L, and the first is forgotten:

```
the handler starts attempt 1 of 2
call(L) creates L#1
call(P) REFUSED: nothing created, the attempt fails
catch: comp(P): no id for P, deletes nothing
catch: comp(L) FAILS: L#1 stays, the error is swallowed
the retry job starts attempt 2 of 2
call(L) creates L#2
call(P) creates P#1
tx(B): the contract commits with L#2 and P#1; the transaction is Complete
end: the transaction is Complete, its contract holding L#2 and P#1; still live, held by no active contract: L#1
```

**With both keys, a failed compensation on the last attempt leaves an orphan:**

```
the handler starts attempt 1 of 2
call(L,key) creates L#1, but the reply is LOST: the attempt fails without its id
catch: comp(P): nothing live to delete
catch: comp(L) deletes L#1
the retry job starts attempt 2 of 2
call(L,key) creates L#2, but the reply is LOST: the attempt fails without its id
catch: comp(P): nothing live to delete
catch: comp(L) FAILS: L#2 stays, the error is swallowed
retry job: 2 of 2 attempts used, gives up: marks the transaction Failed
end: the transaction is Failed; still live, held by no active contract: L#2
```

**With both keys, and compensations that never fail, a crash on the last attempt still
leaves an orphan** (`saga-no-delete-fails.txt`, where `{crash}` is the only smallest set):

```
the handler starts attempt 1 of 2
CRASH of the service: the attempt stops, its catch does not run
the retry job starts attempt 2 of 2
call(L,key) creates L#1
CRASH of the service: the attempt stops, its catch does not run
retry job: 2 of 2 attempts used, gives up: marks the transaction Failed
end: the transaction is Failed; still live, held by no active contract: L#1
```

The first crash only uses up attempt 1 (a refusal or a lost reply does it too, at greater
length: with one crash allowed, the sets are {crash, refusal} and {crash, lost-reply}). The
compensation lives in the catch, and a crash skips the catch; the job then gives up without
compensating.

**So does the current design hold with idempotent calls and compensations that never fail?**
Only under two more conditions, each checked:

| Both keys, deletions never fail, and... | Verdict | Run |
|---|---|---|
| a crashed attempt is counted (default) | breaks no-orphan: {crash} | `saga-no-delete-fails.txt` |
| a crashed attempt is not counted (`--count-in-catch`) | **holds** (1,895 states) | `saga-no-delete-fails-count-in-catch.txt` |
| the service never crashes | **holds** (84 states) | `saga-no-crash-no-delete-fails.txt` |
| a crashed attempt is not counted, but the catch deletes only by id (`--comp-by-id`) | breaks no-orphan: {lost-reply}: the reply of `call(L,key)` is lost on both attempts, so no catch ever holds the id of L#1 | `saga-count-in-catch-comp-by-id.txt` |

## The minimal designs

`keel sketch --saga` (`saga.txt`):

| Size | Designs | Checked | Skipped | Valid |
|---|---|---|---|---|
| 3 | 1 | 1 | 0 | 0 |
| 4 | 5 | 5 | 0 | 0 |
| 5 | 14 | 14 | 0 | 0 |
| 6 | 38 | 38 | 0 | **1** |
| 7 | 90 | 88 | 2 | 0 |
| 8 | 147 | 142 | 5 | 0 |
| 9 | 155 | 139 | 16 | **1** |
| 10 | 104 | 76 | 28 | 0 |
| 11 | 43 | 21 | 22 | 0 |
| 12 | 10 | 2 | 8 | 0 |
| 13 | 1 | 0 | 1 | 0 |

**Two minimal designs.** Both need both keys; neither compensates in the catch.

| Size | Design | Recognized afterwards |
|---|---|---|
| 6 | `attempt: call(L,key); call(P,key); tx(B) \| catch: - \| give-up: tx(Failed) \| reconcile(L,P)` | idempotent calls + reconciliation, no compensation at all |
| 9 | `attempt: call(L,key); call(P,key); tx(B) \| catch: - \| give-up: tx(S:owe comp(P), comp(L)); tx(Failed)` | idempotent calls + compensation driven by durable state: the job, when it gives up, records what it owes and retries it until done |

The same two come out with one fault of each kind (`saga-budget-1.txt`) and with three
attempts (`saga-3-attempts.txt`).

**The keyed calls with reconciliation**, its "without …" lines:

| Without | Breaks | Shortest counterexample |
|---|---|---|
| the key on `call(L)` | at-most-once only | `call(L)` creates L#1, its reply is lost; attempt 2 creates L#2: two live at L. The reconciliation deletes L#1 later, so no-orphan still holds. |
| the key on `call(P)` | at-most-once only | the same at P |
| the reconciliation | no-orphan, no-loss | attempt 1 crashes; `call(L,key)` creates L#1, reply lost; the job gives up: Failed, L#1 live |

**The keyed calls with a compensation owed at give-up**, its "without …" lines:

| Without | Breaks | Shortest counterexample |
|---|---|---|
| the key on `call(L)` | no-orphan, no-loss, at-most-once | `call(L)` creates L#1, reply lost; attempt 2 creates L#2 and commits: L#1 is live and held by nothing |
| the key on `call(P)` | no-orphan, no-loss, at-most-once | the same at P |
| `comp(P)` | no-orphan, no-loss | the last attempt's `call(P,key)` creates P#1, reply lost; the job owes only `comp(L)`: Failed, P#1 live |
| `comp(L)` | no-orphan, no-loss | the same at L |
| the owed record (compensations tried once) | no-orphan, no-loss | the job gives up and runs `comp(L)` once; it fails: Failed, L#1 live |

There is no "without" line for a place: the design compensates in one place only, at
give-up. Moving it to the catch is a different design, and it breaks: a crash on the last
attempt skips the catch (the current design's trace above, with the owed record or not).

### When a crashed attempt is not counted (`--count-in-catch`)

A third minimal design appears (`saga-count-in-catch.txt`), size 9:

```
attempt: call(L,key); call(P,key); tx(B) | catch: tx(S:owe comp(P), comp(L)) | give-up: tx(Failed)
```

The catch records the compensation owed, and the job retries it before its next attempt.
A crash skips the catch, but the crashed attempt is not counted, so another attempt runs, and
the last counted attempt always went through its catch. Its "without" lines are those of the
design above: each key (no-orphan, at-most-once), each `comp` and the owed record
(no-orphan).

### When the catch deletes only by id (`--comp-by-id`)

**Only the reconciliation remains** (`saga-comp-by-id.txt`; the same with `--count-in-catch`,
`saga-count-in-catch-comp-by-id.txt`). Without deletion by key, a resource whose reply was
lost on the last attempt has no id anywhere: not in memory, not in a record (`tx(S:P)` comes
after the call). No compensation can name it.

### The stricter reading of at-most-once (`created-once`)

With `--props no-orphan,no-loss,at-most-once,created-once` (`saga-created-once.txt`), the
**same two minimal designs**: neither ever creates a resource twice, because with keys and no
compensation between attempts, a retry reuses the resource. The current design with both
keys breaks `created-once` on a single refusal: its catch deletes L#1, and the retry creates
L#2. With `--count-in-catch` (`saga-created-once-count-in-catch.txt`), the design whose catch
records its compensation falls for the same reason, and the same two remain.

### When deletions never fail (`--faults crash,refusal,lost-reply`)

The owed record is no longer needed: `give-up: comp(P); comp(L); tx(Failed)`, tried once, is
minimal at size 8 (`saga-no-delete-fails.txt`). The catch still is not enough: a crash on the
last attempt skips it. With `--count-in-catch` too, the current design with both keys becomes
minimal (`saga-no-delete-fails-count-in-catch.txt`).

## Is a reconciliation necessary?

| Assumptions | Minimal designs | Reconciliation |
|---|---|---|
| both calls accept a key; a compensation finds a resource by its key | reconciliation, or compensation owed at give-up | **not necessary** |
| keys, but a compensation can delete only what it holds an id for (`--comp-by-id`) | reconciliation only | **necessary** |
| no keys (`--no-keys`), all four faults | none: at-most-once cannot hold | – |
| no keys, asking only no-orphan and no-loss (`saga-no-keys-cleanup.txt`) | `reconcile(L,P)` alone, size 4 | **necessary** |
| no keys, no crash and no lost reply: every id comes back (`saga-no-keys-cleanup-known-ids.txt`) | reconciliation; `catch: tx(S:owe comp(L))`; `tx(S:L)` + `give-up: tx(S:owe comp(L))` | not necessary |

So the reconciliation is necessary exactly when some resource can exist that nothing local
can name: a lost reply or a crash after a call without a key, or, with keys, a compensation
that cannot delete by key. With keys and deletion by key, a compensation owed by durable
state is enough, provided a deletion eventually succeeds.

**No local mechanism restores at-most-once without keys.** A lost reply or a crash, then a
retry, makes two live resources at the system. The reconciliation deletes the extra one
later; it cannot prevent it.

**What the reconciliation assumes.** It must tell the transaction's resources at L and P
apart from others, and act only once the transaction is final. With keys, the key is that
link; without them, L and P must store a reference, or the reconciliation must wait longer
than any attempt. With many transactions, it must also not delete a resource of one that is
still running. The model has one transaction, so it checks none of this.

## Where the model departs from the expectation

The expectation: *the current design breaks no-orphan as soon as a call is not idempotent, or
a compensation fails on the last attempt.*

1. **Confirmed: a call without a key breaks no-orphan.** A lost reply alone does it, or a crash
   alone. It also breaks at-most-once.
2. **Confirmed: a compensation that fails on the last attempt breaks no-orphan**, with both
   keys.
3. **Broader than expected: without a key, a compensation that fails on any attempt breaks
   it**, not only on the last. The retry creates a new resource and the first is forgotten,
   even though the transaction ends Complete.
4. **A cause the expectation does not name: a crash during the last attempt.** With both keys
   and compensations that never fail, the current design still breaks no-orphan: the
   compensation lives in the catch, a crash skips it, and the job gives up without
   compensating. This depends on how attempts are counted: if a crashed attempt is not
   counted, it holds.
5. **The opposite direction holds only under conditions.** With both keys and compensations
   that never fail, the current design holds if a crashed attempt is not counted (or nothing
   crashes) *and* the catch deletes by key. Deleting by the returned id, as
   `if (id != null) delete(id)` does, a lost reply on the last attempt leaves the resource.
6. **Idempotency is not enough by itself; where compensation is triggered matters as much.**
   Under the default reading, every minimal design takes the compensation out of the catch:
   the job owes it when it gives up, from recorded state, or a reconciliation does the
   cleanup. If a crashed attempt is not counted, the catch may keep it, provided it records
   what it owes and the job retries it. A retried, recorded compensation is needed as soon
   as a deletion can fail.
7. **Recording ids (`tx(S:L)`) saves no design with all four faults.** It does not cover the
   lost reply, nor a crash between the call and the record. It appears in a minimal design
   only when every reply comes back and nothing crashes.
8. **Read strictly, at-most-once breaks even in the best case of the current design.** If it
   means "each system creates once", compensating in the catch and then retrying creates
   twice by construction: a single refusal does it, with both keys. The two minimal designs
   hold the strict reading too.

## Runs

| Command | Output | Designs | Minimal designs | States | Time |
|---|---|---|---|---|---|
| `keel sketch --saga` | `saga.txt` | 608 | 2 | 0.26 M | 0.2 s |
| `--budget 1` | `saga-budget-1.txt` | 608 | the same 2 | 0.11 M | 0.1 s |
| `--attempts 3` | `saga-3-attempts.txt` | 608 | the same 2 | 0.94 M | 0.9 s |
| `--count-in-catch` | `saga-count-in-catch.txt` | 608 | 3 | 2.19 M | 1.5 s |
| `--comp-by-id` | `saga-comp-by-id.txt` | 608 | 1 (reconciliation) | 0.22 M | 0.3 s |
| `--count-in-catch --comp-by-id` | `saga-count-in-catch-comp-by-id.txt` | 608 | 1 (reconciliation) | 1.76 M | 2.1 s |
| `--props no-orphan,no-loss,at-most-once,created-once` | `saga-created-once.txt` | 608 | the same 2 | 0.26 M | 0.3 s |
| the same, `--count-in-catch` | `saga-created-once-count-in-catch.txt` | 608 | the same 2 | 2.21 M | 2.6 s |
| `--faults crash,refusal,lost-reply` | `saga-no-delete-fails.txt` | 608 | 2 | 0.13 M | 0.2 s |
| the same, `--count-in-catch` | `saga-no-delete-fails-count-in-catch.txt` | 608 | 3 | 1.00 M | 1.0 s |
| `--faults refusal,lost-reply` | `saga-no-crash-no-delete-fails.txt` | 608 | 3 | 0.04 M | 0.05 s |
| `--no-keys` | `saga-no-keys.txt` | 152 | 0 | 0.08 M | 0.1 s |
| `--no-keys --props no-orphan,no-loss` | `saga-no-keys-cleanup.txt` | 152 | 1 (reconciliation) | 0.02 M | 0.04 s |
| the same, `--faults refusal,delete-fails` | `saga-no-keys-cleanup-known-ids.txt` | 152 | 3 | 0.002 M | 0.003 s |

The search runs on one thread; times vary from run to run. They do not include the fault
sets of the current design, nor the "without" lines.

## Reading the traces

- A trace is a shortest run to the violation. For no-orphan and no-loss it ends where the run
  ends ("end: ..."), with what is still live; for at-most-once, at the second live resource.
- `L#1`, `L#2` are the first and second resources created at L.
- **A crash right after an attempt starts** only uses up that attempt: the shortest way to
  reach the last attempt.
- "catch: comp(P): no id for P" is the catch's `if (id != null)`: it had no reply. "nothing
  live to delete" means the key finds nothing.

## Limits

- **One transaction, two systems, a straight-line attempt.** No other transaction competes
  for the job or for the reconciliation, and the order `call(L); call(P); tx(B)` is fixed.
- **Attempts never overlap.** A retry job that takes a transaction whose first attempt is
  still running (no lease, a delay shorter than a slow call) runs the calls twice, which
  breaks at-most-once without keys; with keys, one attempt's catch can delete by key what the
  other is about to commit. Not modeled.
- **`tx(B)` never fails, and its outcome is always known.** A commit that fails after both
  calls would send the attempt to its catch (as a refusal of P does); a commit whose outcome
  is unknown could make the catch delete resources an active contract holds. Neither is
  modeled. In the known-ids run, this is why `comp(P)` is never needed: without a crash, a
  created P is always followed by the commit.
- **The catch does not tell a timeout from a refusal.** A design that stops retrying after
  an unknown outcome cannot be written.
- **A deletion's own outcome is always known.** A deletion whose reply is lost is harmless
  here (deleting again finds nothing), so it is not a fault.
- **Bounded faults:** at most two of each, N = 2 attempts. The minimal designs are the same
  with one of each, and with three attempts.
- **Minimality is by deleting operations.** Both minimal designs are minimal: the
  reconciliation (6) is smaller, but the owed compensation (9) does not contain it.
