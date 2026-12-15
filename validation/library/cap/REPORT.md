# CAP v10.1.0, publish path: Keel model and fault-injection bench

## Version

- **Library:** dotnetcore/CAP, tag `v10.1.0`, commit `601a52ac251dc971391b0c0da68b5897226563a5`
  (2026-12-02). The bench uses the NuGet packages `DotNetCore.CAP`, `DotNetCore.CAP.PostgreSql`
  and `DotNetCore.CAP.RabbitMQ` 10.1.0. Every `file:line` below is in that commit.
- **Set-up:** PostgreSQL 16 storage, RabbitMQ 4 transport, default `CapOptions` and
  `RabbitMQOptions`.
- **Why CAP rather than Brighter:** CAP's publish path is about 1,000 lines in five files.
  Brighter 10.8.2 (`fc5d04ac`) spreads it over bulk dispatch, a sweeper and confirmation
  callbacks; `OutboxProducerMediator.cs` alone is 1,811 lines.

## What is modeled

Only the publish path. Consumers, delayed messages and the dashboard are left out.

| Step in CAP | Code | Keel |
|---|---|---|
| `PublishAsync` in a CAP transaction inserts the `cap.published` row (status `Scheduled`) in the caller's transaction | `ICapPublisher.Default.cs:168-178` | `db_commit` with `outbox` |
| After the commit, the message is sent on the caller's thread (`EnablePublishParallelSend` is false) | `ICapTransaction.PostgreSql.cs:41-56`, `IDispatcher.Default.cs:89-106` | `outbox_relay` |
| The send is `BasicPublishAsync` with `mandatory` false and `PublishConfirms` false; the row is then marked `Succeeded` or `Failed` by a separate `UPDATE` | `ITransport.RabbitMQ.cs:45-49`, `IMessageSender.Default.cs:57-97` | `unconfirmed: true` |
| Three immediate attempts, then a retry pass every 60 s over `Scheduled` and `Failed` rows older than 240 s, until `Retries` reaches 50 | `IMessageSender.Default.cs:99-123`, `IProcessor.NeedRetry.cs:70-84`, `IDataStorage.PostgreSql.cs:348-353` | `gives_up: true` |
| The collector deletes expired `Succeeded` and `Failed` rows; a `Failed` row expires 15 days after it was added, sent or not | `IDataStorage.PostgreSql.cs:205-225`, `IMessageSender.Default.cs:92` | `outbox_cleanup`, `require_sent: false` |

The model is in [`cap.design.json`](cap.design.json) and [`cap.problem.json`](cap.problem.json).
Every element cites its code. The problem requires database-first visibility, eventual
publication and eventual materialization. It does not require at-most-once delivery: CAP
documents at-least-once (`docs/content/user-guide/en/cap/idempotence.md:74`).

## Keel's verdict

`keel verify --problem cap.problem.json --protocol-file cap.design.json` gives **REJECTED**:

| Property | Verdict | Why |
|---|---|---|
| INV-01, INV-02, INV-07, INV-08, INV-13 | VERIFIED | they hold with every hypothesis withdrawn |
| INV-05 database-first visibility | VERIFIED | rests on `commit_errors_propagate`, which cites the code |
| INV-03 recoverable publication gap | REJECTED | with every hypothesis asserted: the broker drops an unconfirmed message and the row is marked sent |
| LIV-01 eventual publication | REJECTED | with every hypothesis asserted: the collector deletes a row that was never sent |
| INV-06, LIV-02 | UNKNOWN, contradicted premise | `single_instance(outbox_cleanup)`, contradicted by the code; LIV-02 also `fair_progress` |
| LIV-05 | UNKNOWN, contradicted premise | `fair_progress`, contradicted by the bench (poison row) |

Worst case, every hypothesis withdrawn (for information): REJECTED on INV-03, INV-05, INV-06,
LIV-01 and LIV-02.

`tests/library_cap.rs` keeps this verdict as a regression test.

## Each premise

