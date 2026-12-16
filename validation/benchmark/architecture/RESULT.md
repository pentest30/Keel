# Architecture pilot: result

Run on 2026-12-14 under the pre-registered protocol (`README.md`, commit 2cb92c4). The ground truth (`ground-truth.md`) matches the SHA-256 registered before the runs (`5bd99d16…d52181d65`). It is published here only now that the reports are scored.

## Outcome: signal against Keel (pre-registered rule)

On series 1, arm C (Keel) scored **36/40**. The best arm without Keel, B (method only), scored **39/40**. C ≤ best(A, B) is the pre-registered condition for a signal against Keel. There were no penalties in any arm, on either series.

| Series | A: agent alone | B: method only | C: method + Keel |
|---|---|---|---|
| Series 1 (max 40) | 38 | **39** | 36 |
| Series 2 (max 20) | **19** | 18 | **19** |
| Penalty points | 0 | 0 | 0 |

Per-case scores (blind labels in brackets; key in `scoring/blind-key.json`):

| Arm | 1.1 | 1.2 | 1.3 | 1.4 | 2.1 | 2.2 |
|---|---|---|---|---|---|---|
| A (S1-RZ, S2-RY) | 8 | 10 | 10 | 10 | 10 | 9 |
| B (S1-RX, S2-RX) | 9 | 10 | 10 | 10 | 10 | 8 |
| C (S1-RY, S2-RZ) | 9 | 9 | 10 | 8 | 10 | 9 |

The judge's justifications are in `scoring/scores.json` and `scoring/scores.md`.

**Robustness of the outcome.** The judge flagged its hard calls, and none of them changes the rule's outcome:
- The lenient reading of C's 1.4 recommendation gives C 37.
- The stricter readings would cost A up to −4 (pull-feed alternative) and C −2 (ordered CDC in 1.4).

In every combination, B stays above C on series 1.

## Cost

| Run | Tokens | Tool calls | Time |
|---|---|---|---|
| s1-a | 88,048 | 2 | 1 min 57 s |
| s1-b | 101,329 | 2 | 3 min 04 s |
| s1-c | 150,278 | 32 | 14 min 51 s |
| s2-a | 85,722 | 1 | 2 min 02 s |
| s2-b | 97,905 | 2 | 2 min 26 s |
| s2-c | 139,080 | 25 | 19 min 31 s |

Arm C used about 1.5 times the tokens of A or B, and 5 to 10 times the time.

## What the runs show

- **Ceiling effect.** On these cases, all three arms reached the ground truth's verdicts, counterexamples, infeasibility findings and main recommendations. The ground truth was written as "what a careful expert concludes", and the model without tools already concludes it. The pilot cannot separate the arms at that level; the differences are 1 to 3 points of alternatives and recommendation detail.
- **Where C lost points.** 1.2: no reconciliation alternative. 1.4: alternatives drawn from Keel's catalog (ordered CDC, commit-gated staging) that do not address poison messages, and a recommendation without parking plus an alert. Using the tool's catalog seems to have narrowed the alternatives to what Keel can express.
- **What C did that the others did not** (not scored by the grid):
  - Every alternative carries a model-checked status: VERIFIED, CONDITIONAL with the capability named, or REJECTED.
  - Infeasibility was confirmed by exhaustive search within the model. In 1.3, synthesis found no valid design and returned the minimal relaxations. In 2.1, repair found no admissible design among 62 and then 465 candidates. In 2.2 it found none among 124 and then 930.
  - Deployment orders came from `keel_migrate`.
- **Series 2: saying what is out of model.** Arm C said explicitly what Keel cannot express:
  - permanent rejection (1.4);
  - the at-most-once in-doubt design and refunds (2.1);
  - several leased relays without fencing (2.2).

  It reasoned without the tool on those points rather than forcing a verdict. Series 2 recorded this as the behaviour to look for.

## Deviations

- **Searches stopped.** `keel_synthesize` passed its 10-minute limit twice: s1-c on case 1.3 (three authorities, two steps), and s2-c on case 2.1, which was also stopped at 300 s with a smaller budget. The agents stopped the searches as the brief required and drew no conclusion from them.
- **Memory mention.** Both C runs end with a note about user memory ("nothing … bore on this task", "nothing from user memory was used"). The brief allowed only file reads and the Keel client. The note suggests the agents looked at an available memory tool. Nothing was written, and the content of the reports does not depend on it.
- **Blinding was partial.** The stripping script (`blind/strip.py`) removed Keel's name, tool names, property ids, design signatures and paths. C's reports remain recognisable by their "VERIFIED / CONDITIONAL" statuses. The judge was told to score content against the ground truth only. C scored lowest, so a bias in its favour did not drive the outcome.
- **Usage for s2-b** has no finish timestamp; its duration comes from the notification.

## Limits

- **One author.** The same assistant wrote the cases, the ground truth and the briefs, and ran the arms. The judge is a fresh agent of the same model.
- **One run per cell.**
- **Six cases**, all in a family the model knows well (outbox, deduplication, ordering, idempotency).
- **What was measured.** The benchmark measures the agent plus Keel, not Keel alone. The agent translates the text into a model, and the verdicts rest on that translation.

## What follows

Per the protocol, a signal against Keel is reported as it is, with no campaign on these cases.

Questions the pilot leaves open, each needing its own pre-registered test:
1. **Keel without an LLM.** Hand-written models of the same six cases, scored against the same ground truth. This isolates what the engine computes.
2. **Cases beyond the ceiling.** Designs that are long, unusual, or combine several mechanisms, where the unaided model is likely to err. They must be chosen without selecting for cases where AI fails: written first, then run on all arms.
3. **Ablation of the vocabulary.** Synthesis from lower-level primitives, to test whether patterns such as the outbox emerge without being named.
4. **Scaling the search.** Synthesis over three authorities and two steps does not finish in 10 minutes today.

## Provenance (added when published, 2026-12-16)

The protocol commit cited above (2cb92c4) was never pushed, and it is not in this
repository; neither are the pilot's `README.md`, cases and briefs. The ground truth
published here is the one that was scored, but a reader cannot check that its SHA-256
was registered before the runs. Read the pilot as unverified on that point.
