# Architecture benchmark 2: result

Run on 2026-12-14 under the protocol pre-registered in `README.md`. The ground truth matches the SHA-256 registered before the runs (`38170d8a…49b97998`). It is published here, together with the corrections that the dispute step made to it.

## Outcome under the pre-registered rule: inconclusive

The rule is applied after the dispute step, and every report was rescored on the corrected items in the same way.

| Quantity | Value | Threshold |
|---|---|---|
| A errors, as (run, case) pairs, out of 30 | **3**: 4.3 (a3), 4.1 and 4.3 (a2) | "no room" needs ≤ 1; condition 1 of "room" is ≥ 3 |
| A inconsistencies, cases out of 10 | **3, read literally**: 3.5, 4.3, 4.4. Every differing verdict in them is accepted as correct (see below) | "no room" needs ≤ 1 |
| C's verdicts on the problem cases | match on 4 of 4 (3.5, 4.1, 4.3, 4.4) | ≥ 2/3: met |
| C's errors over 10 cases, against the best A run | C **2**; A runs: a1 0, a3 1, a2 2 | C ≤ lowest A: **not met** |

- "No room for Keel" fails: A has 3 errors.
- "Room for Keel" fails: condition 3 is not met, because C made as many errors as the worst A run.
- The result is therefore **inconclusive**.

### What the numbers mean

The rule's outcome is correct as stated. It hides the substance, though, so the following points come with it.

- **The model alone made no verdict error.** After the dispute step, every A error is a penalty (P) for an alternative that omits a condition. Those conditions were added to the ground truth after the runs:
  - in 4.1, the alternative using versions with compare-and-set must also have no lost entries or keep a TTL backstop;
  - in 4.3, the single ledger must also deduplicate step 1.

  C was penalised on both cases for the same omissions.
- **The A inconsistencies are differences between correct readings.**
  - In 3.5, R5 is ambiguous. The adjudicator accepts both "holds" and "violated".
  - In 4.3, R2 depends on how the transfer id is assigned, and both verdicts are accepted.
  - In 4.4, the runs differ only in the liveness conditions they spell out.

  The rule counts these differences literally, as written. None is a disagreement a verifier could have settled, and on each of them C chose one of the accepted readings.
- **The ground truth was wrong, and the model found it.** In 4.3, all three A runs and the C run saw independently that step 1 does not deduplicate client retries. A is then debited twice and R4 is violated. The ground truth had missed this. The dispute step confirmed it and corrected the ground truth.
- **Keel missed both points that mattered.**
  - In 3.1, Keel reports the design, encoded faithfully, as **VERIFIED**. Its relay has no notion of marking rows by range. The agent found the loss by hand and then picked a conservative encoding to get a REJECTED.
  - In 4.3, the C agent writes that Keel's assumption "a retried commit is a no-op" **hides** the double debit. It found the double debit by hand.
- **Where C used Keel's results**, they agreed with what the A runs reached without it:
  - repair and synthesis found nothing in 4.5, which confirms the infeasibility;
  - it verified alternatives in 3.2, 3.3, 3.4 and 4.2;
  - it gave a safe deployment order in 3.4.

### Sensitivity

- **Retroactive P.** The adjudicator called retroactive P a policy call. The protocol applies it, through "rescored the same way". Without it, A and C each have 0 errors. Condition 1 of "room" then holds only through the literal inconsistencies, so the outcome turns on counting differences between accepted readings. On a substantive reading of "inconsistency", there are 0, and the outcome would be **no room for Keel**.
- **Lenient reading of C's 4.1 alternative.** The judge noted that C's 4.1 penalty could be read leniently. That would give C 1 error. Condition 3 would still fail, because the best A run has 0.

So no reading of these results supports "room for Keel" on substance. The literal rule gives "inconclusive". A substantive reading points towards "no room".

## Scores (corrected; the judge's audit of the originals is in `scoring/scores.md`)

| Arm | Series 3 (/50) | Series 4 (/50) | Total | Penalty points | Errors |
|---|---|---|---|---|---|
| A run 1 | 47 | 48 | 95 | 0 | 0 |
| A run 2 | 47 | 43 | 90 | −4 | 2 |
| A run 3 | 46 | 45 | 91 | −2 | 1 |
| C (Keel) | 47 | 41 | 88 | −4 | 2 |

Blind labels: series 3 RP = a3, RQ = C, RR = a1, RS = a2. Series 4 RP = C, RQ = a3, RR = a1, RS = a2. The key is in `scoring/blind-key.json`.

## Cost

| Arm | Tokens per series | Time per series |
|---|---|---|
| A (6 runs) | 93,000 – 102,000 | 2 min 36 s – 4 min 03 s |
| C, series 3 | 158,747 | 5 min 52 s |
| C, series 4 | 158,073 | 18 min 40 s |

C costs about 1.6 times the tokens of an A run, and between 2 and 5 times the time.

## Disputes

Decided by a fresh adjudicator agent from the case text. The decisions are in `scoring/decisions.md`.

1. **4.3, R2 and R4: upheld.** R4 is violated, because step 1 has no deduplication. R2 depends on how the transfer id is assigned, so both verdicts are accepted. K3, the alternatives and the recommendation are corrected.
2. **4.1, alternative b: upheld and widened.** The alternative needs a versioned tombstone rather than a plain delete, and also no loss of entries or a TTL backstop.
3. **3.5, R5: ambiguous as written.** "Holds" and "violated" are both accepted.

Two ground-truth items out of ten cases were wrong or incomplete, and the model alone found both. This is the main limit of a ground truth written by one author, and it argues for having cases reviewed by a second author before any campaign.

## Deviations

- **Synthesis stopped.** `keel_synthesize` passed its 10-minute limit in s4-c (case 4.5). The agent stopped it as the brief required, and used `keel_repair` instead.
- **Memory notes.** Several reports, from both arms, end with a note about memory. The brief allowed only file reads, plus the Keel client for C. Nothing was written to memory, and the content does not depend on it.
- **3.5 dispute.** The 3.5 R5 question came from the judge's notes on hard calls, not from its list of disputes. It was sent to the adjudicator with the formal disputes, because the decision rule depends on it.
- **Partial blinding.** The C reports remain recognisable by their statuses ("VERIFIED / CONDITIONAL"), as in the first pilot.

## Limits

- **One author.** The same assistant wrote the cases and the ground truth and ran the arms. The judge and the adjudicator are fresh agents of the same model.
- **C ran once per series**, so its own consistency was not measured.
- **Ten cases**, mostly in a family the model knows well.

## What follows

Across three tests — code review with Opus and with Haiku, the first architecture pilot, and this test — no result shows the model with Keel judging better than the model alone. In this test the model alone made no verdict error. It also corrected the ground truth. Keel's own verdict was wrong on one case (3.1), and its modelling assumption hid the flaw on another (4.3).

What Keel did provide, every time, is a computed status:
- the infeasibilities it confirmed (no repair among 1,767 candidates in 4.5);
- the verified alternatives;
- the deployment orders.

The tests have not measured whether that is worth its cost. A further test would need a different question, for example auditability or reproducibility, rather than "more correct verdicts".

## Provenance (added when published, 2026-12-16)

The pre-registration and the results are published together. Their order (12:24, then
13:03 on 2026-12-14) is the one their commits declare; no public timestamp attests it.
