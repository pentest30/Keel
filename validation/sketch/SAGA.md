# Saga variant of the sketch (`keel sketch --saga`)

The same experiment as `REPORT.md`, on another case: a contract creation that calls two
external systems, L then P, then commits locally. When an attempt fails, its catch block
compensates. A retry job scans the transactions still Planned, makes at most N attempts,
then marks them Failed. The questions: is that design sound, what are the smallest designs
that are, and what is the smallest change that makes the design as built sound?

The variant lives in `src/sketch_saga.rs`, runs with `keel sketch --saga`, and is kept by
`tests/sketch_saga.rs`. The outbox sketch (`src/sketch.rs`) is untouched: its search is not
reused, because its model, its stored counterexamples and its fairness analysis are written
for that sketch's components (handler, scan, broker, consumer). The saga space has 5,472
designs, so a plain search does: smallest first, every design not skipped is checked in full.

This is the second round. Since the first: the key is split into two capabilities (how a
call creates, and whether a resource can be found without its id); the design as built is
modelled and repaired (`--real`); two properties (`failed-is-clean`, `no-silent-orphan`) and
three faults (`--commit fails|unknown`, `--delete-fails always`) are added.

## The sketch

**Fixed.** One transaction, already recorded Planned. The attempt `call(L); call(P); tx(B)`:
`tx(B)` commits the contract with the ids of its two resources and marks the transaction
Complete, in one transaction. The retry job: when no attempt runs, it runs what it owes (see
below), else starts the next attempt, else gives up and marks the transaction Failed.

