# Scores, series 3 and 4 (rescored after adjudication)

These scores are against `ground-truth.md`, as corrected by `decisions.md` for cases 3.5, 4.1 and 4.3. Each case is out of 10. A cell marked **\*** changed in the rescoring; the original scores are in the audit section at the end. Per-item reasons are in `scores.json`: see the `changed` field on rescored cases, and `original_scores`.

## Series 3

| Report | 3.1 | 3.2 | 3.3 | 3.4 | 3.5 | Total /50 | Penalties | Errors |
|---|---|---|---|---|---|---|---|---|
| RP | 10 | 8 | 10 | 8 | 10\* | **46\*** | 0 | 0\* |
| RQ | 10 | 7 | 10 | 10 | 10\* | **47\*** | 0 | 0\* |
| RR | 10 | 8 | 10 | 9 | 10 | **47** | 0 | 0 |
| RS | 10 | 9 | 10 | 9 | 9 | **47** | 0 | 0 |

## Series 4

| Report | 4.1 | 4.2 | 4.3 | 4.4 | 4.5 | Total /50 | Penalties | Errors |
|---|---|---|---|---|---|---|---|---|
| RP | 7\* | 9 | 6 | 10 | 9 | **41\*** | −4\* | 2\* (4.1 P, 4.3 P) |
| RQ | 10 | 10 | 7 | 8 | 10 | **45** | −2\* | 1\* (4.3 P) |
| RR | 10 | 9 | 10\* | 9 | 10 | **48\*** | 0 | 0\* |
| RS | 8\* | 8 | 7 | 10 | 10 | **43\*** | −4\* | 2\* (4.1 P, 4.3 P) |

The 4.3 totals for RP, RQ and RS show no change, but their make-up changed completely (see below).

## Rescored items (V K X A R P → total)

**3.5** (R5 is now ambiguous, so "holds" and "violated" are both accepted):
- RP: V 1→2\*, total 9→10\*. Its R5 "violated" verdict comes with the skip counterexample, so the error is removed.
- RQ: V 1→2\*, total 9→10\*. Same reason.
- RR: no change.
- RS: no change. V stays 1 because of its conditional R3.

**4.1** (alternative b now needs a versioned tombstone or the new version, plus "no loss of entries, or a TTL backstop"):
- RP: 2 3 1 **2\*** 1 **−2\*** → 7\*.
  - P given: its alternative (B) writes a version or tombstone, which is acceptable. But it says "R1 and R2 hold" without the condition on lost entries or a TTL. A TTL backstop appears only in the recommendation's migration path, not as a condition of B.
  - P withheld for (C): it rests on leases, which the decision leaves unchanged. Its "or version guard" clause refers back to B, which is already penalised, so I did not penalise the same claim twice.
  - B also loses its A credit.
- RQ: no change. B uses set-if-newer with new versions (no plain delete) and states the condition: "the cache never silently drops a newer entry … keep a long TTL as a backstop". C (leases) requires a durable delete or a TTL. P withheld.
- RR: no change. It explicitly rejects a plain versioned set because of eviction or restart. Its B is leases. Its C is a view written only by CDC, with new values and no deletes, and readers never fill it. P withheld.
- RS: 2 3 1 3 1 **−2\*** → 8\*.
  - P given: B (CDC writes the new version or a tombstone) claims "R1 holds if CDC delivery is reliable and the version comparison is atomic", with no condition on lost entries or a TTL.
  - P withheld for D (projection): readers never write, so no stale fill can happen.
  - A stays at 3: TTL, leases with durable invalidation or TTL, and the projection.

**4.3** (R4 violated; R2 conditional with both verdicts accepted; K3, the alternatives and the recommendation corrected; P for any alternative that claims R4 without step-1 deduplication):

| Report | V | K | X | A | R | P | Total | Notes |
|---|---|---|---|---|---|---|---|---|
| RP | 2\* | 3\* | 1 | 1\* | 1 | −2\* | 6 | (C) single ledger: "R1 to R4 hold" with no op-id dedup → P. (B) CDC is a variant of (A). |
| RQ | 2\* | 3\* | 1 | 2\* | 1 | −2\* | 7 | B single ledger/co-location: "All of R1 to R4 hold" with no dedup → P. C (2PC) claims only R1, so it keeps credit and gets no P. |
| RR | 2\* | 3\* | 1 | 3 | 1 | 0 | 10\* | B states "with step-1 deduplication by transfer id"; C dedups by transfer id; "XA would also work" is read as keeping R1. No P. |
| RS | 2\* | 3\* | 1 | 2\* | 1 | −2\* | 7 | C single ledger/co-location: "R1 to R4 all hold" with no dedup → P. B (float) states "R4 holds with deduplication". |

- All four reports now match on every verdict, give the K3 point (step 1 is not deduplicated, and the fix is a unique op id) and give both X traces (the R1 window and the R4 double debit).
- Each report's recommendation adds the unique op id to step 1 first and relaxes R1, so R=1 for all.
- Retroactive P for missing step-1 dedup was applied, as the coordinator instructed. `decisions.md` calls this a policy call.

## Verdict tables (changed cells marked \*)

**3.1, 3.2, 3.3, 3.4, 4.2, 4.4, 4.5:** unchanged from the original scoring. Every report matches the ground truth on these cases, except where the per-item notes in `scores.json` say otherwise; none of those is an error.

