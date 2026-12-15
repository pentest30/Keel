# Synthesis from a sketch of primitives

An experiment apart from the catalogue: can Keel find the outbox and the idempotent consumer
when neither is named? The catalogue and its synthesis (`src/synthesis.rs`) are untouched. The
experiment lives in `src/sketch.rs`, runs with `keel sketch`, and is kept by `tests/sketch.rs`.

## The sketch

**Fixed components:** a request handler, its database, a broker and a consumer. Each runs a
straight-line program of primitive operations; the programs themselves are the holes.

| Hole | Primitives |
|---|---|
| which writes share a transaction | the handler writes `B` (the business write, mandatory) and, optionally, `O` (a row recording the message): `tx(B+O)`, `tx(B); tx(O)`, `tx(O); tx(B)` or `tx(B)` alone |
| who sends, and when | the handler, with `send` anywhere in its program (before or after its commit); and/or a **scan**: a loop over the rows of one table that runs a body on each row not yet marked |
| when a row is marked | in the scan's body, before or after its `send`; or by the handler, with `mark(O)` |
| what the consumer records, and in which transaction | the effect `E` (mandatory) and the message id `I`: `tx(E+I)`, `tx(E); tx(I)`, `tx(I); tx(E)` or `tx(E)` alone. `check(I)` skips the transactions that follow when the id is already recorded |
| when the consumer acknowledges | `ack` anywhere in its program, or never |

Each primitive appears at most once per program. That gives 60 handler programs, 5 scans (none,
or a body among `send`, `mark`, `send; mark`, `mark; send`) and 60 consumer programs: **18,000
designs**.

**What the vocabulary gives.** The scan and `check(I)` are primitives: the scan is "a loop over
the unmarked rows of a table". The vocabulary names neither a relay nor a deduplicating consumer,
and no combination of primitives. Which table the scan reads, what its body does, whether `O`
shares the business transaction, and what the consumer records are all holes.

**Choices that shape the result:**

- The effect `E` leaves no trace of the message: it is an increment, not a row keyed by the
  message. So only `I` can be checked.
- By default, the business write leaves no per-request row: it updates shared state, so a scan
  can only read `O`. With `--business-row`, the business row is per request, and a scan can
  read it and mark it. The sketch then has 32,400 designs.

**Faults.**

- One crash, of the service (handler and scan together) or of the consumer, between any two
  operations. The transaction in progress is lost, and an unacknowledged message goes back to
  the broker.
- One lost acknowledgement: the broker keeps the message.
- One or two messages, no client retry.

**Fairness** is strong: per request, per message, for the scan and for the consumer. Faults are
never forced.

The broker counts up to 5 copies of a message exactly, then "at least 5". A design that sends a
bounded number of times never reaches that bound: at most 4 copies (one inline send, two from a
scan cut by the crash, one from the lost ack).

## Properties

| Code | Statement | Kind | Asked |
|---|---|---|---|
| `no-loss` | every request whose business write committed eventually has its effect | liveness | first round |
| `at-most-once` | no request has its effect twice | safety | first round |
| `ack-after-persist` | the consumer acknowledges a message only once its effect is committed | safety | first round |
| `no-ghost` | in every state, an effect for request k implies that k's business write committed | safety | second round |
| `quiescence` | under fairness, after finitely many crashes, every delivered message ends up acknowledged and every `O` row ends up marked | liveness | second round |
| `rows-settle` | every business row a scan reads ends up marked | liveness | my addition, see below |

`--strict` checks the first five; `--rows-settle` checks all six.

## The search

- **Size** is the number of primitive operations. The scan counts 1, plus its body.
- **Smallest first.** A design one operation larger than a valid or skipped design is skipped:
  it contains a smaller valid design, so it cannot be minimal. Every valid design that is
  checked is therefore minimal: removing any one of its operations breaks a property. `B` and
  `E` cannot be removed. Each solution comes with these removals and their counterexamples,
  the "without …" lines.
- **Recognition after the search.** The patterns (outbox, inbox, polling publisher, send before
  commit) are named only on the minimal designs, once the search is over. The search never uses
  them.
- **Counterexample-guided.** The first implementation explored each design's whole state space
  before checking its properties. With two messages, that took 406 s, more than a few minutes.
  Three changes followed:
  1. **Safety on the fly:** the exploration stops at the first state that breaks a safety
     property, and keeps the shortest run to it.
  2. **Counterexamples reused:** a safety counterexample is stored as the operations it ran:
     the handler and consumer program prefixes, and the scan's table and body prefix. Any design
     that starts with the same operations replays the same run, and is rejected without being
     explored. Where the run went past the end of a program (the consumer finished, or the scan
     completed a body), the design must match that program exactly.
  3. **One message before two:** with two messages, each design is first tried with one. A
     one-message safety counterexample is also a run of the two-message model, in which the
     second request has not started yet.

  The guided search and the exhaustive one (`--exhaustive`, still checking safety on the fly)
  find the same solutions in all eight configurations. `tests/sketch.rs` checks this for every
  one-message configuration, and for two messages with `--strict`.

