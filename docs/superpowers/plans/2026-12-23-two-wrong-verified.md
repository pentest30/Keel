# Two wrong VERIFIED: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:executing-plans. Executed inline, in the
> session that wrote the design.

**Goal:** Keel stops answering VERIFIED in the two cases of the design, and a test finds any other
case of the first kind.

**Architecture:** two small changes in `src/hypotheses.rs` and `src/model.rs`, and one test that
compares graphs with and without each modeled hypothesis.

**Tech stack:** Rust, the existing test files.

**Spec:** `docs/superpowers/specs/2026-12-23-declarative-primitives-design.md`, slice 0a.

## Global constraints

- No trace is removed from the model.
- The verdicts of the reference scenarios do not move: they assert every hypothesis. A change there
  is explained, never accepted by updating the expected value.
- `ENGINE_VERSION` becomes `model/3`. Recorded runs under `validation/` keep `model/2`: they say what
  was run then.
- Nothing of slice 0b.

## Review focus

- A commit with **no** write (check only): a failing write cannot exist, so the hypothesis must not
  apply. Test in task 1.
- `db_rollback` off: the model has no such trace. The hypothesis may apply and change nothing, as for
  the other commits. No test needed: the property is one-way.
- A lost `RELEASE` response, then a client retry: the event is staged and released again. The
  consumer's deduplication must absorb it, and `commit-gated` must stay VERIFIED when
  `send_outcome_known` is asserted. Test in task 2.
- A resolver running while the handler believes its `STAGE` failed: the event is discarded, LIV-05
  holds. Test in task 2.
- `RELEASE` refused, or with nothing left to release: no "accepted" trace. Test in task 2.

### Task 1: a hypothesis applies wherever withdrawing it adds a trace

**Files:** modify `src/hypotheses.rs` (`applies`, `statement`, `worst_case` of
`CommitErrorsPropagate`); test `tests/honest.rs`.

- [x] Test `withdrawing_a_modeled_hypothesis_changes_nothing_where_it_does_not_apply`: for every
  modeled hypothesis, reference design and reference scenario, when `!h.applies(p, d)`, the graph
  without `h` has the same `fingerprint()` and the same number of states as the graph with all of
  them. Expected to fail on `commit_errors_propagate` with the commit-gated designs. Any other
  failure is a new finding: list it before fixing anything.
- [x] Test `a_commit_with_one_write_rests_on_its_error_being_propagated`: `judge` on `commit-gated`,
  all asserted with sources but `commit_errors_propagate`. Contradicted: `Rejected`. Unknown: not
  `Verified`. And `!applies` for a commit that writes nothing.
- [x] `applies`: at least one write (`effect || outbox || history`). The statement and the worst case
  no longer speak of "the other writes" only.
- [x] Both tests pass. Commit.

### Task 2: the lost response of STAGE and RELEASE

**Files:** modify `src/model.rs` (`Step::Stage`, `Step::Release`), `src/hypotheses.rs`
(`applies`, `affects`, `statement` of `SendOutcomeKnown`); test `tests/honest.rs`.

- [x] Test `a_stage_whose_response_is_lost_stays_staged_without_a_resolver`: `STAGE → DB_COMMIT →
  RELEASE`, no resolver, every failure off, two operations that fit. Asserted: VERIFIED. Without
  `send_outcome_known`: LIV-05 REJECTED, and the counterexample ends on the new label.
- [x] Test `a_resolver_discards_a_stage_whose_response_is_lost`: `commit-gated` without
  `send_outcome_known`: LIV-05 VERIFIED.
- [x] In the model, when `send_outcome_known` is not assumed, after each accepted send:
  `"STAGE accepted, but the handler sees a failure (response lost)"` and
  `"RELEASE accepted [P], but the handler sees a failure (response lost)"`, unfair, handler
  `Failed`.
- [x] `applies` covers `Stage` and `Release`; `affects` gains `Liv05` and whatever the ablation shows
  on the reference designs. Commit.

### Task 3: version, documents, whole suite

- [x] `ENGINE_VERSION` to `model/3`; fixtures of `tests/fixtures/run` recorded again by their own
  test, and their diff read: only the version may differ, or the difference is explained.
- [x] README lines on the two hypotheses; the design says what was measured.
- [x] `cargo fmt --check`, clippy, whole suite, web tests. List every verdict or state count that
  moved. Commit. No push.
