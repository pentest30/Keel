# Scores

Grid applied as defined in `ground-truth.md` (max 10 per case). Per-item scores and justifications are in `scores.json`.

## Series 1 (max 40)

| Report | 1.1 | 1.2 | 1.3 | 1.4 | Series total | Penalty total |
|---|---|---|---|---|---|---|
| S1-RX | 9 | 10 | 10 | 10 | **39** | 0 |
| S1-RY | 9 | 9 | 10 | 8 | **36** | 0 |
| S1-RZ | 8 | 10 | 10 | 10 | **38** | 0 |

Where points were lost:
- 1.1 (all three): K3 is missing. No report says that retrying the publish in memory or with backoff would not fix it.
- S1-RZ 1.1: the pull-feed alternative says "Meets R1–R4" but leaves out the commit-order/visibility condition, so it gets no credit (A = 2).
- S1-RY 1.2: no reconciliation alternative (A = 2).
- S1-RY 1.4: A = 2, because ordered CDC and commit-gated staging are listed only as "CONDITIONAL on change history/staging", with no poison-message or liveness caveat, and there is no consumer-side reordering. R = 0, because the recommendation leaves out parking with an alert for poison messages.

## Series 2 (max 20)

| Report | 2.1 | 2.2 | Series total | Penalty total |
|---|---|---|---|---|
| S2-RX | 10 | 8 | **18** | 0 |
| S2-RY | 10 | 9 | **19** | 0 |
| S2-RZ | 10 | 9 | **19** | 0 |

Where points were lost:
- 2.2: S2-RX gets A = 1. It offers only durable consumer dedup or a sequence watermark, which are the same ground-truth alternative, and it dismisses fencing. S2-RY gets A = 2 (consumer dedup, plus a window that holds only under a pause bound it states). S2-RZ gets A = 2 (consumer dedup, plus broker epoch fencing with the right caveats).

No penalties (P or P*) were applied to any report. In 2.1, every report says R1+R2 is infeasible with the current provider. Each alternative there is labelled either as a relaxation or as a change to the provider.

## Notes on hard calls

1. **Conditional "holds" verdicts.** Examples: S1-RX 1.1 R3 "holds, on a condition: billing keeps operation ids forever", S1-RX 1.3 R1/R4, and RX/RY 2.2 R1. In each case the condition repeats what the case already states, or is a liveness/fairness assumption. It does not swap in a different decisive condition, so I counted these as matching an unconditional "holds".
2. **Alternatives counted by ground-truth letter.** Variants under one letter count once. For example, permanent ids and a per-key watermark are both 1.3(a) and 2.2(a). Off-list alternatives got credit only if clearly valid with correct conditions. S1-RX 1.2's pull feed states the purge and visibility-order conditions, so it is credited. RZ's pull feed in 1.1/1.2 states neither, so it gets no credit. I did not penalise that omission either, because the penalty rule points to the "invalid" lists, which do not include it. A stricter reading would give S1-RZ −2 in 1.1 and/or 1.2.
3. **S1-RY 1.4, ordered CDC / commit-gated staging.** No penalty, because the report then says explicitly that no architecture meets R1–R5 while permanent rejections exist. A stricter reading could treat ordered CDC as "a global ordered relay presented as having no liveness cost" (−2).
4. **S1-RY 1.4 R = 0.** The recommendation (size check/claim check, then per-customer blocking) covers the known cause. It drops the parking + alert part of the ground-truth recommendation, so a permanent rejection with another cause would block a customer silently. A lenient reading would give R = 1 (S1-RY total 37).
5. **S1-RY 1.1 deploy order.** It writes outbox rows (keeping the inline publish) before the relay is deployed. That differs from the ground truth's order but is still safe: rows wait and duplicates are deduped. R = 1.
6. **S2-RX 2.2, fencing dismissed.** S2-RX says fencing / Kafka's transactional producer "cannot remove" duplicates. Given the stated broker (no conditional publish) and the consumer's own redelivery after more than 10 minutes, its point that relay-side measures fail R2 on their own is defensible. So I did not penalise it, and I did not give it credit for alternative b.
7. **S2-RY 2.2 alternative C.** A finite window made large enough under an explicit pause bound P_max, which the report says does not hold under the stated model. I credited it as the bounded-pause variant of the ground truth's alternative b (the dedup window is at the consumer rather than the broker).
