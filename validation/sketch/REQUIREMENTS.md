# What each requirement imposes

One table drawn from every run of the sketch (`REPORT.md`): for each requirement, the element
of the minimal designs it imposes, and the counterexample once that element is removed. Every
line comes from a "without …" line of a minimal solution, or from a design that fell between
two runs. The traces are in the run's file, named in the last column.

Elements are written as in the sketch:

- **Handler:** `tx(B+O)` commits the business write and the `O` row together.
- **Scan:** `scan(O){send; mark}` sends each unmarked `O` row, then marks it.
- **Consumer:**
  - `check(I)` skips what follows when the message id is recorded;
  - `tx(E+I)` commits the effect and the id together; `!` puts the id under a unique
    constraint, and `E>v` writes the value only if its version is newer.

## Producer side

| Requirement | Element it imposes | Counterexample without it | Run |
|---|---|---|---|
| no-loss | an `O` row in the business transaction: `tx(B+O)` | both requests commit `tx(B)`; nothing ever sends | `strict-2` |
| no-loss | the scan sends: `send` in its body | the scan marks the row without sending it; nothing else will | `strict-2` |
| no-loss | the scan, not the handler, sends: no `send` after the commit | the handler commits, the service crashes before its `send`; nothing resends | `tests/sketch.rs`, near misses |
| no-loss | `send` before `mark` in the scan | the scan marks, the service crashes before the send; the row is never picked again | `tests/sketch.rs`, near misses |
| no-ghost | nothing sent before the business write commits: no `send` before `tx(B)` | the handler sends; the consumer commits the effect; `B` is not committed yet (no crash needed) | `strict-2`, fallen [1] |
| no-ghost | the `O` row commits with `B`, not before: `tx(B+O)`, not `tx(O); tx(B)` | the scan sends the row of `tx(O)`; the consumer commits the effect before `tx(B)` | `strict-2`, fallen [2] |
| quiescence | the scan marks: `mark` in its body | the scan resends the same row forever | `strict-2` |
| rows-settle | a scan of business rows marks them | `scan(B){send}` resends every business row forever; quiescence alone lets it pass (it has no `O` row) | `rows-settle-business-row-2` |
| every-change | a log of changes: the `O` rows, not the business row | two changes commit before the scan; it reads only the last, and change 1 is never sent (with `--deletes`: neither change is) | `updates-2`, `deletes-2` |

## Consumer side

| Requirement | Element it imposes | Counterexample without it | Run |
|---|---|---|---|
| at-most-once | `check(I)` before the effect | the consumer commits `tx(E+I)` and crashes before its ack; the redelivery applies the effect again | `strict-2` |
| at-most-once | the id in the effect's transaction: `tx(E+I)` | the same, with nothing recorded to check | `strict-2` |
| at-most-once | the id with the effect, not in its own transaction after it | the effect commits, the consumer crashes before `tx(I)`; the redelivery applies it again | `tests/sketch.rs`, near misses |
| ack-after-persist | the id with the effect, not before it | `tx(I)` commits, the consumer crashes; the redelivery is skipped and acknowledged, and the effect never comes | `tests/sketch.rs`, near misses |
| ack-after-persist | `ack` after the effect | the consumer acknowledges, then crashes before the effect | `tests/sketch.rs`, near misses |
| quiescence | `ack` | every delivery ends without an ack, and the broker redelivers forever | `strict-2` |
| at-most-once, two concurrent consumers | the id under a unique constraint: `tx(E+I!)` | both consumers run `check(I)` before either records the id; both commit the effect | `consumers-2-1`, `consumers-2-2` |
| no-loss and ack-after-persist, with database errors | no ack on a transient error | a transient error fails `tx(E+I!)`; the handler acknowledges; the effect never comes | `tests/sketch.rs`, `db-errors-consumers-2-1` |
| quiescence, with database errors and two consumers | an end to the duplicate's redelivery: an ack on the unique violation, or `check(I)` before the transaction | the duplicate raises the unique violation, is redelivered, and raises it again, forever | `db-errors-consumers-2-1` |

## When the effect sets a value

| Requirement | Element it imposes | Counterexample without it | Run |
|---|---|---|---|
| converges, with redelivery at the tail | the versioned write: `tx(E>v)` | message 1 is delivered, the consumer crashes, message 1 goes back behind message 2; message 2 is written, then message 1: the older value wins | `state-fixed-tail-1c-versioned` |
| converges, with two consumers (either order) | the versioned write: `tx(E>v)` | the two consumers take messages 1 and 2; message 2 commits first, message 1 last; no fault needed | `state-fixed-head-2c-versioned`, `state-fixed-tail-2c-versioned` |
| every-change, with redelivery at the head | `ack` | the unacknowledged message goes back to the head, and blocks the next one forever | `state-head-1c` |
| every-change, scan in commit order | the scan's `mark` | the scan never gets past the oldest row | `state-head-1c` |
| every-change, for a value | `O` rows, not a scan of the business row | the scan reads change 1, change 2 commits, the scan marks the row: change 2 is never sent | `tests/sketch.rs` |

## What a requirement does not impose

- **A value needs no deduplication with one consumer and redelivery at the head**
  (`state-head-1c`): the outbox with `tx(E); ack`, size 7. A duplicate is written again before
  anything newer, so it changes nothing.
- **The versioned write replaces `I` and `check(I)`** once it is needed: a duplicate is never
  newer, so it is never written.

- **A keyed effect needs neither the id nor the check** (`--keyed-effect`): writing the effect
  twice counts once, so at-most-once holds by construction. The minimal design drops `I` and
  `check(I)` and is two operations smaller (size 7 instead of 9).
- **The ack on success is not imposed** with database errors and two consumers. Delivering
  every message twice, and acknowledging the duplicate on its unique violation, holds every
  property (`db-errors-consumers-2-1`, solution [1]). Excluding it needs a property the five
  do not state: a message whose effect committed is acknowledged without another delivery.
- **`check(I)` is not imposed** once the id is under a unique constraint, as long as the unique
  violation does not raise (`consumers-2-1`): the constraint does the check's work.
