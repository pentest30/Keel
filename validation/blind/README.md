# Blind predictions

The validation in `../README.md` is partly circular. Keel's catalog was written with
those well-known failures in mind. This directory checks whether Keel finds failures
that nobody wrote into it.

## Method

1. **Choose systems whose catalog entries Keel lacks.** These are Dapr's transactional
   outbox and Wolverine's durable outbox. Marten and MassTransit were examined and left
   out, because their own documentation already describes the failures Keel would look
   for (see `excluded` in `predictions.json`).
2. **Encode from mechanism only.** Each design comes from its vendor's description of
   how it works, plus the source code, pinned to a commit. Troubleshooting pages, issue
   trackers and forums were not read.
3. **Record Keel's findings as predictions.** Where Keel's vocabulary could not express
   the mechanism, the model was extended first, and the extension is named in the
   prediction. For Dapr this is a resolver that neither fences nor discards, a commit
   marker deleted after publishing, and LIV-05.
4. **Commit before searching.** `predictions.json` is committed before any search for
   evidence, and is not edited afterwards. The commit timestamp is the record.
5. **Score afterwards.** Evidence goes in `scores.json`. Each prediction is scored
   *confirmed* (the vendor, its issue tracker or its users report the behaviour),
   *refuted* (the vendor shows it cannot happen), or *no evidence found*.

`tests/validation.rs` re-checks that Keel still reaches every recorded verdict.

## Predictions

| Id | System | Keel | Prediction |
|---|---|---|---|
| D1 | Dapr outbox, default | REJECTED, LIV-05 | A transaction that does not commit after its intent was published (for example, rejected by its own check) leaves an intent that is redelivered and rejected indefinitely. |
| D2 | Dapr outbox, default | REJECTED, LIV-05 | A *successful* operation does the same if the internal acknowledgement is lost after the marker was deleted. |
| D3 | Dapr outbox, discard | REJECTED, INV-03 | A transaction that commits after the subscriber stopped waiting (about 11 s) loses its event, while the client was told "success". |
| W1 | Wolverine durable outbox + inbox | VERIFIED | No lost, ghost or duplicate effects, while inbox records are kept. |
| W2 | Wolverine durable outbox | REJECTED, INV-09 | Messages about the same entity can be published out of order when an earlier one is re-sent from storage after a failure. |

## Limits

- **Five predictions from two systems** is a small sample.
- **The model checker is blind, but its author is not.** The encodings were written by
  an AI assistant whose training data may include these projects' issue trackers. Keel
  produced the predictions, but the choice of systems and encodings could still be
  influenced. Pinned sources and the committed file make every step inspectable.
- **Encodings are judgement calls.** In particular, W1/W2 approximate Wolverine's row
  deletion after an immediate send.

## Results

Predictions were committed in `567848a`. The search for evidence came afterwards; see
`scores.json` for quotes and links.

| Id | Score | Evidence |
|---|---|---|
| D1 | **confirmed** | [dapr/dapr#11267](https://github.com/dapr/dapr/issues/11267): a transaction that fails "after the outbox has published its internal message, for example on an etag mismatch or a `first-write` conflict" leaves state that "is then never written". The intent is rejected for redelivery, and "After a restart it is delivered again and the loop starts over." Dapr's docs describe the discard option as the way to "stop retrying to fetch the state". |
| D2 | no evidence found | Same code path as D1, but no report of it. |
| D3 | no evidence found | |
| W1 | not refuted | The Wolverine outbox bugs found ([#6014](https://github.com/JasperFx/wolverine/issues/6014), [#5034](https://github.com/JasperFx/wolverine/issues/5034), [#2279](https://github.com/JasperFx/wolverine/issues/2279)) are implementation defects outside the modelled design. |
| W2 | no evidence found | Wolverine treats ordering as a listener setting and does not claim the outbox preserves it. |

**Reading the results:**

- **One confirmed, none refuted.** One of four failure predictions is confirmed by an
  independent report and none is refuted. The confirmed one is the most useful kind: it
  needs no infrastructure failure, only a transaction that fails its own concurrency
  check after the intent was published.
- **"No evidence found" is not a refutation.** These failures need a lost
  acknowledgement, a commit later than about 11 s, or a node failure between two
  messages about one entity. Users would rarely notice or report them.
- **Keel missed the bug in the same report.** Issue #11267 also reports a code bug:
  the retry loop never stops, so the handler never reaches the reject/discard decision.
  A design-level model cannot see that.
- **D1's report predates the predictions.** It was opened on 2026-12-01, before the
  predictions were recorded. It was not read until after they were committed, but this
  cannot be shown from the repository alone. The commit history can only show that the
  predictions were recorded before the scores.
