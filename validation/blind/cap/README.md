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
