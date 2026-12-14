# CAP: a message RabbitMQ nacks is recorded as Succeeded (PublishConfirms = true)

## Set-up

RabbitMQ 4.4.1 and PostgreSQL 16 run in Docker, with .NET SDK 9.0.

- A durable queue is bound to `cap.default.router` with the routing key `repro.order.placed`.
- The queue has `x-max-length: 1` and `x-overflow: reject-publish`, and is pre-filled with
  one message. RabbitMQ therefore **nacks** every further publish routed to it.

## Results (3 runs each, identical)

| Publisher | Options | What happened |
|---|---|---|
| RabbitMQ.Client 7.3.0 | confirms on, tracking on | `PublishException` (nack) — the control: the broker refuses the message |
| RabbitMQ.Client 7.3.0 | confirms on, tracking off (CAP's setting) | `BasicPublishAsync` returns normally |
| **CAP 10.1.0** | `PublishConfirms = true` | `cap.published`: **Succeeded, Retries 0**; message in no queue |
| CAP 10.1.0 | `PublishConfirms = false` | Succeeded, Retries 0 |
| **CAP 8.3.2** | `PublishConfirms = true` | `cap.published`: **Failed, Retries 3** (nack detected; the retry processor will try again) |
| CAP 8.3.2 | `PublishConfirms = false` | Succeeded, Retries 0 |

From v8.3.3 onwards, `PublishConfirms = true` no longer detects a nack. The message is lost:
CAP marks it Succeeded, so it never retries it, and `FailedThresholdCallback` never fires.
Cause: since d3e90d88 (RabbitMQ.Client 7 upgrade, #1645), channels are created with
`new CreateChannelOptions(_isPublishConfirms, false)`. Confirmations are enabled but not
tracked, so `BasicPublishAsync` does not await them. Before that commit, `SendAsync` called
`channel.WaitForConfirmsOrDie(TimeSpan.FromSeconds(5))`.

## Run

From this folder (`validation/blind/cap/repro`). `Repro.csproj` is CAP 10.1.0 and the raw
RabbitMQ.Client control; `cap-8.3.2/Repro832.csproj` is CAP 8.3.2.

```bash
docker run -d --name rmq -p 5672:5672 rabbitmq:4-management
docker run -d --name pg -e POSTGRES_PASSWORD=pw -p 5432:5432 postgres:16
docker exec pg psql -U postgres -c "CREATE DATABASE cap832"
dotnet build -c Release Repro.csproj && dotnet build -c Release cap-8.3.2/Repro832.csproj
R=bin/Release/net9.0/Repro.dll
dotnet $R setup && dotnet $R raw true && dotnet $R raw false
dotnet $R setup && dotnet $R cap true
dotnet $R setup && dotnet cap-8.3.2/bin/Release/net9.0/Repro832.dll true
```
