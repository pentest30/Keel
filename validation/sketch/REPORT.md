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
`tx(B)` makes that state permanent; the shortest run does not need one. The first one, as
`keel sketch --mermaid` draws it:

```mermaid
sequenceDiagram
    participant R1 as request 1
    participant DB as database
    participant Broker as broker
    participant C1 as consumer
    R1->>Broker: message 1
    Broker->>C1: message 1
    C1->>DB: check(I) of 1: not recorded
    C1->>DB: commits tx(E+I) of 1
    Note over R1,C1: no-ghost is broken here
```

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

Five variants, each behind its own flag: `--updates` (and `--deletes`), `--consumers 2`,
`--keyed-effect`, `--db-errors` and `--state-effect` (with `--requeue` and
`--versioned-write`). Without the flags, the runs above are unchanged: the same solutions,
sizes and counts.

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

```mermaid
sequenceDiagram
    participant R1 as request 1
    participant R2 as request 2
    participant DB as database
    participant Scan as scan
    participant Broker as broker
    participant C1 as consumer
    R1->>DB: commits tx(B)
    R2->>DB: commits tx(B)
    Scan->>DB: reads the row: last change is change 2
    Scan->>Broker: message 2
    Scan->>DB: marks the row
    Broker->>C1: message 2
    C1->>DB: check(I) of 2: not recorded
    C1->>DB: commits tx(E+I) of 2
    C1->>Broker: ack 2
    Note over C1: done with 2
    Note over R1,C1: nothing more can happen, and every-change never holds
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

```mermaid
sequenceDiagram
    participant R1 as request 1
    participant DB as database
    participant Scan as scan
    participant Broker as broker
    participant C1 as consumer
    participant C2 as second consumer
    R1->>DB: commits tx(B+O)
    Scan->>DB: picks row 1
    Scan->>Broker: message 1
    rect rgb(255, 221, 221)
        Note over R1,Scan: CRASH: requests in progress and the scan stop
    end
    Scan->>DB: picks row 1
    Scan->>Broker: message 1
    Broker->>C1: message 1
    C1->>DB: check(I) of 1: not recorded
    Broker->>C2: message 1
    C2->>DB: check(I) of 1: not recorded
    C1->>DB: commits tx(E+I) of 1
    C2->>DB: commits tx(E+I) of 1
    Note over R1,C2: at-most-once is broken here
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

### `--db-errors`: a failed consumer transaction is an exception

**What changes in the model.** Two things, behind one flag:

- **One transient database error** may fail any consumer transaction that would write.
  The transaction writes nothing. It is a fault, like the crash: never forced.
- **The unique violation is an exception too.** Without the flag, a duplicate on
  `tx(E+I!)` aborts the transaction and the consumer goes on to the next operation, as if
  the code had caught it. With the flag, every failed transaction raises an exception, and
  the exception ends the consumer's run on that message.

**A new hole: the consumer's error handler.** It is one of:

| Handler | Writes as | Counts | What it does |
|---|---|---|---|
| none | (nothing) | 0 | the exception propagates: no ack, and the broker redelivers the message |
| ack on any error | `on error: ack` | 1 | catches every error and acknowledges |
| ack on the unique violation only | `on error: ack on a unique violation only` | 1 | catches the duplicate and acknowledges; anything else propagates |

The space triples: 98,100 designs with two consumers.

**The three handlers on the design of `--consumers 2`** (`tx(B+O)` · `scan(O){send; mark}` ·
`tx(E+I!); ack`), checked one by one (`tests/sketch.rs`):

| Handler | Result |
|---|---|
| ack on any error | breaks **no-loss** and **ack-after-persist**: the transient error fails `tx(E+I!)`, the handler acknowledges, and the effect never comes |
| none | breaks **quiescence**: after a crash between the commit and the ack, every redelivery hits the unique violation, raises, and is redelivered again |
| ack on the unique violation only | holds every property |

As you expected. But the search finds that this design is **not minimal**.

Two consumers, one message:

| Size | Designs | Checked | Skipped | Valid |
|---|---|---|---|---|
| 2 – 8 | 19,636 | 19,636 | 0 | 0 |
| 9 | 17,216 | 17,216 | 0 | **1** |
| 10 | 22,160 | 22,152 | 8 | **1** |
| 11 | 21,928 | 21,895 | 33 | 0 |
| 12 | 13,560 | 13,502 | 58 | 0 |
| 13 | 3,600 | 3,558 | 42 | 0 |

**Two minimal solutions:**