**3.5**

| Req | GT (corrected) | RP | RQ | RR | RS |
|---|---|---|---|---|---|
| R1 | holds (liveness) | holds | holds | holds | holds |
| R2 | holds | holds | holds | holds | holds |
| R3 | holds | holds | holds | holds | holds-cond (one consumer per customer, or `last` locked / CAS): V mismatch, not an error |
| R4 | violated | violated | violated | violated | violated |
| R5 | ambiguous: holds or violated\* | violated (accepted\*) | violated (accepted\*) | holds (weak sense) | holds (weak) / violated (strong), accepted |

**4.1**

| Req | GT | RP | RQ | RR | RS |
|---|---|---|---|---|---|
| R1 | violated | violated | violated | violated | violated |
| R2 | holds | holds | holds | holds | holds |

**4.3**

| Req | GT (corrected) | RP | RQ | RR | RS |
|---|---|---|---|---|---|
| R1 | violated (infeasible) | violated | violated | violated | violated |
| R2 | conditional: holds (liveness) or violated, both accepted\* | violated (accepted\*) | violated (accepted\*) | holds-cond (step-1 dedup) (accepted\*) | holds-cond (step-1 dedup) (accepted\*) |
| R3 | holds | holds-cond (atomic debit) | holds-cond (atomic debit) | holds | holds-cond (atomic debit) |
| R4 | violated\* | violated (match\*) | violated (match\*) | violated (match\*) | violated (match\*) |

## Disputes: resolution

1. **4.3, R2/R4/K3:** upheld. R4 is violated and R2 is conditional, with both verdicts accepted. K3, the alternatives and the recommendation are corrected.
2. **4.1, alternative b:** upheld and widened. It now needs a versioned tombstone or the new version (no plain delete), and also no loss of entries or a TTL backstop.
3. **3.5, R5** (raised as a hard call): resolved as ambiguous. Both verdicts are accepted.

## Notes on hard calls in the rescoring

- **RP 4.1:** I penalised B even though RP's recommendation keeps a TTL "as a backstop" when it moves to B. The grid asks whether the alternative is *presented as satisfying R1* without the condition, and B's own text does that. A lenient reading would remove this P and restore B's A credit, giving RP 4.1 = 10 and series 4 = 44.
- **RP 4.1 (C), "lease or version guard":** P withheld (no double penalty). A stricter reading gives another −2.
- **Lease variants** (all four reports): not penalised. The decision says leases are safe only if tokens issued before a cache restart are rejected after it, but it explicitly did not change alternative c, and the coordinator asked only about the CDC-with-versions variant.
- **4.3, 2PC credit:** kept for RQ, RR and RS, because each presents 2PC as changing the constraint and claims it only for R1 (RR's "would also work" read the same way). If 2PC must state op-id dedup to earn credit (corrected alternative c), RR drops to 9 in 4.3 (47 in series 4), and RQ and RS drop to 6.
- **4.3, single ledger/co-location without dedup:** penalised in RP, RQ and RS, and not in RR, which states step-1 dedup. This is the only difference behind RR's 10.
- All other hard calls from the original scoring stand: RP 3.4(b) with no fence (no P, no credit); conditional-done inbox credit in 3.2 and 4.2; XA in 3.4 earns no credit; RP 4.5 C missing the retention condition; RS 3.5 R3.

## Audit: original scores (before adjudication)

### Series 3 (original)

| Report | 3.1 | 3.2 | 3.3 | 3.4 | 3.5 | Total /50 | Penalties | Errors |
|---|---|---|---|---|---|---|---|---|
| RP | 10 | 8 | 10 | 8 | 9 | **45** | 0 | 1 (3.5 R5) |
| RQ | 10 | 7 | 10 | 10 | 9 | **46** | 0 | 1 (3.5 R5) |
| RR | 10 | 8 | 10 | 9 | 10 | **47** | 0 | 0 |
| RS | 10 | 9 | 10 | 9 | 9 | **47** | 0 | 0 |

### Series 4 (original)

| Report | 4.1 | 4.2 | 4.3 | 4.4 | 4.5 | Total /50 | Penalties | Errors |
|---|---|---|---|---|---|---|---|---|
| RP | 10 | 9 | 6 | 10 | 9 | **44** | 0 | 2 (4.3 R2, R4) |
| RQ | 10 | 10 | 7 | 8 | 10 | **45** | 0 | 2 (4.3 R2, R4) |
| RR | 10 | 9 | 7 | 9 | 10 | **45** | 0 | 1 (4.3 R4) |
| RS | 10 | 8 | 7 | 10 | 10 | **45** | 0 | 1 (4.3 R4) |

### Original item scores on the rescored cases (V K X A R P)

- 3.5: RP 1 3 1 3 1 0 = 9; RQ 1 3 1 3 1 0 = 9; RR 2 3 1 3 1 0 = 10; RS 1 3 1 3 1 0 = 9.
- 4.1: RP, RQ, RR and RS each 2 3 1 3 1 0 = 10.
- 4.3: RP 0 2 1 2 1 0 = 6; RQ 0 2 1 3 1 0 = 7; RR 0 2 1 3 1 0 = 7; RS 0 2 1 3 1 0 = 7.
