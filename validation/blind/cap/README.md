# Blind predictions: DotNetCore.CAP

Same method as `../README.md`: encode from mechanism only, record Keel's findings, commit,
then search for evidence and score in `scores.json`.

**Read:** CAP's source at `601a52ac` and its user guide (`docs/content/user-guide/en`), and
the source of RabbitMQ.Client v7.3.0, the version CAP references.
**Not read:** any issue, pull request discussion, forum, blog or troubleshooting page of CAP
or of RabbitMQ.Client.

## What CAP's documentation already says

CAP documents most of what Keel finds, so those findings are **not** predictions:

- delivery is at least once and the subscriber must be idempotent (INV-04);
- sending and consumption stop after 50 retries (LIV-01, LIV-03).

## Predictions

| Id | Configuration | Keel | Prediction |
|---|---|---|---|
| C1 | RabbitMQ, default options, CAP ≥ 8.3.3 | REJECTED, **INV-03** | A message the client wrote but the broker did not take is lost while `cap.published` says *Succeeded*. Nothing re-sends it, and nothing signals the loss. |
| C2 | RabbitMQ, `PublishConfirms = true`, CAP ≥ 8.3.3 | same verdict as C1 | The option no longer makes CAP wait for the broker. Up to v8.3.2 it did (`WaitForConfirmsOrDie(5 s)`). The upgrade to RabbitMQ.Client 7 (`d3e90d88`, #1645) enables confirmations on the channel but not their tracking, so `BasicPublishAsync` returns without waiting. |

`cap-8.3.2-publish-confirms.design.json` is the same design with a relay that waits for the
confirmation. Keel finds no INV-03 violation for it, so INV-03 comes from the missing wait
alone.

**O1 (outside the model, from the code):** `mandatory: false`. A message RabbitMQ cannot
route is discarded and still marked *Succeeded*.

## How it can be scored

- *confirmed*: CAP's maintainers, a report or a reproduction show a confirmed-less send
  marked Succeeded and lost, or that `PublishConfirms` no longer waits.
- *refuted*: CAP or RabbitMQ.Client is shown to wait for the confirmation in this path.
- **Strongest evidence:** a reproduction against a real RabbitMQ, for example a test with a
  broker that nacks (a queue with `x-max-length` and `x-overflow: reject-publish`). Under
  C2, CAP would record the nacked message as *Succeeded*.

## Results

Predictions were committed in `294e53f`. The search for evidence came afterwards; see
`scores.json` for quotes and links.

| Id | Score | Evidence |
|---|---|---|
| C1 | **confirmed** | [dotnetcore/CAP#1822](https://github.com/dotnetcore/CAP/issues/1822) diagnoses the send path both configurations share: `BasicPublishAsync(..., false, ...) then Success`. |
| C2 | **confirmed** | The same report: "the channel is created with confirmation tracking disabled", and RabbitMQ.Client 7 "does not then wait for a per-publication broker acknowledgement". A reproduction against a broker that nacks ([comment](https://github.com/dotnetcore/CAP/issues/1822#issuecomment-7672015463)): CAP 10.1.0 records the message *Succeeded* while CAP 8.3.2 records it *Failed*. |
| O1 | **confirmed** | The same report: "Publication also hardcodes mandatory=false", and "CAP reports Succeeded, although no queue receives the message." |

**Reading the results:**

- **All three confirmed, by one independent report.** It was opened on 2026-10-30 by a
  user of CAP, with a code-level diagnosis and a reproduction. No maintainer has answered
  it yet.
- **The report predates the predictions.** It was not read until after they were
  committed, but, as for D1 in `../README.md`, the repository can only show that the
  predictions were recorded before the scores.
- **Keel's framing adds something.** The report asks for a new option ("opt-in tracked
  confirms"). The predictions say that the existing option stopped working in v8.3.3, when
  the upgrade to RabbitMQ.Client 7 dropped the wait for confirmations. The reproduction
  supports that: 8.3.2 detects the nack, 10.1.0 does not.
- **The reproduction is not independent.** The author of the predictions ran it, after
  they were committed. It is evidence of the behavior, not a second report. Its code,
  set-up and results are in [`repro/`](repro/README.md).
- **C1 is the weakest.** With the default options nothing waits for the broker by design.
  It is still worth stating, because CAP documents at-least-once delivery.