| Size | Design | Recognized afterwards |
|---|---|---|
| 9 | `tx(B+O)` · `scan(O){send; mark}` · `consumer: tx(E+I!)` · on error: ack on a unique violation only | outbox + inbox with a unique constraint, **never acking on success** |
| 10 | `tx(B+O)` · `scan(O){send; mark}` · `consumer: check(I); tx(E+I!); ack` · no handler | outbox + inbox with a unique constraint and a check |

**[1] never acknowledges on success.** It commits the effect and ends without an ack; the
broker redelivers the message; the redelivery hits the unique violation, and the handler
acknowledges. Every message is delivered twice, but every property holds: nothing in them
asks for one delivery. `tx(E+I!); ack` with the same handler, the design you expected, holds
too, but contains [1]: deleting its `ack` leaves a valid design. A property such as "a message
whose effect committed is acknowledged without another delivery" would bring [1] down; it is
not part of the five.

**[2] needs no handler.** A duplicate that races past `check(I)` raises the unique violation
and is redelivered, unacknowledged. The redelivery finds the id at `check(I)`, skips, and
acknowledges. A transient error is redelivered the same way. So the check before the
transaction does what the handler does, for one more operation.

"Without …" lines of [1]:

| Without | Breaks |
|---|---|
| `O` in the business transaction | no-loss |
| the scan's `send` | no-loss |
| the scan's `mark` | quiescence |
| the error handler | quiescence (the duplicate raises, and is redelivered forever) |
| the unique constraint | at-most-once |
| `I` in the consumer's transaction | at-most-once |