## Run 1: the business write leaves no row (`keel sketch --messages 2 --strict`)

| Size | Designs | Checked | Skipped | Valid |
|---|---|---|---|---|
| 2 | 1 | 1 | 0 | 0 |
| 3 | 14 | 14 | 0 | 0 |
| 4 | 95 | 95 | 0 | 0 |
| 5 | 398 | 398 | 0 | 0 |
| 6 | 1,118 | 1,118 | 0 | 0 |
| 7 | 2,242 | 2,242 | 0 | 0 |
| 8 | 3,444 | 3,444 | 0 | 0 |
| 9 | 4,448 | 4,448 | 0 | **1** |
| 10 | 4,440 | 4,436 | 4 | 0 |
| 11 | 1,800 | 1,794 | 6 | 0 |

**The three solutions of the first round fall**, each on the property expected:

| First-round solution | Breaks | Shortest counterexample |
|---|---|---|
| `send; tx(B)` · no scan · `check(I); tx(E+I)` | no-ghost | the handler sends; the consumer receives and commits `tx(E+I)`; `B` is not committed yet |
| `tx(O); tx(B)` · `scan(O){send}` · `check(I); tx(E+I)` | no-ghost | the handler commits `tx(O)`; the scan sends; the consumer commits `tx(E+I)`; `B` is not committed yet |
| `tx(B+O)` · `scan(O){send}` · `check(I); tx(E+I)` | quiescence | the scan resends the same row forever, and no delivery is ever acknowledged |

**No crash is needed** for the first two. Because `no-ghost` holds "in every state", it already
catches the effect that comes before the commit. A crash between the send (or `tx(O)`) and
`tx(B)` makes that state permanent; the shortest run does not need one.

**One minimal solution:**

| Size | Design | Recognized afterwards |
|---|---|---|
| 9 | `handler: tx(B+O)` · `scan(O){send; mark}` · `consumer: check(I); tx(E+I); ack` | transactional outbox + idempotent consumer (inbox) |

It is verified on all five properties, in 2,015 states and 4,365 transitions. Its "without …"
lines:

| Without | Breaks | Shortest counterexample |
|---|---|---|
| `O` in the business transaction | no-loss | both requests commit `tx(B)`; nothing is ever sent |
| the scan's `send` | no-loss | the scan marks the row without sending it |
| the scan's `mark` | quiescence | the scan resends the same row forever |
| `check(I)` | at-most-once | the consumer commits `tx(E+I)` and crashes before its ack; the redelivered message applies the effect again |
| `I` in the consumer's transaction | at-most-once | the same, with nothing to check |
| the consumer's `ack` | quiescence | every delivery ends without an ack, and the broker redelivers forever |

The same results come out with one message. The near misses fail as expected (`tests/sketch.rs`):

| Near miss | Breaks |
|---|---|
| send after the commit, no scan | no-loss (crash in between) |
| the scan marks, then sends | no-loss |
| `tx(O); tx(B)` | no-ghost |
| the id in its own transaction, after the effect | at-most-once |
| the id before the effect | ack-after-persist and no-loss (the redelivered message is skipped and acknowledged, and its effect never comes) |
| `ack` before the effect | ack-after-persist |

## Run 2: the business row can be scanned (`--strict --business-row`)

| Size | Designs | Checked | Skipped | Valid |
|---|---|---|---|---|
| 2 | 1 | 1 | 0 | 0 |
| 3 | 14 | 14 | 0 | 0 |
| 4 | 97 | 97 | 0 | 0 |
| 5 | 428 | 428 | 0 | 0 |
| 6 | 1,332 | 1,332 | 0 | 0 |
| 7 | 3,164 | 3,164 | 0 | **1** |
| 8 | 5,988 | 5,979 | 9 | 0 |
| 9 | 8,896 | 8,860 | 36 | **1** |
| 10 | 8,880 | 8,802 | 78 | 0 |
| 11 | 3,600 | 3,534 | 66 | 0 |

The four first-round solutions fall: the three above, plus `tx(B)` · `scan(B){send}` ·
`check(I); tx(E+I)`, which never acknowledges and breaks quiescence.

**Two minimal solutions:**

