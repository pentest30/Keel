# Field report: telecom provisioning, contract creation and product sync

**Status: backlog.** This note records what two real flows taught about Keel on
2026-12-16. Nothing here is implemented in Keel yet. The fixes described below were made
in the operator's code, on branches under review. None is deployed.

**Which Keel.** The sync flow was checked with a build that predates the named hypotheses
and the ablation that main has had since 2026-12-14 (`104ef56`, `1f71166`): the binary
contains neither the hypothesis names nor `keel_ablate`, so its verdict was not computed
from the ablation. It reports `keel-core/0.2.0`, like main, so the version string does not
tell the builds apart. The creation flow used `keel sketch --saga`, built from a branch
that includes the hypotheses, but the saga sketch does not use the hypothesis registry.
Limits 2 and 5 below are already addressed on main: they stay in this report, marked as
such, because they record what the build used here could not do.

## The case

The case is anonymized. A telecom operator's provisioning service owns the contract in
its database and drives several partner systems over HTTP:

- the network subscriber database, the main partner, called **L** below;
- up to three "custom" products per line: an L2TP access account, a charging (OCS)
  package and a voicemail box.

A single background job, one run at a time, picks up planned transactions and calls the
partners. The partners receive no operation identifier.

Two flows were checked.

**Contract creation.**
- **An attempt** creates the subscription at L, activates the custom products one by one,
  then commits the contract `Active`.
- **On error,** a catch block rolls back what the attempt knows about. It tries each
  removal once and swallows the errors.
- **After 10 failed attempts,** the transaction becomes `Failed`, which releases the SIM
  and the phone number.
- **The business rule:** a creation ends `Active`, or `Failed` with nothing left at any
  partner, so that the caller can retry on a clean state.

**Distinct product sync.**
- **The request:** the caller sends the full list of products for a line, and the
  request stores a diff against the database as a planned transaction.
- **The job** applies the diff later: it removes what is gone or changed, then posts what
  is new or changed.
- **No update call at L:** a change of forwarding number is a removal followed by a new
  post.
- **A guard** re-reads the subscription before posting, and skips a service already
  present with the same type and zone. It does not compare the forwarding number.

## What Keel produced

**Creation** (`keel sketch --saga`, the design as built; 1 to 3 attempts, each fault at
most twice):

- **Verdict:** REJECTED on no-orphan, no-loss, at-most-once and failed-is-clean.
  - Smallest fault sets: {crash}, {lost reply} and {refusal, delete fails}.
  - With `--commit unknown`, also {commit unknown}.
  - Also broken with `--delete-fails always`.
- **The smallest repair has three changes:**
  1. create-or-return for the custom products, which is mostly already in the code;
  2. a cleanup at give-up;
  3. recorded compensations, replayed until they succeed.
- **The repaired design holds the four properties** (6,980 states). Keel adds two
  remarks:
  - the catch-block rollback is not needed for correctness;
  - failed-is-clean excludes reconciliation.
- **Cost:** the synthesis run checked 4,440 designs (2.2 M states) in 487 ms.

**Sync** (`keel_verify` on an outbox/relay model; two concurrent syncs on one contract, at
most one crash):

- **Verdict:** REJECTED on INV-03, LIV-01, LIV-03, LIV-04 and INV-04 (10,069 states,
  54,144 transitions).
- **INV-03's counterexample:** the request commits, the partner is unavailable, and the
  job closes the transaction as if it had been sent.
- **Two sensitivity runs** separated the causes of LIV-04: a lossless unordered relay, and
  an ordered relay without deduplication. They are what made LIV-04 translatable to the
  code.
- **`keel_repair`**, bounded at 2 steps:
  - 9,154 candidates, of which 450 admissible;
  - no VERIFIED repair, two CONDITIONAL ones;
  - 793 s. For comparison, `keel_migrate` took 0.25 s.
- **Citations:** the report cited 32 code locations. A script checked all of them against
  the code and found no gap.

## Replaying the predictions as tests

