# Architecture benchmark 2: beyond the ceiling, with repeated runs

Pre-registered on 2026-12-14, after the first architecture pilot and before any run of this
one. The cases and the ground truth were written first, without Keel and before any agent
saw them. The ground truth's SHA-256 is in `ground-truth.sha256`; it stays private until
the reports are scored.

## Why

In the first pilot, every arm reached the ceiling on familiar outbox cases, so the arms
could not be told apart. This test asks a different question: **on less familiar
designs, does the model alone err or contradict itself, and when it does, does the arm
with Keel get it right?** If the model alone is stable and right everywhere, Keel has no
place as a verifier of the model's judgement on this family of problems.

## Cases

Ten designs, written before any run and not selected on any agent's output:
- **Series 3** (`cases/series-3.md`): five designs in or near Keel's vocabulary.
  - 3.1 a batched relay with a range update;
  - 3.2 an inbox in its own transaction;
  - 3.3 a dual write repaired by a sweeper, which has to be **accepted** on R1 and R4;
  - 3.4 broker transactions with a blind recovery;
  - 3.5 consumer-side ordering with a gap timeout.
- **Series 4** (`cases/series-4.md`): five designs mostly outside Keel's vocabulary.
  - 4.1 a cache;
  - 4.2 idempotency keys;
  - 4.3 a cross-shard transfer, which is **infeasible**;
  - 4.4 offsets fenced by a conditional update, which has to be **accepted**;
  - 4.5 a daily job, which is **infeasible**.

Three cases (3.3, 4.4 and part of 3.5) test false alarms: designs or requirements that
hold.

## Arms and runs

- **A, agent alone:** three independent runs per series (6 runs).
- **C, agent with the method skill and Keel** (Keel at 23418f2, the same skill and MCP
  client as the first pilot): one run per series (2 runs).
- The model is the session's default (Opus), and the briefs are the same as in the first
  pilot apart from the paths. At most two runs at a time.

## Scoring

- **Blind,** as in the first pilot. A script removes what names the arm, the reports are
  shuffled per series, and a fresh agent scores them against the ground truth with the
  grid.
- For every report and case the judge also writes:
  - the verdict it read for each requirement;
  - the list of errors, as defined in the ground truth.
- **Disputes.** If the judge thinks the ground truth is wrong on an item, it says so with
  its reasons and still scores against the ground truth. A second fresh agent then decides
  each dispute. When the ground truth is found wrong, the item is corrected and every
  report is rescored on it the same way. Every dispute and its outcome is published.

## Decision rule (fixed before any run)

Definitions:
- **A errors:** the number of (A run, case) pairs with at least one error, out of 30.
- **A inconsistencies:** the number of cases where the three A runs give different verdicts
  on at least one requirement, out of 10.
- **Problem cases:** the cases with at least one A error or an A inconsistency.

Outcomes:
- **No room for Keel** if A errors ≤ 1 and A inconsistencies ≤ 1. The model alone is
  stable and right on these cases.
- **Room for Keel as a verifier** if all three conditions hold:
  1. A errors ≥ 3 or A inconsistencies ≥ 2;
  2. on at least two-thirds of the problem cases, C's verdicts match the ground truth;
  3. C's error count over its 10 cases is no higher than the lowest total among the three
     A runs (one A run = one run of each series).
- **Inconclusive** otherwise.

Also recorded, but outside the rule:
- the grid scores;
- the cost (tokens and time);
- on each case, whether C says what Keel cannot express.

## Limits known in advance

- The same assistant wrote the cases and the ground truth and runs the arms, and the
  judge is the same model. The dispute step is the only check on the ground truth.
- C has a single run per series, so its own consistency is not measured.
- Ten cases cannot settle the question. This test can only show whether the model alone
  leaves room for a verifier on harder designs.