| Size | Design | Recognized afterwards |
|---|---|---|
| 7 | `handler: tx(B)` · `scan(B){send}` · `consumer: check(I); tx(E+I); ack` | polling publisher on the business rows, **never marking**, + inbox |
| 9 | the outbox and the inbox, as in run 1 | transactional outbox + inbox |

**Is there a solution without an `O` row, and at what size?** Yes, at size 7, two operations
smaller than the outbox. But it is not a sound design. It resends every business row forever,
and passes only because `quiescence` asks *`O` rows* to end marked: it has none, and the
consumer acknowledges every copy. Its "without …" lines: without the scan, no-loss breaks;
without `check(I)` or `I`, at-most-once; without the `ack`, quiescence.

**The same, with scanned business rows required to end marked (`--rows-settle --business-row`).**
This is my addition: `quiescence` applied to the rows a scan reads, not only to `O`.

| Size | Designs | Checked | Skipped | Valid |
|---|---|---|---|---|
| 2 – 7 | 5,036 | 5,036 | 0 | 0 |
| 8 | 5,988 | 5,988 | 0 | **1** |
| 9 | 8,896 | 8,889 | 7 | **1** |
| 10 | 8,880 | 8,854 | 26 | 0 |
| 11 | 3,600 | 3,564 | 36 | 0 |

The never-marking scan falls on `rows-settle`: after one delivery, acknowledged, the scan
picks row 1 and sends it again, forever. Two minimal solutions remain:

| Size | Design | Recognized afterwards |
|---|---|---|
| 8 | `handler: tx(B)` · `scan(B){send; mark}` · `consumer: check(I); tx(E+I); ack` | polling publisher on the business rows + inbox |
| 9 | `handler: tx(B+O)` · `scan(O){send; mark}` · `consumer: check(I); tx(E+I); ack` | transactional outbox + inbox |

So **the solution without an `O` row is the polling publisher: the business table serves as the
outbox, with a mark on its rows, at size 8, one operation smaller than the outbox.** The outbox
stays minimal: it scans another table, so it does not contain the polling publisher. The polling
publisher's "without …" lines: without the scan's `send`, no-loss breaks; without its `mark`,
rows-settle; without `check(I)` or `I`, at-most-once; without the `ack`, quiescence.

## Variants

Three variants, each behind its own flag. Without the flags, the runs above are unchanged:
the same solutions, sizes and counts.

### `--updates`: two changes to one business row

**What changes in the model.** The two requests now change the same business row. Each change
is its own request, with its own `O` row and its own message id. The business row holds only
its last change and one mark; a new change clears the mark. A scan of the business table reads
the row's last change while the row is unmarked, and sends that change's message. The flag
implies a scannable business row and two messages.

**Properties.** `every-change` replaces `no-loss`: every committed change eventually has its
effect. The other five are those of `--rows-settle`. With `--deletes`, the change committed
second deletes the row, and a scan no longer finds it.

| Size | Designs | Checked | Skipped | Valid |
|---|---|---|---|---|
| 2 – 8 | 11,024 | 11,024 | 0 | 0 |
| 9 | 8,896 | 8,896 | 0 | **1** |
| 10 | 8,880 | 8,876 | 4 | 0 |
| 11 | 3,600 | 3,594 | 6 | 0 |

`--deletes` gives the same table and the same solution.

**The polling publisher falls on every-change**, with no crash:

```
handler: tx(B) | scan: scan(B){send; mark} | consumer: check(I); tx(E+I); ack
  breaks every-change
      request 1: handler commits tx(B)
      request 2: handler commits tx(B)
      scan reads the business row: its last change is change 2
      scan sends message 2
      scan marks the business row
      broker delivers message 2 ... commits tx(E+I) ... ack
      then nothing more can happen
```

Change 1 is overwritten before any scan reads it. With `--deletes`, the run is shorter: both
changes commit, the row is gone, and neither change is ever sent.

**One minimal solution, size 9:** the outbox and the inbox, as in run 1. Its "without …"
lines are those of run 1, with every-change in place of no-loss:

| Without | Breaks |
|---|---|
| `O` in the business transaction | every-change |
| the scan's `send` | every-change |
| the scan's `mark` | quiescence |
| `check(I)` | at-most-once |
| `I` in the consumer's transaction | at-most-once |
| the consumer's `ack` | quiescence |

So the outbox is the smallest solution once a row can change twice: its `O` rows are a log of
changes, and the business row is not.

**What the sketch cannot write.** A business row with a version column, or a history table,
would be a log of changes too. Neither is a primitive here.

### `--consumers 2`: two concurrent consumers