"Without …" lines of [2]: the same for the producer; without `check(I)`, quiescence (the
duplicate's violation propagates forever); without the unique constraint or `I`,
at-most-once; without the `ack`, quiescence.

**The design that was minimal without errors falls on quiescence** (`tx(E+I!); ack`, no
handler): its unique violation, once an exception, is redelivered forever.

**One consumer** (`--db-errors --messages 1`, `db-errors-1.txt`): the outbox and the inbox of
run 1, unchanged, size 9, with no handler. A transient error propagates and the message is
redelivered; a duplicate is skipped by `check(I)` and acknowledged.

### `--state-effect`: the effect sets a value, and the last write must win

**What changes in the model.** `--state-effect` implies `--updates`: two changes to one row,
each with its own message. The consumer's effect now *sets* its value for the row to the
value of the change it carries, instead of counting.

- **Versions.** The version of a change is its commit order on the row (1 or 2), the version
  a database row lock gives. The value of a change is its version.
- **A new property, `converges`:** once nothing is left to do, the consumer holds the value
  of the last committed change. It is checked like the other liveness properties: no fair run
  may stay, forever, with another value.
- **`at-most-once` is dropped.** Setting the same value twice is setting it once. An older
  value written after a newer one is what can go wrong, and `converges` catches it.
- **Handled, for a value:** a message counts as handled once its value is written, or once a
  newer value is. That is what `every-change` and `ack-after-persist` now read.

**The order of the broker is now an explicit assumption** (`--requeue`):

| Value | Broker | Scan |
|---|---|---|
| `any` (the default, used by every run above) | delivers any message it holds, in any order | picks any unmarked row |
| `head` | a FIFO queue; a message it takes back (consumer crash, lost ack, end without ack) goes to the **head** | reads in commit order: the oldest unmarked row first |
| `tail` | the same, but a message taken back goes to the **tail** | the same |

With an ordered broker, the queue holds at most 4 messages, and a send waits while it is full.
A message taken back never waits. No minimal solution below fills the queue: the bound plays
no part in them.

**A new primitive: the versioned write.** `tx(E>v)` writes the value only if its version is
newer than the one stored; otherwise the transaction commits without it. It counts one more
than `tx(E)`. It exists only with `--versioned-write`.

**How the search was run.** With a value, at-most-once no longer rejects designs early: most
of them pass every safety check and must be explored whole for liveness. And designs where
the handler sends as well as a scan reach 100,000 to 400,000 states each with an ordered
broker. The full search takes 9 minutes with one consumer (`state-head-1c.txt`, 249 M
states), and would take hours with two. So the searches were run in two ways:

- **Full**, over every design: one consumer with redelivery at the head (`state-head-1c`),
  and one consumer with redelivery at the tail and the versioned write
  (`state-tail-1c-versioned`).
- **Producer fixed** (`--fix-producer`): the handler is `tx(B+O)` and the scan is
  `scan(O){send; mark}`, and only the consumer is searched. `--updates` already showed that
  the producer must be a log of changes, and the polling publisher fails here too (below). The
  two full searches give the same solutions as the fixed-producer ones.

**Results, producer fixed:**

| Consumers | Redelivery | Without the versioned write | With it |
|---|---|---|---|
| 1 | head | `tx(E); ack`, size 7 | the same (the versioned write is not needed) |
| 1 | tail | **no solution** | `tx(E>v); ack`, size 8 |
| 2 | head | **no solution** | `tx(E>v); ack`, size 8 |
| 2 | tail | **no solution** | `tx(E>v); ack`, size 8 |

The fixed-producer size tables (`state-fixed-*.txt`) are short: 60 to 207 consumer programs.
For example, one consumer at the tail, with the versioned write:

| Size | Designs | Checked | Skipped | Valid |
|---|---|---|---|---|
| 6 | 1 | 1 | 0 | 0 |
| 7 | 8 | 8 | 0 | 0 |
| 8 | 29 | 29 | 0 | **1** |
| 9 | 52 | 45 | 7 | 0 |
| 10 | 30 | 15 | 15 | 0 |

The full search, one consumer at the head:

| Size | Designs | Checked | Skipped | Valid |
|---|---|---|---|---|
| 2 – 6 | 1,872 | 1,872 | 0 | 0 |
| 7 | 3,164 | 3,164 | 0 | **1** |
| 8 | 5,988 | 5,977 | 11 | 0 |
| 9 | 8,896 | 8,847 | 49 | 0 |
| 10 | 8,880 | 8,778 | 102 | 0 |
| 11 | 3,600 | 3,510 | 90 | 0 |

The full search, one consumer at the tail, with the versioned write
(`state-tail-1c-versioned.txt`, 1,016 M states, 37 minutes):

| Size | Designs | Checked | Skipped | Valid |
|---|---|---|---|---|
| 2 – 7 | 6,908 | 6,908 | 0 | 0 |
| 8 | 9,152 | 9,152 | 0 | **1** |
| 9 | 14,884 | 14,873 | 11 | 0 |
| 10 | 17,776 | 17,727 | 49 | 0 |
| 11 | 12,480 | 12,378 | 102 | 0 |
| 12 | 3,600 | 3,510 | 90 | 0 |

Its one solution is the fixed-producer one, `tx(E>v); ack` behind the outbox, size 8.

**One consumer, redelivery at the head: no deduplication at all.** The minimal design is the
outbox with `tx(E); ack`, size 7, two operations smaller than the outbox and inbox of run 1.
A duplicate is written again before anything newer, so it changes nothing. Its "without …"
lines all break every-change:

| Without | Breaks | Why |
|---|---|---|
| `O` in the business transaction | every-change | nothing is ever sent |
| the scan's `send` | every-change | the scan marks without sending |
| the scan's `mark` | every-change | the scan reads in order and never gets past the oldest row |
| the consumer's `ack` | every-change | the message goes back to the head, and blocks the one behind it forever |

**Redelivery at the tail, or two consumers: deduplication is not enough.** No consumer
without the versioned write holds, with or without `check(I)`, `I`, or the unique
constraint. The two counterexamples:

One consumer, redelivery at the tail (`tx(E); ack`):

```mermaid
sequenceDiagram
    participant R1 as request 1
    participant R2 as request 2
    participant DB as database
    participant Scan as scan
    participant Broker as broker
    participant C1 as consumer
    R1->>DB: commits tx(B+O)
    R2->>DB: commits tx(B+O)
    Scan->>DB: picks row 1
    Scan->>Broker: message 1
    Scan->>DB: marks row 1
    Scan->>DB: picks row 2
    Scan->>Broker: message 2
    Scan->>DB: marks row 2
    Broker->>C1: message 1
    rect rgb(255, 221, 221)
        Note over C1: CRASH: an unacknowledged message goes back
    end
    Broker->>C1: message 2
    C1->>DB: commits tx(E) of 2
    C1->>Broker: ack 2
    Note over C1: done with 2
    Broker->>C1: message 1
    C1->>DB: commits tx(E) of 1
    C1->>Broker: ack 1
    Note over C1: done with 1
    Note over R1,C1: nothing more can happen, and converges never holds
```

Two consumers (`tx(E); ack`), with redelivery at the head; no fault is needed:

```mermaid
sequenceDiagram
    participant R1 as request 1
    participant R2 as request 2
    participant DB as database
    participant Scan as scan
    participant Broker as broker
    participant C1 as consumer
    participant C2 as second consumer
    R1->>DB: commits tx(B+O)
    R2->>DB: commits tx(B+O)
    Scan->>DB: picks row 1
    Scan->>Broker: message 1
    Scan->>DB: marks row 1
    Scan->>DB: picks row 2
    Scan->>Broker: message 2
    Scan->>DB: marks row 2
    Broker->>C1: message 1
    Broker->>C2: message 2
    C2->>DB: commits tx(E) of 2
    C1->>DB: commits tx(E) of 1
    C1->>Broker: ack 1
    Note over C1: done with 1
    C2->>Broker: ack 2
    Note over C2: done with 2
    Note over R1,C2: nothing more can happen, and converges never holds
```

The inbox does not help: message 1 was never applied, so `check(I)` lets it through. Two
consumers break the order with no fault at all.

**With the versioned write**, one minimal design in each case: the outbox with
`tx(E>v); ack`, size 8. No `I`, no `check(I)`, no unique constraint: the version is the
deduplication too, since a duplicate is never newer. Its "without …" lines:

| Without | Breaks |
|---|---|
| `O` in the business transaction | every-change |
| the scan's `send` | every-change |
| the scan's `mark` | every-change, or quiescence |
| the version condition | **converges**: the counterexamples above |
| the consumer's `ack` | quiescence, or every-change at the head |

**The polling publisher cannot carry a value**, whatever the consumer and the order
(`tests/sketch.rs`). The scan reads change 1; change 2 commits; the scan sends change 1 and
marks the row. The mark covers change 2, which is never sent. No crash is needed. A mark
conditional on the version read would fix it; it is not a primitive of the sketch.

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
| `--db-errors`, 1 msg | 54,000 | 32 | 45,404 | – | 8,564 | 0.6 M | 0.6 s |
| `--db-errors --consumers 2`, 1 msg | 98,100 | 141 | 81,128 | – | 16,831 | 5.4 M | 6.6 s |
| `--state-effect --requeue head` | 32,400 | 252 | 19,597 | 478 | 12,073 | 249.0 M | 520.2 s |
| `--state-effect --versioned-write --requeue tail` | 64,800 | 252 | 39,601 | 655 | 24,292 | 1,016.5 M | 2,240.7 s |
| `--state-effect --fix-producer`, each of the 8 runs | 60 – 207 | – | – | – | – | 0.01 – 0.8 M | under 1 s |

The runs where at-most-once cannot reject a design are the slowest (the keyed effect, the
value): few designs fail a safety check, and thousands must be explored whole for liveness.
Two consumers multiply the states of each design. The times do not include the baseline
search each variant runs afterwards, to explain what fell.

`--db-errors --consumers 2` was not run with two messages: with three times the designs of
`--consumers 2`, it would take about 40 minutes, and with one message it already shows the
race and the error handlers.

The search came under a minute once safety was checked on the fly. The stored counterexamples
cut the states explored by 15 to 80 %, but save little time with two messages: the cost there
is in the 3,000 to 4,000 designs that pass every safety check and must be explored whole, to
check liveness.

The full outputs, with every counterexample, are in this folder: `strict-2.txt`,
`strict-business-row-2.txt`, `rows-settle-business-row-2.txt`, `specified-2.txt` (first
round), and the same with one message. The variants: `updates-2.txt`, `deletes-2.txt`,
`consumers-2-1.txt`, `consumers-2-2.txt`, `keyed-effect-1.txt`, `keyed-effect-2.txt`,
`db-errors-1.txt`, `db-errors-consumers-2-1.txt`, `state-head-1c.txt`,
`state-tail-1c-versioned.txt`, and the eight `state-fixed-*.txt`. `REQUIREMENTS.md` draws one
table from all of them: each requirement, the element it imposes, and the counterexample
without it.

## Reading the traces

- **As diagrams.** `keel sketch --mermaid` prints every counterexample of a search (the
  designs that fell, and each solution's "without …" lines) as Markdown with Mermaid
  sequence diagrams: one column per actor, faults in red, the fair cycle in a `loop`. The
  diagrams of five runs are in `diagrams/`: `strict-2.md`, `updates-2.md`,
  `consumers-2-1.md`, `db-errors-consumers-2-1.md`, and two of the `state-fixed-*` runs. The
  sections above draw five of them.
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
- **`--db-errors`: one transient error, and an ack in the handler is never lost.** The
  error handler's ack is not subject to the lost-ack fault.
- **`--state-effect`: two changes, one row, and versions in commit order.** The scan of an
  ordered broker reads in commit order, which a relay ordering by id does not give when ids
  are taken before commit. The queue of an ordered broker holds 4 messages.
- **`--updates` keeps one message per change.** It models a row that changes twice, not a
  stream of changes, and a scan that reads only the last one.