Each route was replayed as a test against the real service code, with the partners faked
and an in-memory database. A prediction counts as **confirmed** when its test fails on the
code before the fix and passes after it.

| # | Flow | Route | Source | Before the fix | After |
|---|---|---|---|---|---|
| C1 | creation | Lost reply from L at the last attempt: `Failed` while the subscription lives | Keel, {lost reply} | fails | passes |
| C2 | creation | Crash after the custom products, then refusals at L: the give-up leaves the custom products | Keel's {crash}, translated by hand | fails | passes |
| C3 | creation | Crash, then a successful attempt takes over: `Complete` | Keel, {crash} as listed | passes | passes |
| C4 | creation | A removal that always fails: the transaction still becomes `Failed` | Keel, `--delete-fails always` | fails | passes |
| C5 | creation | Final save committed but seen as an error: the catch removes the partner resources of an `Active` line | Keel, `--commit unknown` | fails | passes |
| C6 | creation | A refusal from L stops the whole rollback: the custom products are never removed | code reading | fails | passes |
| C7 | creation | Lost reply when creating the L2TP account: removal needs the name the reply carried, so the account stays | code reading | fails | passes |
| S1 | sync | Forwarding change, the removal at L is refused: the change is lost and the job reports `Complete` | code reading, outside Keel's vocabulary | fails | passes |
| S2 | sync | A product dropped from the list, the removal is refused: forgotten locally, still at L, `Complete` | code reading, outside Keel's vocabulary | fails | passes |
| S3 | sync | Removal answered with an error but done at L: the change still goes through | control against over-correction | passes | passes |

**Score.** Nine predictions were replayed: eight confirmed, and one (C3) refuted by a
fact of the code. Of the eight confirmed:
- four come from Keel's fault sets (C1, C2, C4, C5), one of them translated by hand;
- four come from reading the code to prove the facts of Keel's models (C6, C7, S1, S2).

S3 is a control, not a prediction. C5 has a production precedent: a code comment records
an incident in its conflict variant, a final save that failed on a version conflict. The
code already handled that variant, but not the unknown-outcome variant that Keel raised.

**Full suites.**
- Creation: 262 tests, 103 failures before and 98 after. The only test that newly failed
  encoded the old rule, and it was updated.
- Sync: 264 tests. The only differences are S1 and S2.
- About 100 failures are pre-existing, and their number varies with test order because of
  shared test data.

## Where the credit goes

- **Keel asked the question the existing tests never asked:** what happens to a change
  when a partner fails, or when a reply is lost? Neither flow had a test for it. In the
  sync flow, S1 would have silently undone a fix pushed the same day, whose tests covered
  only the happy path.
- **The evidence discipline did the rest.** Every fact in a model had to cite the code,
  and checking those citations is where C6, C7, S1 and S2 surfaced.
- **S1 and S2 are outside Keel's vocabulary.** The sync report lists them under "outside
  the model". Keel's own counterexample was the abstract "partner unavailable, closed as
  sent", so the checker alone would not have found them.
- **The creation repair is Keel's:** the three changes, and the claim that they suffice in
  the model. The table, the keys and the cleanup by key at give-up were translated by hand.
- **The sync fix is one bullet of a CONDITIONAL repair:** "a failed removal removes nothing
  locally, unless a re-read shows the service gone".
- **Keel's crash route, as listed, did not reproduce (C3).** The code already does
  create-or-return. The variant the code allows (C2) needs a crash and several refusals.
  Keel does not list it, because it shows only minimal fault sets, so it was found by hand.

## Limits met

### 1. An update made of a removal and a new post, with a guard blind to some fields

The bug behind S1 unfolds in four steps:
1. the removal fails;
2. the database forgets the service anyway;
3. the guard finds the old service (same key, other value) and skips the post;
4. the job closes as a success.

Keel has no effect in two non-atomic steps, and no keyed check that ignores some fields.

**Proposal:** an effect `replace = remove; add`, and a guard keyed on a declared subset of
fields.

**Acceptance:** on an anonymized version of this sync, Keel finds S1 by itself. It also
verifies the fix: re-read before forgetting.