**What changes in the model.** Two consumers run the same program, each on its own message.
A message the broker holds twice can be in both at once. Duplicates come from the producer
side: the scan sends a row, the service crashes before the mark, and the scan sends it again.

**A new primitive: the unique constraint.** `tx(E+I!)` inserts the id under a unique
constraint, in the same transaction as the effect. If the id is already there, the whole
transaction aborts and the consumer skips what follows. `tx(I!)` does the same for the id
alone. The constraint counts as one operation. The space grows to 32,700 designs.

"The check inside the transaction" is the same thing, in this model. Each step is atomic, so a
check inside the transaction is a conditional insert, which is what `tx(E+I!)` does. In a real
database under READ COMMITTED, a plain `SELECT` then `INSERT` in one transaction does not stop
the race; it takes the constraint, a lock, or serializable isolation.

One message:

| Size | Designs | Checked | Skipped | Valid |
|---|---|---|---|---|
| 2 – 8 | 9,928 | 9,928 | 0 | 0 |
| 9 | 7,068 | 7,068 | 0 | **1** |
| 10 | 8,024 | 8,017 | 7 | 0 |
| 11 | 5,880 | 5,862 | 18 | 0 |
| 12 | 1,800 | 1,782 | 18 | 0 |

Two messages give the same table, row for row, and the same solution and fallen design
(`consumers-2-2.txt`). It is the costliest run of the experiment: 203 M states in 12 minutes.

**The inbox with a separate check falls on at-most-once:**

```
handler: tx(B+O) | scan: scan(O){send; mark} | consumer: check(I); tx(E+I); ack
  breaks at-most-once
      request 1: handler commits tx(B+O)
      scan picks row 1
      scan sends message 1
      CRASH of the service: requests in progress and the scan stop
      scan picks row 1
      scan sends message 1
      broker delivers message 1 to the consumer
      consumer, message 1: check(I): not recorded
      broker delivers message 1 to the second consumer
      second consumer, message 1: check(I): not recorded
      consumer, message 1: commits tx(E+I)
      second consumer, message 1: commits tx(E+I)
```

**One minimal solution, size 9:**

| Size | Design | Recognized afterwards |
|---|---|---|
| 9 | `handler: tx(B+O)` · `scan(O){send; mark}` · `consumer: tx(E+I!); ack` | transactional outbox + idempotent consumer (inbox) with a unique constraint |

The consumer has no `check(I)`: the constraint replaces it, at the same size (`tx(E+I!)` is 3
operations, `check(I); tx(E+I)` is 3 too). `check(I); tx(E+I!)` is valid but not minimal: it
contains the solution. Its "without …" lines:

| Without | Breaks |
|---|---|
| `O` in the business transaction | no-loss |
| the scan's `send` | no-loss |
| the scan's `mark` | quiescence |
| the unique constraint | at-most-once (the race above) |
| `I` in the consumer's transaction | at-most-once |
| the consumer's `ack` | quiescence |

### `--keyed-effect`: the effect is keyed by the message

**What changes in the model.** Writing the effect of a message twice leaves one effect: an
upsert keyed by the message id, say. At-most-once then holds by construction for any
consumer: it asks that no message have its effect twice, and the model can no longer write it
twice. What still matters is everything else: no-loss, ack-after-persist, no-ghost and
quiescence.

| Size | Designs | Checked | Skipped | Valid |
|---|---|---|---|---|
| 2 – 6 | 1,626 | 1,626 | 0 | 0 |
| 7 | 2,242 | 2,242 | 0 | **1** |
| 8 | 3,444 | 3,433 | 11 | 0 |
| 9 | 4,448 | 4,399 | 49 | 0 |
| 10 | 4,440 | 4,338 | 102 | 0 |
| 11 | 1,800 | 1,710 | 90 | 0 |

The same with one and two messages.

**One minimal solution, size 7, without `I` or `check(I)`:**

| Size | Design | Recognized afterwards |
|---|---|---|
| 7 | `handler: tx(B+O)` · `scan(O){send; mark}` · `consumer: tx(E); ack` | transactional outbox + idempotent write (the effect is keyed by the message) |

The outbox and inbox of run 1 still holds every property, but contains this solution, so it is
no longer minimal. Its "without …" lines:

| Without | Breaks |
|---|---|
| `O` in the business transaction | no-loss |
| the scan's `send` | no-loss |
| the scan's `mark` | quiescence |
| the consumer's `ack` | quiescence |

## Time and space

Wall-clock times on 12 threads; they vary by about 30 % from one run to the next.