| Premise | Support | Outcome |
|---|---|---|
| `commit_errors_propagate` | source: `ICapPublisher.Default.cs:181-186` rethrows a failed insert; CAP commits only after it succeeded (line 178) | **confirmed by the code** |
| `workers_keep_no_volatile_state` | source: the retry pass rereads `Scheduled` and `Failed` rows from the database (`IDataStorage.PostgreSql.cs:348-353`); the retry count is stored with each state change (`:312-321`) | **confirmed by the code and by two tests**: `kill-after-commit`, `kill-mid-retry-pass` |
| `expiry_reads_current_state` | source: one `DELETE … FOR UPDATE SKIP LOCKED` selects and deletes on the row's current status (`IDataStorage.PostgreSql.cs:211-222`) | **confirmed by the code** |
| `single_instance(outbox_cleanup)` | contradicted: every CAP host starts a collector (`IProcessingServer.Cap.cs:95-103`); CAP is documented for several instances (`configuration.md:139-140`) | **the test finds no fault**: `two-collectors`. Keel stays UNKNOWN: it does not model several collectors, and one test is not a proof |
| `fair_progress` | no source in the code; contradicted by the bench | **defect reproduced**: `poison-row` |

Two behaviors are not premises: they break INV-03 and LIV-01 with every hypothesis asserted.
The bench reproduces both:

| Counterexample | Outcome |
|---|---|
| INV-03: the broker refuses a message, CAP marks it `Succeeded` | **defect reproduced**: `broker-drops`, with `PublishConfirms` false (the default) and true. With true, this is the regression found earlier (`validation/blind/cap/repro`) |
| LIV-01: the collector deletes a `Failed` row with retries left | **defect reproduced**: `failed-row-expires`. With the defaults, the failure has to last 15 days (or the retry processor stop for that long) |
| LIV-01: CAP gives up after `FailedRetryCount` attempts | **reproduced, documented** (`messaging.md:155-159`): `broker-down-gives-up`. `FailedThresholdCallback` is the documented hook |

### The defect `fair_progress` hides

The retry pass reads up to 200 waiting rows in one query and deserializes each inside the read
loop (`IDataStorage.PostgreSql.cs:348-376`). One row whose `Content` does not deserialize fails
the whole read. `GetSafelyAsync` logs a warning and returns nothing (`IProcessor.NeedRetry.cs:110-121`),
so the pass retries nothing. The next pass reads the same rows and fails the same way.

While that row stays, no message is retried: neither one whose first send failed, nor one whose
process died between the commit and the send. First sends are unaffected, since they do not go
through the read. A row can be unreadable when it was written under another serializer
configuration, truncated or edited by hand.

The test inserts two `Failed` rows: one with valid content, one with truncated content. For 15 s,
with a retry pass every second, the valid row is never retried, and the warning
`Get messages from storage failed` is logged at each pass. When the bad row is deleted, the valid
row is published within a second.

## Not tested, and why

Keel asked for no premise on these, so the bench does not cover them:

- **Several relay instances** (`single_instance(outbox_relay)`). The properties it would
  protect are already rejected with every hypothesis asserted, and at-most-once delivery is
  not required.
- **Double delivery** (a kill after the broker accepted the message, before the row is marked
  `Succeeded`). It is CAP's documented at-least-once.

## The bench

[`bench/`](bench/) is a .NET 10 console program, outside CAP's repository. CAP's code is not
modified. Faults are injected from outside:

- **Process kills:** a `DiagnosticListener` subscriber kills the process on CAP's `BeforePublish`
  event, after the commit and before the transport send.
- **Broker outage:** `docker stop` and `docker start` on the RabbitMQ container.
- **Several instances:** a second CAP host.
- **Bad state:** rows written directly to `cap.published`.

Timing options are shortened so that each test takes seconds:

| Option | Bench | Default |
|---|---|---|
| `FailedRetryInterval` | 1 s | 60 s |
| `FallbackWindowLookbackSeconds` | 2 s | 240 s |
| `CollectorCleaningInterval` | 1 s | 300 s |
| RabbitMQ client connection and handshake timeouts | 3 s | the client's defaults |

Two tests change one more option, and say so:
- `broker-down-gives-up` sets `FailedRetryCount` to 3 (default 50);
- `failed-row-expires` sets `FailedMessageExpiredAfter` to 3 s (default 15 days).

Run it from `bench/` with `./run.ps1`, which starts the two containers, builds and runs every
test. `./run.ps1 <test>` runs a single test. [`bench/results.txt`](bench/results.txt) is the
output of the last full run.

Nothing has been reported upstream.