| Hole | Primitives |
|---|---|
| how each call creates | plain `call(L)`: every call creates; `call(L,or-return)`: create-or-return under a key the caller chooses (the transaction's); `call(L,replace)`: deletes what lives under the key, then creates |
| can each resource be found without its id | `find` (`call(L,find)`): a compensation or the reconciliation finds what lives under the key. A full listing of L compared with the local state counts the same. Without it, they need the id. |
| is each id recorded | `tx(S:L)` right after `call(L)`: the id is recorded in its own transaction; a later attempt does not call L again, it reuses the recorded id |
| which resources are compensated | `comp(L)`, `comp(P)`: a deletion, in reverse order (P, then L) |
| where compensation runs | in the catch of each failed attempt, and/or by the retry job when it gives up |
| what happens to a failed compensation | swallowed (tried once); or the compensation owed is recorded (`tx(S:owe ...)`) and the job retries it until it succeeds, before its next attempt or before marking Failed |
| is there a reconciliation | `reconcile(L,P)`: once the transaction is final, it deletes what no active contract holds, among what it can address: what lives under the key where there is `find`, otherwise the ids recorded locally |

**Size** is the number of operations: the three fixed ones, plus one per keyed creation
(`or-return` or `replace`), `find`, record, `comp`, place where compensation runs, owed
record and reconciliation. The space has (3 × 2)² × 4 × 19 × 2 = **5,472 designs** (152
without keys). A design with a `find` nothing uses (no compensation of that system, and no
reconciliation) behaves as the same design without it, one smaller; the search does not
check it again (972 such designs in the default run).

**The catch's conditions.** In the search, the catch compensates what it can address: what
lives under the key where there is `find`, otherwise the id the attempt holds. The design as
built adds two conditions, which are not holes of the search: `comp(L) if held` deletes L
only by the id the attempt holds (`if id > 0`), and `comp(P) if called` deletes P by the key,
but only when this attempt called P. A condition is not an operation: it adds nothing to the
size. The repair search (below) may change it.

**Designs named in this report:**

| Name | Design |
|---|---|
| as described, no key | `attempt: call(L); call(P); tx(B) \| catch: comp(P); comp(L) \| give-up: tx(Failed)` (size 6) |
| as described, keyed | the same with `call(L,or-return,find); call(P,or-return,find)`: the first round's "both keys" |
| as built | `attempt: call(L,replace,find); call(P,find); tx(B) \| catch: comp(P) if called; comp(L) if held \| give-up: tx(Failed)` (size 9), each deletion tried once, its error swallowed; an attempt is counted by its catch (`--count-in-catch`) |

## Readings

The description leaves these open. The flagged readings are stated in every output, and
were also run the other way.

| Open question | Reading chosen | Other reading |
|---|---|---|
| Who makes the first attempt? | The handler; the retry job makes the next ones. Both run the same program and catch. | – |
| Can the job start an attempt while another one runs (a slow handler)? | No: it takes a transaction only when no attempt runs on it (a lease, or a delay longer than any attempt). | Not modeled; see Limits. |
| Does the retry re-run the calls? | Yes, from the top, except a call whose id is recorded by `tx(S:X)`. | – |
| Does an unknown outcome count as done? | The fault "lost reply" lets the call take effect and loses the reply; the fault "refusal" changes nothing. The caller sees the same error in both. | – |
| Is a crashed attempt counted? | Yes: the job counts an attempt when it starts it. | `--count-in-catch`: the catch counts it, as its last step, so a crashed attempt is retried without being counted. The design as built counts this way, and `--real` implies it. |
| What does a deletion by key delete? | Every resource that lives under the key, each by its own deletion: with plain creation there can be two. | Deleting only one would leave more behind; the reading chosen is the favourable one. |
| Can the deletion inside a `replace` fail? | Yes, like any deletion: then the call fails and creates nothing. A lost reply after a replace: the old resource is deleted and the new one created. | A replace that never fails to delete would clean more. The smallest fault sets of the design as built do not depend on it: each also breaks it without a failed replace. |
| What is create-or-return after a deletion? | A key whose resource was deleted creates a new one. | – |
| What does at-most-once ask? | In every state, at most one live resource per system. Deleting, then creating again, is allowed. | `created-once`: each system creates at most one resource, ever. |
| How does the job run what it owes? | In one pass, each owed compensation by its own deletion; a failure stays owed when recorded, and is dropped when tried once. It compensates, then marks Failed; a crash in between makes it give up again, so a crash there is not modeled. | Marking Failed first would lose the compensation on a crash. |
| Which transactions does the job take? | Planned ones (and the one it is compensating at give-up). A compensation recorded as owed on a Complete transaction, after a commit whose outcome was unknown, is never run. | A job that ran owed compensations whatever the transaction's state would delete a Complete contract's resources, as the catch does. Not modeled. |
| Where is no-silent-orphan checked? | Where runs end or loop: during an attempt, a resource just created is held by no contract until the commit. | – |

## Faults

Each at most twice per run (`--budget 1|2`, default 2):

- **crash**: the service stops between any two operations of an attempt, including inside
  its catch. The catch does not run. The job's own steps work from recorded state, so a
  crash there only delays them, and is not modeled.
- **refusal**: a call fails; nothing happens.
- **lost-reply**: a call takes effect, but the reply is lost; the attempt fails without the
  id. With create-or-return and a live resource, nothing new is created.
- **delete-fails**: a deletion (a compensation's, the reconciliation's, or a replace's)
  fails; the resource stays.
- **commit-fails** (`--commit fails`): `tx(B)` commits nothing; the attempt fails and its
  catch runs.
- **commit-unknown** (`--commit unknown`): `tx(B)` commits, the transaction is Complete, but
  the caller sees an error; the catch runs.
- **delete-fails, always** (`--delete-fails always`): instead of two failed deletions, one
  resource whose every deletion fails. The run chooses it among the resources it tries to
  delete: the first deletion of any of them may be the one.

N = 2 attempts (`--attempts 1|2|3`). **Why two of each fault:** with one, two artifacts
appeared in the first round. A design that compensates in the catch and again at give-up,
each once, passed under `--count-in-catch`: only one deletion could fail. And with refusals
and failed deletions only, two attempts could not both fail. With two of each, both fall;
`tests/sketch_saga.rs` keeps the first. Under the default reading, one, two or three
attempts, and one or two of each fault, give the same minimal designs.

**Every run ends, or loops on a deletion that can never succeed.** Attempts, faults and
resources are bounded, and every step moves one of them one way. The one exception is
`--delete-fails always`: a recorded compensation, or the reconciliation, retries the doomed
deletion forever, in a state whose only step leads back to itself. `check` asserts that
these self-loops are the only cycles, and checks no-orphan, no-loss and no-silent-orphan on
the states where runs end or loop. A test checks it for every design under each reading,
with all six faults (one of each when crashed attempts are not counted, where the state
spaces are largest).

## Properties

| Code | Statement | Kind |
|---|---|---|
| `no-orphan` | every resource created at L or P ends attached to an active contract, or deleted | where runs end |
| `no-loss` | every transaction ends Complete, its contract holding a live resource at L and at P, or Failed with no resource left at either | where runs end |
| `at-most-once` | in every state, at most one live resource of the transaction at each system | safety |
| `created-once` | each system creates at most one resource for the transaction (on request) | safety |
| `failed-is-clean` | a transaction is marked Failed only if nothing of it lives at L or P (on request) | safety |
| `no-silent-orphan` | every live resource that no active contract holds is named by an owed compensation still pending (on request) | where runs end |

The default is the first three. For the designs it compares, `--real` also says how their
runs end: with a **silent orphan** (a resource held by no contract, that no owed
compensation names) or with a **visible debt** (such a resource, named by an owed
compensation still pending).

## The design as described

`keel sketch --saga` (`saga.txt`). The smallest sets of faults that break it: remove any
fault from one of these sets, and it holds every property.

| Calls | Breaks | Smallest sets of faults |
|---|---|---|
| no key | no-orphan, no-loss, at-most-once | `{crash}`, `{lost-reply}`, `{refusal, delete-fails}` |
| both create-or-return, found by key | no-orphan, no-loss | `{crash}`, `{refusal, delete-fails}`, `{lost-reply, delete-fails}` |

These are the first round's results: splitting the key changed neither.

**Without a key, a lost reply alone leaves an orphan**, beside a contract that succeeds:

```
the handler starts attempt 1 of 2
call(L) creates L#1, but the reply is LOST: the attempt fails without its id
catch: comp(P): holds no id for P, deletes nothing
catch: comp(L): holds no id for L, deletes nothing
the retry job starts attempt 2 of 2
call(L) creates L#2
call(P) creates P#1
tx(B): the contract commits with L#2 and P#1; the transaction is Complete
end: the transaction is Complete, its contract holding L#2 and P#1; still live, held by no active contract: L#1
```

**Without a key, a failed compensation on any attempt leaves an orphan, not only on the
last.** The retry creates another L, and the first is forgotten:

```
the handler starts attempt 1 of 2
call(L) creates L#1
call(P) REFUSED: nothing happens, the attempt fails
catch: comp(P): holds no id for P, deletes nothing
catch: comp(L): deleting L#1 FAILS: it stays, the error is swallowed
the retry job starts attempt 2 of 2
call(L) creates L#2
call(P) creates P#1
tx(B): the contract commits with L#2 and P#1; the transaction is Complete
end: the transaction is Complete, its contract holding L#2 and P#1; still live, held by no active contract: L#1
```

**Keyed, a failed compensation on the last attempt leaves an orphan:**

```
the handler starts attempt 1 of 2
call(L,or-return,find) creates L#1, but the reply is LOST: the attempt fails without its id
catch: comp(P) by key: nothing live to delete
catch: comp(L) by key deletes L#1
the retry job starts attempt 2 of 2
call(L,or-return,find) creates L#2, but the reply is LOST: the attempt fails without its id
catch: comp(P) by key: nothing live to delete
catch: comp(L) by key: deleting L#2 FAILS: it stays, the error is swallowed
retry job: 2 of 2 attempts used, gives up: marks the transaction Failed
end: the transaction is Failed; still live, held by no active contract: L#2
```

**Keyed, with deletions that never fail, a crash on the last attempt still leaves an
orphan** (`saga-no-delete-fails.txt`, where `{crash}` is the only smallest set):

```
the handler starts attempt 1 of 2
CRASH of the service: the attempt stops, its catch does not run
the retry job starts attempt 2 of 2
call(L,or-return,find) creates L#1
CRASH of the service: the attempt stops, its catch does not run
retry job: 2 of 2 attempts used, gives up: marks the transaction Failed
end: the transaction is Failed; still live, held by no active contract: L#1
```

The first crash only uses up attempt 1. The compensation lives in the catch, and a crash
skips the catch; the job then gives up without compensating.

**So does the described design hold with idempotent calls and deletions that never fail?**
Only under two more conditions, each checked:

| Keyed, deletions never fail, and... | Verdict | Where |
|---|---|---|
| a crashed attempt is counted (default) | breaks no-orphan: `{crash}` | `saga-no-delete-fails.txt` |
| a crashed attempt is not counted (`--count-in-catch`) | **holds**, and is minimal (1,895 states) | `saga-no-delete-fails-count-in-catch.txt`, solution 6 |
| nothing crashes | **holds**; there, even plain creation is enough, if the catch deletes by key: `call(L,find); call(P,find)` with `comp(P); comp(L)` in the catch is minimal at size 8 | `saga-no-crash-no-delete-fails.txt`, solution 1 |
| a crashed attempt is not counted, but there is no `find`: the catch deletes only by the id it holds | breaks no-orphan: a reply lost on the last attempt leaves its resource | `tests/sketch_saga.rs` |

## The design as built (`--real`)

`keel sketch --saga --real` (`saga-real.txt`): the design as built, counted in the catch.
L creates by replace, P plain; both can be found by key; the catch deletes P by the key once
the attempt called it, and L only by the id it holds; each deletion is tried once, its error
swallowed; the job gives up with `tx(Failed)` alone.

**It breaks no-orphan, no-loss and at-most-once.** Its smallest sets of faults:

| Faults | Breaks | Why |
|---|---|---|
| `{crash}` | no-orphan, at-most-once | P is created plain: a crash after `call(P)` skips the catch, the next attempt creates P#2 and commits it, and P#1 stays. L is protected: its replace deletes L#1. |
| `{lost-reply}` | no-orphan, no-loss | the reply of `call(L)` is lost on the last attempt: `comp(L) if held` holds no id, and does not use the key it could. The transaction ends Failed with L#2 live. A reply lost on an earlier attempt is harmless: the next replace deletes the resource. |
| `{refusal, delete-fails}` | no-orphan, no-loss | a deletion in the catch fails on the last attempt; tried once, nothing retries it. |

```
an attempt starts (0 of 2 counted so far, by the catches)
call(L,replace,find) creates L#1
call(P,find) creates P#1
CRASH of the service: the attempt stops, its catch does not run
an attempt starts (0 of 2 counted so far, by the catches)
call(L,replace,find) deletes L#1 and creates L#2
call(P,find) creates P#2
tx(B): the contract commits with L#2 and P#2; the transaction is Complete
end: the transaction is Complete, its contract holding L#2 and P#2; still live, held by no active contract: P#1
```

```
an attempt starts (0 of 2 counted so far, by the catches)
call(L,replace,find) creates L#1, but the reply is LOST: the attempt fails without its id
catch: comp(P) if called, by key: the attempt did not call P, deletes nothing
catch: comp(L) if held: holds no id for L, deletes nothing
catch: counts the attempt (1 of 2)
an attempt starts (1 of 2 counted so far, by the catches)
call(L,replace,find) deletes L#1 and creates L#2, but the reply is LOST: the attempt fails without its id
catch: comp(P) if called, by key: the attempt did not call P, deletes nothing
catch: comp(L) if held: holds no id for L, deletes nothing
catch: counts the attempt (2 of 2)
retry job: 2 of 2 attempts used, gives up: marks the transaction Failed
end: the transaction is Failed; still live, held by no active contract: L#2
```

With lost replies as the only fault, attempt 1 can fail only by one: that is why the trace
has two. The shortest trace for `{refusal, delete-fails}` ends with a replace that cannot
delete L#1; the set breaks the design without it too (two refusals, and the catch's deletion
of L#2 failing on the last attempt).

**The smallest change that makes it hold: two changes** (146 designs checked within two
changes). A change sets one hole, or one condition, of one system, or one choice about the
compensations.

| Repair | Changes | Without the first | Without the second |
|---|---|---|---|
| 1 | `call(P)` create-or-return, instead of plain; add the reconciliation | breaks at-most-once: the crash trace above | breaks no-orphan, no-loss: the lost-reply trace above |
| 2 | `call(P)` replace, instead of plain; add the reconciliation | the same | the same |

**And the operations it no longer needs:** each repaired design still holds without
`comp(P)`, and without `comp(L)`. Once the reconciliation runs, the catch's deletions only
shorten how long an orphan lives (which the model does not measure); without both, the
repaired design is the minimal design 3 or 4 of `saga.txt`. Neither condition of the catch
needs to change: lifting `if held` alone lets the catch delete the resource whose reply was
lost, but a deletion tried once can still fail on the last attempt. Other repairs take three
changes or more: the compensation owed at give-up, for one, is three (below, under a
deletion that always fails).

With `--commit fails` (`saga-real-commit-fails.txt`), `{delete-fails, commit-fails}` is a
fourth smallest set, and the repairs are the same.

## Reconciliation, or owed compensation?

Under the default properties both are minimal (below). The two new properties and the
always-failing deletion tell them apart.

**`failed-is-clean` excludes the reconciliation.** With `--props
no-orphan,no-loss,at-most-once,failed-is-clean` (`saga-failed-is-clean.txt`), only the
compensation owed at give-up remains (its four creation variants). The reconciliation marks
the transaction Failed, then cleans up.

**When one deletion always fails, no design holds no-orphan or no-loss**: 0 of 5,472
(`saga-delete-always-no-orphan.txt`). What is left to ask is whether the resource that cannot
be deleted stays named, and whether the transaction is marked Failed while it lives. With
`--delete-fails always --props failed-is-clean,no-silent-orphan,at-most-once`
(`saga-delete-always.txt`), the minimal designs are **the compensation owed at give-up** (four
variants), and, counted in the catch, the compensation recorded by the catch too
(`saga-delete-always-count-in-catch.txt`, eight). Asking only no-silent-orphan and
at-most-once gave the same four (a run not kept as a file).

**How the runs end, one deletion always failing** (`saga-real-delete-always.txt`, every
property checked):

| Design | Silent orphan | Visible debt | Example end |
|---|---|---|---|
| as built | **yes** | no | Complete, P#1 beside it (the crash trace) |
| as described, no key | **yes** | no | Complete, L#1 beside it |
| as described, keyed | **yes** | no | Failed, L#2 live |
| as built, `call(P)` create-or-return, and a reconciliation (the repair above) | **yes** | no | Failed, L#1 live; the reconciliation retries its deletion forever |
| reconciliation (minimal design 1) | **yes** | no | the same |
| owed at give-up (minimal design 5) | no | **yes** | still compensating, owing `comp(L) by key`; L#1 (owed); the job retries forever |
| owed in the catch (minimal counted in the catch) | no | **yes** | still Planned, owing `comp(L) by key` |
| as built, repaired for this fault (below) | no | **yes** | still Planned, owing `comp(L#1)` |

So **the designs that try a deletion once end with a silent orphan**: the resource is
forgotten. **The reconciliation does too, by the definition**: it finds the resource again on
every pass, and fails again, but records nothing. Its retries are visible only in its own
logs. **Only a recorded compensation keeps a visible debt**: the transaction never reaches
Failed (failed-is-clean holds), and it never ends either (no-loss breaks), with the owed
compensation naming what remains.

**The design as built, under this fault, needs three changes** (`saga-real-delete-always.txt`):
`call(P)` create-or-return (or replace), add the compensation at give-up, and record the
compensations owed (`tx(S:owe ...)`, retried until done). Without the first, a crash leaves
P#1 beside the contract; without the second or the third, the transaction is marked Failed
while L#2 lives. Each repaired design still holds without the compensation in the catch.

## A commit that fails, or whose outcome is unknown

**The expectation is confirmed: the catch deletes the resources of a Complete contract, and
no-loss breaks.** `{commit-unknown}` alone breaks no-loss in the described design, with or
without keys (`saga-commit-unknown.txt`), and in the design as built
(`saga-real-commit-unknown.txt`):

```
the handler starts attempt 1 of 2
call(L) creates L#1
call(P) creates P#1
tx(B) commits the contract with L#1 and P#1 (the transaction is Complete), but the caller sees an ERROR: the catch runs
catch: comp(P) deletes P#1
catch: comp(L) deletes L#1
end: the transaction is Complete, its contract holding L#1 (deleted) and P#1 (deleted); no resource left over
```

**The designs that hold:** the minimal designs do not change (`saga-commit-unknown.txt`, the
same eight): neither the reconciliation nor the compensation owed at give-up deletes from
the catch. Counted in the catch (`saga-commit-unknown-count-in-catch.txt`, the same twelve),
the compensation the catch records as owed holds too, but only through a reading: the job
runs owed compensations for Planned transactions only, so a compensation recorded on a
Complete transaction is never run. A job that runs them whatever the transaction's state
would delete the contract's resources just as the catch does.

**The design as built needs three changes** (`saga-real-commit-unknown.txt`): `call(P)`
create-or-return (or replace); record the compensations owed (the catch records them instead
of deleting); and add the reconciliation, or the compensation at give-up. Without the second,
no-loss breaks:

```
an attempt starts (0 of 2 counted so far, by the catches)
call(L,replace,find) creates L#1
call(P,or-return,find) creates P#1
tx(B) commits the contract with L#1 and P#1 (the transaction is Complete), but the caller sees an ERROR: the catch runs
catch: comp(P) if called, by key deletes P#1
CRASH of the service: the attempt stops, its catch does not run
end: the transaction is Complete, its contract holding L#1 and P#1 (deleted); no resource left over
```

The repairs with a reconciliation still hold without `comp(P)`, and without `comp(L)`: once
the catch deletes nothing, the reconciliation alone is enough.

**A commit that fails** (`--commit fails`) is handled like a refusal of P after both calls:
the catch deletes both resources, and the next attempt starts over. It adds
`{delete-fails, commit-fails}` to the smallest sets of the described design, and changes
neither the minimal designs (`saga-commit-fails.txt`) nor the repairs of the design as built.

## The minimal designs

`keel sketch --saga` (`saga.txt`):

| Size | Designs | Checked | Skipped (contain a valid design) | Idle `find` | Valid |
|---|---|---|---|---|---|
| 3 | 1 | 1 | 0 | 0 | 0 |
| 4 | 9 | 7 | 0 | 2 | 0 |
| 5 | 38 | 25 | 0 | 13 | 0 |
| 6 | 114 | 78 | 0 | 36 | 0 |
| 7 | 298 | 227 | 0 | 71 | 0 |
| 8 | 659 | 519 | 0 | 140 | **4** |
| 9 | 1,103 | 863 | 8 | 232 | 0 |
| 10 | 1,312 | 1,040 | 20 | 252 | 0 |
| 11 | 1,079 | 853 | 64 | 162 | **4** |
| 12 | 598 | 430 | 112 | 56 | 0 |
| 13 | 213 | 117 | 88 | 8 | 0 |
| 14 | 44 | 12 | 32 | 0 | 0 |
| 15 | 4 | 0 | 4 | 0 | 0 |

**The same two designs as in the first round, each in four variants.** Each call is
create-or-return or replace: under these properties the two are interchangeable. Each system
has `find`. Neither design compensates in the catch.

| Size | Design (create-or-return variant) | Recognized afterwards |
|---|---|---|
| 8 | `attempt: call(L,or-return,find); call(P,or-return,find); tx(B) \| catch: - \| give-up: tx(Failed) \| reconcile(L,P)` | idempotent calls + reconciliation, no compensation at all |
| 11 | `attempt: call(L,or-return,find); call(P,or-return,find); tx(B) \| catch: - \| give-up: tx(S:owe comp(P), comp(L)); tx(Failed)` | idempotent calls + compensation driven by durable state: the job, when it gives up, records what it owes and retries it until done |

The same eight come out with one fault of each kind (`saga-budget-1.txt`) and with three
attempts (`saga-3-attempts.txt`).

**What each capability is for**, from the "without …" lines:

| Without | In the reconciliation design | In the owed-at-give-up design |
|---|---|---|
| create-or-return on `call(L)` (or `call(P)`) | breaks at-most-once only: a reply is lost, the retry creates L#2 beside L#1; the reconciliation deletes L#1 later | breaks no-orphan and at-most-once: the retry succeeds, the transaction is Complete, the job never gives up, and L#1 stays |
| `find` at L (or P) | breaks no-orphan, no-loss: the reply of the last attempt's `call(L,or-return)` is lost, and nothing can name L#1 | the same |
| the reconciliation | breaks no-orphan, no-loss: the last attempt's reply is lost; Failed, L#1 live | – |
| `comp(P)` (or `comp(L)`) | – | breaks no-orphan, no-loss: the job owes only the other one |
| the owed record (compensations tried once) | – | breaks no-orphan, no-loss: the job's one try fails |

So **`find` names a resource whose reply was lost; an idempotent creation prevents the
duplicate**, and, when cleanup runs only at give-up, it is also what cleans up: a later
attempt that succeeds leaves the earlier resource beside a Complete contract, and no
compensation runs on a Complete transaction.

### When a crashed attempt is not counted (`--count-in-catch`)

Twelve minimal designs (`saga-count-in-catch.txt`): the eight, and, in four variants, size 11:

```
attempt: call(L,or-return,find); call(P,or-return,find); tx(B) | catch: tx(S:owe comp(P), comp(L)) | give-up: tx(Failed)
```

The catch records the compensation owed, and the job retries it before its next attempt. A
crash skips the catch, but the crashed attempt is not counted, so another attempt runs, and
the last counted attempt always went through its catch.

### The stricter reading of at-most-once (`created-once`)

With `--props no-orphan,no-loss,at-most-once,created-once` (`saga-created-once.txt`, and the
same with `--count-in-catch`), **two minimal designs: the create-or-return variants**. A
replace creates again by construction, so every replace variant falls, and so does the design
as built (its L replaces). The described design, keyed, breaks `created-once` on a single
refusal: its catch deletes L#1, and the retry creates L#2.

### When deletions never fail (`--faults crash,refusal,lost-reply`)

The owed record is no longer needed: `give-up: comp(P); comp(L); tx(Failed)`, tried once, is
minimal at size 10 (`saga-no-delete-fails.txt`). The catch still is not enough: a crash on the
last attempt skips it. With `--count-in-catch` too, the described design, keyed, becomes
minimal (`saga-no-delete-fails-count-in-catch.txt`).

### Cleanup alone (`--props no-orphan,no-loss`)

**The reconciliation needs `find`, but not an idempotent creation**: `call(L,find);
call(P,find)` with `reconcile(L,P)` is minimal at size 6 (`saga-cleanup.txt`). The
compensation owed at give-up still needs both (the four variants at size 11), for the reason
above.

## Is a reconciliation necessary?

| Assumptions | Minimal designs | Reconciliation |
|---|---|---|
| keyed calls and `find`, the default properties and faults | reconciliation, or compensation owed at give-up | **not necessary** |
| the same, with failed-is-clean | compensation owed at give-up | **excluded**: it marks Failed before cleaning up |
| one deletion always fails, no-silent-orphan and failed-is-clean | compensation owed (at give-up; in the catch too if a crash is not counted) | **excluded**: it leaves what it cannot delete silent |
| a commit whose outcome is unknown | the same as the default | **not necessary** |
| cleanup only (no-orphan, no-loss), creation plain | `reconcile(L,P)` with `find`, size 6 | **necessary**: after a crash, the retry creates again and succeeds, and only the reconciliation deletes what stays beside a Complete contract |
| no keys (`--no-keys`: no keyed creation, no `find`), all four faults | none: at-most-once cannot hold | – |
| no keys, cleanup only (`saga-no-keys-cleanup.txt`) | **none** | cannot help: without `find`, it cannot see a resource whose reply was lost |
| no keys, no crash and no lost reply: every id comes back (`saga-no-keys-cleanup-known-ids.txt`) | reconciliation with `tx(S:L)`; `catch: tx(S:owe comp(L))`; `tx(S:L)` + `give-up: tx(S:owe comp(L))` | not necessary |

**Every minimal design with the four faults has `find` on both systems**: a resource whose
reply was lost has no id anywhere (not in memory, not in a record: `tx(S:P)` comes after the
call), and only `find` names it. Given `find`, the reconciliation and the owed compensation
are alternatives under the default properties. It becomes necessary only where a creation
stays plain, and then at-most-once cannot hold.

**This changes one answer of the first round.** There, without keys, the reconciliation alone
held no-orphan and no-loss, and with deletion by id only (`--comp-by-id`) it was the only
design left. In both, the reconciliation could see every resource, while the compensation
could not. With `find` as one capability for both, as asked, these cases are gone: the
`--comp-by-id` reading is now a design without `find`, and the two outputs of that reading
are removed.

**No local mechanism restores at-most-once without an idempotent creation, unless the catch
deletes by key, nothing crashes and no deletion fails.** A lost reply or a crash, then a
retry, makes two live resources at a plain system. The reconciliation deletes the extra one later; it cannot prevent
it.

**What the reconciliation assumes.** It must tell the transaction's resources at L and P
apart from others, and act only once the transaction is final. With many transactions, it
must also not delete a resource of one that is still running. The model has one transaction,
so it checks none of this.

## Where the model departs from the expectation

The first round's expectation: *the current design breaks no-orphan as soon as a call is not
idempotent, or a compensation fails on the last attempt.*

1. **Confirmed: a call without a key breaks no-orphan.** A lost reply alone does it, or a crash
   alone. It also breaks at-most-once.
2. **Confirmed: a compensation that fails on the last attempt breaks no-orphan**, keyed.
3. **Broader than expected: without a key, a compensation that fails on any attempt breaks
   it**, not only on the last.
4. **A cause the expectation does not name: a crash during the last attempt**, unless a crashed
   attempt is not counted.
5. **The opposite direction holds only under conditions**: idempotent calls, deletions that
   never fail, a crashed attempt not counted (or no crash), *and* deletion by key.

This round's expectations, and what the model says:

6. **The design as built: the expectation that it breaks is confirmed, by three separate
   causes.** P's plain creation makes a crash alone enough (`{crash}`): L's replace protects L
   from the same crash, nothing protects P. The catch's `if held` makes a lost reply alone
   enough (`{lost-reply}`), although L can be found by its key. And a deletion tried once
   makes `{refusal, delete-fails}` enough.
7. **The smallest repair leaves the catch alone.** Two changes: make `call(P)` idempotent, add
   a reconciliation. The catch's two conditions do not need to change, and its deletions become
   optional.
8. **Reconciliation and owed compensation are not interchangeable once the properties ask
   more.** Under failed-is-clean, or a deletion that always fails, only the owed compensation
   remains. The reconciliation, retried forever, still leaves a silent orphan: it finds the
   resource on every pass, but nothing records that it is owed.
9. **Confirmed: a commit whose outcome is unknown makes the catch delete a Complete
   contract's resources** (`{commit-unknown}` alone, no-loss). The designs that hold are those
   whose catch deletes nothing; a catch that records what it owes holds only if the job checks
   the transaction is still Planned before compensating.
10. **Replace and create-or-return differ only for created-once.** Under the other properties
    they are interchangeable; read strictly, at-most-once rules out every replace, L's in the
    design as built included.
11. **Recording ids (`tx(S:L)`) saves no design with all four faults.** It does not cover the
    lost reply, nor a crash between the call and the record. It appears in a minimal design
    only when every reply comes back and nothing crashes.

## Runs

| Command (`keel sketch --saga` ...) | Output | Designs | Minimal designs | States | Time |
|---|---|---|---|---|---|
| – | `saga.txt` | 5,472 | 8 | 2.07 M | 0.5 s |
| `--budget 1` | `saga-budget-1.txt` | 5,472 | the same 8 | 0.92 M | 0.3 s |
| `--attempts 3` | `saga-3-attempts.txt` | 5,472 | the same 8 | 8.14 M | 1.8 s |
| `--count-in-catch` | `saga-count-in-catch.txt` | 5,472 | 12 | 19.1 M | 9.8 s |
| `--props no-orphan,no-loss,at-most-once,created-once` | `saga-created-once.txt` | 5,472 | 2 | 2.24 M | 0.5 s |
| the same, `--count-in-catch` | `saga-created-once-count-in-catch.txt` | 5,472 | the same 2 | 20.5 M | 11.0 s |
| `--faults crash,refusal,lost-reply` | `saga-no-delete-fails.txt` | 5,472 | 8 | 1.04 M | 0.3 s |
| the same, `--count-in-catch` | `saga-no-delete-fails-count-in-catch.txt` | 5,472 | 12 | 7.38 M | 1.6 s |
| `--faults refusal,lost-reply` | `saga-no-crash-no-delete-fails.txt` | 5,472 | 13 | 0.28 M | 0.2 s |
| `--props no-orphan,no-loss` | `saga-cleanup.txt` | 5,472 | 5 | 1.79 M | 0.4 s |
| `--props no-orphan,no-loss,at-most-once,failed-is-clean` | `saga-failed-is-clean.txt` | 5,472 | 4 | 2.24 M | 0.6 s |
| `--commit fails` | `saga-commit-fails.txt` | 5,472 | the same 8 | 3.18 M | 0.8 s |
| `--commit unknown` | `saga-commit-unknown.txt` | 5,472 | the same 8 | 2.27 M | 0.6 s |
| `--commit unknown --count-in-catch` | `saga-commit-unknown-count-in-catch.txt` | 5,472 | the same 12 | 23.5 M | 15.5 s |
| `--delete-fails always` | `saga-delete-always-no-orphan.txt` | 5,472 | 0 | 1.53 M | 0.4 s |
| `--delete-fails always --props failed-is-clean,no-silent-orphan,at-most-once` | `saga-delete-always.txt` | 5,472 | 4 | 1.51 M | 0.3 s |
| the same, `--count-in-catch` | `saga-delete-always-count-in-catch.txt` | 5,472 | 8 | 12.0 M | 2.3 s |
| `--no-keys` | `saga-no-keys.txt` | 152 | 0 | 0.05 M | 0.01 s |
| `--no-keys --props no-orphan,no-loss` | `saga-no-keys-cleanup.txt` | 152 | 0 | 0.05 M | 0.01 s |
| the same, `--faults refusal,delete-fails` | `saga-no-keys-cleanup-known-ids.txt` | 152 | 3 | 0.003 M | 0.001 s |

| Command (`keel sketch --saga --real` ...) | Output | Fewest changes | Repairs | Designs checked | Time |
|---|---|---|---|---|---|
| – | `saga-real.txt` | 2 | 2 | 146 | 0.3 s |
| `--commit fails` | `saga-real-commit-fails.txt` | 2 | 2 | 146 | 1.0 s |
| `--commit unknown` | `saga-real-commit-unknown.txt` | 3 | 4 | 720 | 1.7 s |
| `--delete-fails always --props failed-is-clean,no-silent-orphan,at-most-once` | `saga-real-delete-always.txt` | 3 | 2 | 720 | 0.8 s |

The search runs on one thread; times vary from run to run. They do not include the fault
sets of the described designs, nor the "without" lines.

## Reading the traces

- A trace is a shortest run to the violation. For no-orphan, no-loss and no-silent-orphan it
  ends where the run ends ("end: ..."), with what is still live; for at-most-once, at the
  second live resource; for failed-is-clean, at the state marked Failed.
- `L#1`, `L#2` are the first and second resources created at L.
- **A crash right after an attempt starts** only uses up that attempt: the shortest way to
  reach the last attempt.
- "holds no id for L" is the catch's `if (id > 0)`: it had no reply. "by key: nothing live
  to delete" means the key finds nothing. "if called, by key: the attempt did not call P" is
  the as-built condition on P.
- "(owed)" after an orphan: an owed compensation still pending names it. "(deleted)" after a
  Complete contract's resource: the contract holds a resource that no longer exists.
- "the run loops here": with `--delete-fails always`, the job or the reconciliation retries
  the doomed deletion forever.
- In the `.txt` outputs, a smallest set of faults is written in braces, `{crash}`; in this
  file, every such set is in a code span.

## Limits

- **One transaction, two systems, a straight-line attempt.** No other transaction competes
  for the job or for the reconciliation, and the order `call(L); call(P); tx(B)` is fixed.
- **Attempts never overlap.** A retry job that takes a transaction whose first attempt is
  still running (no lease, a delay shorter than a slow call) runs the calls twice: with a
  plain creation that breaks at-most-once; with a replace, one attempt deletes what the other
  is about to commit. Not modeled.
- **The catch does not tell a timeout from a refusal, nor a commit that failed from one
  whose outcome is unknown.** A design that checks the transaction's state before
  compensating cannot be written; the job's check (it takes Planned transactions only) is the
  only one.
- **A deletion's own outcome is always known.** A deletion whose reply is lost is harmless
  here (deleting again finds nothing), so it is not a fault.
- **Bounded faults:** at most two of each, N = 2 attempts. The minimal designs are the same
  with one of each, and with three attempts.
- **Minimality is by deleting operations.** Both kinds of minimal design are minimal: the
  reconciliation (8) is smaller, but the owed compensation (11) does not contain it.
- **A repair is the fewest changes, up to six.** A change sets one hole or one condition of
  one system, or one choice about the compensations. Among the designs at that distance, all
  are listed; a repair that changes more is not.