| Configuration | Designs | Skipped | Replayed a counterexample | Failed on one message | Full checks | States, guided | States, exhaustive | Time, guided | Time, exhaustive |
|---|---|---|---|---|---|---|---|---|---|
| first round, 2 msg | 18,000 | 649 | 13,802 | 600 | 2,949 | 10.5 M | 14.4 M | 8.8 s | 9.5 s |
| run 1 (`--strict`), 1 msg | 18,000 | 10 | 14,583 | – | 3,407 | 0.15 M | 0.62 M | 0.15 s | 0.26 s |
| run 1 (`--strict`), 2 msg | 18,000 | 10 | 14,583 | 567 | 2,840 | 7.9 M | 9.8 M | 7.0 s | 7.8 s |
| run 2 (`--strict --business-row`), 1 msg | 32,400 | 189 | 27,131 | – | 5,080 | 0.31 M | 1.43 M | 0.34 s | 0.56 s |
| run 2 (`--strict --business-row`), 2 msg | 32,400 | 189 | 27,131 | 882 | 4,198 | 18.6 M | 23.5 M | 19.3 s | 17.0 s |
| `--rows-settle --business-row`, 2 msg | 32,400 | 69 | 27,177 | 882 | 4,272 | 26.6 M | 31.5 M | 27.3 s | 27.0 s |

The variants were run guided only:

| Variant | Designs | Skipped | Replayed a counterexample | Failed on one message | Full checks | States | Time |
|---|---|---|---|---|---|---|---|
| `--updates` | 32,400 | 10 | 27,200 | 882 | 4,308 | 40.5 M | 81.6 s |
| `--deletes` | 32,400 | 10 | 27,200 | 882 | 4,308 | 18.5 M | 33.3 s |
| `--consumers 2`, 1 msg | 32,700 | 43 | 25,813 | – | 6,844 | 1.6 M | 3.2 s |
| `--consumers 2`, 2 msg | 32,700 | 43 | 25,813 | 907 | 5,937 | 203.5 M | 722.5 s |
| `--keyed-effect`, 1 msg | 18,000 | 252 | 10,966 | – | 6,782 | 1.0 M | 0.7 s |
| `--keyed-effect`, 2 msg | 18,000 | 252 | 10,966 | 331 | 6,451 | 77.3 M | 186.7 s |

The keyed effect is the slowest: with at-most-once out of reach, few designs fail a safety
check, and 6,451 must be explored whole for liveness. The times do not include the baseline
search each variant runs afterwards, to explain what fell.

The search came under a minute once safety was checked on the fly. The stored counterexamples
cut the states explored by 15 to 80 %, but save little time with two messages: the cost there
is in the 3,000 to 4,000 designs that pass every safety check and must be explored whole, to
check liveness.

The full outputs, with every counterexample, are in this folder: `strict-2.txt`,
`strict-business-row-2.txt`, `rows-settle-business-row-2.txt`, `specified-2.txt` (first
round), and the same with one message. The variants: `updates-2.txt`, `deletes-2.txt`,
`consumers-2-1.txt`, `consumers-2-2.txt`, `keyed-effect-1.txt`, `keyed-effect-2.txt`.

## Reading the traces

- **Liveness counterexamples** give a shortest run to the states the run never leaves, then
  "then forever:" a cycle that takes every fair step those states take. The run can repeat
  that cycle without starving anyone. "Then nothing more can happen" means the run stops with
  the property still pending.
- **A run that resends forever** reaches the broker's bound of 5 copies before it cycles.
  Its prefix therefore shows five sends of the same row.
- **The crash inside a prefix** is often only the shortest way to stop the second request,
  which fairness would otherwise make progress.

## Limits

- **Straight-line programs.** No branch other than `check(I)` skipping what follows, and each
  primitive at most once per program. A handler that retries its send in a loop, a range mark
  (one mark for several rows), or an `O` row deleted rather than marked cannot be written.
- **One consumer, unless `--consumers 2`.** Without the flag, the race between two consumers
  is not modeled, and `check(I)` before `tx(E+I)` passes. With it, the race is found (see
  the variant).
- **No publish failure apart from the crash.** A lost publish confirmation is the same, for
  the sender, as a crash after the send.
- **Bounded faults:** one crash, one lost ack, up to two messages.
- **Minimality is by deleting operations.** Two minimal designs can differ in size: the polling
  publisher (8) and the outbox (9) are both minimal.
- **The effect is an increment, unless `--keyed-effect`.** With the flag, the effect written
  twice counts once, and the smaller solution without `I` appears (see the variant).
- **`--updates` keeps one message per change.** It models a row that changes twice, not a
  stream of changes, and a scan that reads only the last one.
