# CAP v10.1.0, publish path: Keel model and fault-injection bench

## Version

- **Library:** dotnetcore/CAP, tag `v10.1.0`, commit `601a52ac251dc971391b0c0da68b5897226563a5`
  (2026-12-02). On 2026-12-15 it is also the tip of `master`, the default branch. The bench
  uses the NuGet packages `DotNetCore.CAP`, `DotNetCore.CAP.PostgreSql` and
  `DotNetCore.CAP.RabbitMQ` 10.1.0, and can be built against a CAP checkout instead. Every
  `file:line` below is in that commit.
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
| The retry pass reads up to 200 waiting rows in one query and processes them together | `IDataStorage.PostgreSql.cs:348-382` | `batched: ["outbox_relay"]` |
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
| INV-03 recoverable publication gap | REJECTED | with every hypothesis asserted: the broker drops an unconfirmed message and the row is marked sent. AMQP's behavior under the default options; see below |
| LIV-01 eventual publication | REJECTED, contradicted premise | checked without its three documented exceptions (below), it needs `batch_items_isolated`, which the code contradicts: one record that fails at every pass stops the retry pass ([dotnetcore/CAP#1827](https://github.com/dotnetcore/CAP/issues/1827)) |
| INV-06, LIV-02 | UNKNOWN, contradicted premise | `single_instance(outbox_cleanup)`, contradicted by the code |
| LIV-05 | CONDITIONAL | `fair_progress` has no source |

Worst case, every hypothesis withdrawn (for information): REJECTED on INV-03, INV-05, INV-06,
LIV-01 and LIV-02.

LIV-01's documented exceptions, each with its source, in `cap.problem.json`:

| Exception | Accepts | Source |
|---|---|---|
| `relay_gives_up` | CAP stops retrying after `FailedRetryCount` attempts | `configuration.md:166-170`, `messaging.md:155-159` |
| `expiry_before_done` | the collector deletes a `Failed` row after `FailedMessageExpiredAfter`, sent or not | `configuration.md:192-196` |
| `relay_unconfirmed` | `PublishConfirms` is false by default: a message the broker refuses counts as sent (AMQP without publisher confirms) | `rabbitmq.md:55`, RabbitMQ's publisher confirms page it links |

Without them, LIV-01 fails with every hypothesis asserted, through those three, and the
stopped batch stays hidden. They apply to LIV-01 only: INV-03 still sees the unconfirmed
send.

`tests/library_cap.rs` keeps this verdict as a test.

## Each premise

| Premise | Support | Outcome |
|---|---|---|
| `commit_errors_propagate` | source: `ICapPublisher.Default.cs:181-186` rethrows a failed insert; CAP commits only after it succeeded (line 178) | **confirmed by the code** |
| `workers_keep_no_volatile_state` | source: the retry pass rereads `Scheduled` and `Failed` rows from the database (`IDataStorage.PostgreSql.cs:348-353`); the retry count is stored with each state change (`:312-321`) | **confirmed by the code and by two tests**: `kill-after-commit`, `kill-mid-retry-pass` |
| `expiry_reads_current_state` | source: one `DELETE … FOR UPDATE SKIP LOCKED` selects and deletes on the row's current status (`IDataStorage.PostgreSql.cs:211-222`) | **confirmed by the code** |
| `single_instance(outbox_cleanup)` | contradicted: every CAP host starts a collector (`IProcessingServer.Cap.cs:95-103`); CAP is documented for several instances (`configuration.md:139-140`) | **the test finds no fault**: `two-collectors`. Keel stays UNKNOWN: it does not model several collectors, and one test is not a proof |
| `batch_items_isolated` | contradicted: the retry pass deserializes each row inside its read loop (`IDataStorage.PostgreSql.cs:367-376`), and a failed read retries nothing (`IProcessor.NeedRetry.cs:110-122`) | **defect reproduced**: `poison-row`, and `serializer-rollback` for a realistic cause, on 10.1.0 and on `master`. Reported: [dotnetcore/CAP#1827](https://github.com/dotnetcore/CAP/issues/1827) |
| `fair_progress` | no source | not tested: nothing was left for it once the stopped batch became `batch_items_isolated` |

Two behaviors are not premises: they break INV-03 and LIV-01 with every hypothesis asserted.
The bench reproduces both. Neither is a defect of CAP's default configuration: one is AMQP's
behavior without publisher confirms, the other is documented. The defect is in the option
meant to close INV-03.

| Counterexample | Outcome |
|---|---|
| INV-03: the broker refuses a message, CAP marks it `Succeeded` | **AMQP's behavior with the default options**: `PublishConfirms` is false (`rabbitmq.md:55`), so no confirmation is requested and a refused message is lost without a trace. `broker-nacks` |
| the same, with `PublishConfirms` true | **defect reproduced, a regression**: CAP 10.1.0 and `master` still mark the nacked message `Succeeded`; CAP 8.3.2 marks it `Failed` and retries it. `broker-nacks`. Already reported: [dotnetcore/CAP#1822](https://github.com/dotnetcore/CAP/issues/1822) (open), with this reproduction in a comment |
| LIV-01: the collector deletes a `Failed` row with retries left | **documented**: a failed message "will be removed from the database after `FailedMessageExpiredAfter` seconds" (`configuration.md:192-196`), 15 days by default, whether or not it was ever sent. `failed-row-expires` |
| LIV-01: CAP gives up after `FailedRetryCount` attempts | **documented** (`messaging.md:155-159`); `FailedThresholdCallback` is the documented hook. `broker-down-gives-up` |

### How `broker-nacks` makes the broker refuse

The topic routes to a durable queue declared with `x-max-length: 1` and
`x-overflow: reject-publish`, filled with one message beforehand. RabbitMQ refuses every further
message routed to it, and under publisher confirms answers with a `basic.nack`.

An unroutable message would not do: under confirms, the broker acks it, and returns it
(`basic.return`) only when `mandatory` is set.

A control publishes with RabbitMQ.Client, confirms enabled and tracked: it gets a nack
(`PublishException`, not a return). Then each version publishes in a CAP transaction:

| | `PublishConfirms` false | `PublishConfirms` true |
|---|---|---|
| CAP 10.1.0 and `master` | `Succeeded`, message in no queue | `Succeeded`, message in no queue |
| CAP 8.3.2 | `Succeeded`, message in no queue | `Failed`, retries 3: the nack is seen and the retry pass will try again |

Since d3e90d88 (the RabbitMQ.Client 7 upgrade, in 8.3.3), channels are created with confirms
enabled but not tracked (`new CreateChannelOptions(_isPublishConfirms, false)`,
`IConnectionChannelPool.Default.cs:138`), so `BasicPublishAsync` does not wait for them.

### The defect `batch_items_isolated` excludes

How it was found: in the first version of this model, the stopped retry pass was hidden in
`fair_progress`, a premise without a source. Writing the bench test for that premise found
the defect; Keel produced no counterexample, since it had no way to express a stopped batch.
Keel now has one: a component declared `batched`, and the hypothesis `batch_items_isolated`,
whose worst case is a record that fails at every pass, after which no record of the batch
advances.

A first version of the batch hypothesis left the counterexample hidden: LIV-01 already
failed with every hypothesis asserted, through the documented give-up and expiry and the
unconfirmed send. Declared as LIV-01's exceptions, with their sources, those three no longer
hide anything: on the real model, LIV-01 needs `batch_items_isolated`, and Keel gives the
trace: two rows committed, a record that fails enters the batch, no row is sent again.
Without a source, the hypothesis is a needed premise with that trace; with the citations
above in `contradicted_by`, LIV-01 is REJECTED with it (`tests/library_cap.rs`). Since the trace is found
without the documented losses, it says what ends it in the real system: "only until an
excepted behavior ends it: expiry_before_done: the collector deletes a Failed row
FailedMessageExpiredAfter seconds (15 days by default)…". The give-up cannot end it, since the
stopped relay retries nothing. One
over-approximation: Keel's relay stands for both the first send and the retry pass, so the
stopped batch stops first sends too, which CAP does not; the real trace needs the first send
to fail (a crash after the commit, a broker outage).

The retry pass reads up to 200 waiting rows in one query and deserializes each inside the read
loop (`IDataStorage.PostgreSql.cs:367-376`). One row whose `Content` does not deserialize fails
the whole read. `GetSafelyAsync` logs a warning and returns nothing (`IProcessor.NeedRetry.cs:110-122`),
so the pass retries nothing. The next pass reads the same rows and fails the same way.

While that row stays, no message is retried: neither one whose first send failed, nor one whose
process died between the commit and the send. `FailedThresholdCallback` never fires. First sends
are unaffected, since they do not go through the read.

Two tests reproduce it, on the 10.1.0 packages and on CAP built from `master`
([`bench/master-results.txt`](bench/master-results.txt)):

- **`poison-row`, the mechanism.** Two `Failed` rows: one with valid content, one with
  truncated content. For 15 s, with a retry pass every second, the valid row is never retried,
  and the warning `Get messages from storage failed` is logged at each pass. When the bad row is
  deleted, the valid row is published within a second.
- **`serializer-rollback`, a realistic cause.** Version 2 of an application replaces
  `ISerializer` (the documented extension point, `serialization.md`) with one that stores the
  content compressed. During a rolling rollback to version 1, both versions run when the broker
  goes down, and each leaves a message waiting for a retry. Version 2 then stops. Version 1,
  with CAP's JSON serializer, cannot read version 2's row (`JsonException: 'H' is an invalid
  start of a value`), so its own message is never retried. When version 2's row is deleted,
  version 1's message is published.

A renamed or deleted message type does not cause it: on the publish side, `Value` is read back
untyped (`JsonUtf8Serializer.Deserialize<Message>`).

No CAP issue reported it before 2026-12-15. The searches covered "Get messages from storage
failed", deserialize, NeedRetry, ISerializer, custom serializer and retry. The closest results
were #1757 (the retry processor not restarted after a resume, fixed in 8.4.1), #847
(compatibility across 3.0) and #1171 (base64 on consumer deserialization failure); none of them
is this. It is now [dotnetcore/CAP#1827](https://github.com/dotnetcore/CAP/issues/1827), from
the draft in [`issues/retry-pass-blocked-by-unreadable-row.md`](issues/retry-pass-blocked-by-unreadable-row.md).

## Observed along the way

Commit-time blocking: with the broker down, a publish in a CAP transaction sometimes takes 80 to
105 s to return from `CommitAsync`, against about 30 ms on other runs. Two pieces of code are
involved:

- the first send runs on the caller's thread, after the commit (`IDispatcher.Default.cs:89-106`);
- `GetConnection` waits synchronously for a new connection (`.GetAwaiter().GetResult()`) while
  holding the pool's lock (`IConnectionChannelPool.Default.cs:74-82`), so the caller and the
  background processors queue behind each other.

[dotnetcore/CAP#1431](https://github.com/dotnetcore/CAP/issues/1431) (closed in 2023) reports
the same symptom. Neither the cause nor how often it happens was measured.

It is not a premise of the model. The bench avoids it: `kill-mid-retry-pass` makes its waiting
rows by killing a process after its commit, not by publishing while the broker is down.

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
| RabbitMQ client connection, handshake and continuation timeouts | 3 s | the client's defaults |

Three tests change more, and say so:
- `broker-down-gives-up` sets `FailedRetryCount` to 3 (default 50);
- `failed-row-expires` sets `FailedMessageExpiredAfter` to 3 s (default 15 days);
- `broker-nacks` also runs CAP 8.3.2 ([`bench/cap-8.3.2`](bench/cap-8.3.2)), the last release
  before the RabbitMQ.Client 7 upgrade.

Run it from `bench/` with `./run.ps1`, which starts the two containers, builds and runs every
test. `./run.ps1 <test>` runs a single test, and `./run.ps1 all <CAP checkout>` builds against
CAP's source. [`bench/results.txt`](bench/results.txt) is the last full run on the 10.1.0
packages; [`bench/master-results.txt`](bench/master-results.txt) holds the three defect tests on
`master`.

## Upstream

| Defect | Issue | Status |
|---|---|---|
| `PublishConfirms` true: a nacked message is marked `Succeeded` | [dotnetcore/CAP#1822](https://github.com/dotnetcore/CAP/issues/1822) | already known; this bench's reproduction is in a comment |
| One unreadable row stops the retry of every message | [dotnetcore/CAP#1827](https://github.com/dotnetcore/CAP/issues/1827) | found here, through the premise `fair_progress` (now `batch_items_isolated`), and reported from [`issues/retry-pass-blocked-by-unreadable-row.md`](issues/retry-pass-blocked-by-unreadable-row.md) |
