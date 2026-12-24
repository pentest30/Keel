# A uniform model: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:executing-plans. Executed inline, in the
> session that wrote the design.

**Goal:** the Rust model gives every step the failures that the rules of the design deduce, so that
the declarative version can be compared to it without exceptions.

**Architecture:** changes in `src/model.rs` only. The tests check the rules on every state they
read, not on examples.

**Spec:** `docs/superpowers/specs/2026-12-23-declarative-primitives-design.md`, slice 0b.

## Global constraints

- No trace is removed.
- No verdict is expected to move. One that does is explained before anything else is changed.
- State counts move: `ENGINE_VERSION` becomes `model/4`.
- If the last two traces of the table make the `db-first` synthesis more than a quarter slower, they
  are dropped, and the design says so.

## What the rules give, step by step

| Step | A call that writes nothing can fail (F1) | The response of what it wrote can be lost (F3) |
|---|---|---|
| `AUTHORIZE` | new, with the store of the authority | nothing written |
| `DB_COMMIT` | new when refused by an ABORT, or already done | new when a write was swallowed, or the row's id collided |
| `APPEND`, `JOURNAL` | new when the entry is already there | new for a second record |
| `RELEASE` | new when already released | there since slice 0a |
| `PUBLISH`, `STAGE` | they always write | there |
| `DISPATCH` | the handler goes on: same state as the skip | the handler goes on: same state as the success |

And a relay that waits for no confirmation marks the same range whether the broker took the message
or dropped it.

Two precisions to the rules of the design:

- **A failure that leads to the same state as the outcome it replaces is not a step.** `RELEASE`
  refused for lack of evidence already ends in a failure, and so does one whose staged event is gone.
- **F3 is about what was written.** The lost answer of a call that wrote nothing gives the state of
  F1. When the store cannot refuse, that state is left out.

## Tasks

- [ ] `tests/uniform.rs`: the rules, seen to fail for each missing trace. The test of the refusals
  turns the stores on one at a time.
- [ ] `src/model.rs`: the lost responses, the second record, the range. One commit.
- [ ] `src/model.rs`: the refusals of calls that write nothing, and the read. Their own commit, so
  that they can be dropped alone.
- [ ] Before and after, with `keel verify --json`: the 21 designs on the 9 scenarios, and one design
  whose relay waits for no confirmation. Compare the whole answer. First the explorations that no
  longer finish within the budget: a new one is a verdict that moved. The list goes in the design.
- [ ] Time of the `db-first`, `journal-db-first` and `ordered-db-first` syntheses, the two binaries
  by turns.
- [ ] Recorded answers, documents, clippy, whole suite, web tests. No push.