### 2. A relay that receives the failure and closes anyway

`unconfirmed` means "does not wait for confirmation". Here, the job receives the error
response and closes anyway, on refusals as well as on unavailability.

**Already on main:** the modeled hypothesis `relay_loses_only_in_outage`. Withdrawn, Keel
explores a relay that loses a row on a permanent error, not only during an outage. The
build used here predates it.

### 3. Messages in several parts, with a status computed on a subset

The status is computed on the lines of the transaction only:
- unchanged lines are born done;
- removals have no line at all.

**Proposal:** messages in several parts, with a result per part.

### 4. A diff computed at request time and applied at run time

LIV-04 breaks with no fault and in order. A second request is diffed against a database
that does not yet reflect the first one. Keel's "latest applied last" is necessary here,
but not sufficient.

**Proposal:** tell diff events from state events, and judge convergence on the consumer's
final state.

### 5. The assumptions that decide a verdict were found by hand

- "A retried commit is a no-op" holds within a contract here, not across contracts.
- Fairness does not hold: one job serves several flows, and a failure in one flow stops
  the others for the whole pass.
- The sensitivity runs and `keel_unknowns` were launched by hand, and they decided how to
  read LIV-04.

**Already on main, except for the saga sketch.** Since 2026-12-14, each exclusion is a
named hypothesis, the ablation withdraws them one at a time, and the main verdict rests on
it. `commit_replay_is_noop` and `fair_progress` name the first two points, and the
ablation does what the sensitivity runs did by hand. This is also main's answer to
benchmark 2 ([RESULT.md](../validation/benchmark/architecture-2/RESULT.md)), where the
assumption "a retried commit is a no-op" hid a double debit on case 4.3: `1f71166`
rechecks its ten cases.

What remains:
- **Rerun both flows on main, with `keel_ablate`,** to see whether the ablation names what
  was found by hand here.
- **Bring the saga sketch under the registry.** Its readings (when an attempt is counted;
  whether the external systems accept a key) are chosen for each run, and never ablated.
  The repaired creation design is VERIFIED under bounds that were listed by hand: one job
  run at a time, one custom product instead of three, the SIM and the phone number not
  modeled.
- **The scope of `commit_replay_is_noop`.** Here, a replay is refused within one contract
  only: nothing stops the same operation on two contracts. Whether the hypothesis, keyed
  by operation id, covers that case is a question.

### 6. Cost and ergonomics

- **Repair is slow:** `keel_repair` (2 steps) took 793 s, against 0.25 s for
  `keel_migrate`. Already in the README's "Next" list: bound the search, or warn about its
  cost.
- **Sketch can run silently:** `keel sketch --updates --keyed-effect` ran about 30
  minutes (over 3,000 s of CPU) without any output, and was stopped.
  - `keel sketch --help` answers "unknown option".
- **Citations are not checked against the code.** A script did it. Already in the
  README's "Next" list: checking evidence against a repository.
- **Liveness counterexamples carry an unneeded crash.** Minimising the faults would make
  them easier to translate.
- **Repairs at a partner the operator does not control.** `keel_repair` proposed atomic
  deduplication at such a partner.
  - **Proposal:** a "consumer not modifiable" option, to steer repairs to the sender.

### 7. What worked

- **The saga sketch in "as built" mode:** fast, and its minimal fault sets translated
  into tests almost directly.
- **Mandatory evidence:** 32 citations, none wrong. The four findings from reading the
  code came out of that step.
- **Saying what is outside the model:** S1 was already described there, with the lines
  involved, before any test was written.

## Caveats

- **The partners were faked.** How L really answers a refused removal is unknown.
- **The tests ran on .NET 10,** by roll-forward from the target runtime.
- **The L2TP lookup endpoint added for C7 has no automated test.**
- **Nothing is deployed,** so nothing here is a production observation. "Field" means
  the real code, not production.
- **The tests were not blind.** An agent produced the validations, the tests and this
  report, working with the operator's engineer, and it wrote the tests after reading
  Keel's reports. The predictions existed before the tests.
