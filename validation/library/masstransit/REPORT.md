# MassTransit v8.5.13: the bus outbox's publication path

The second library run through the same circuit as CAP (`../cap/REPORT.md`): model from the
code, a source for every asserted hypothesis, a fault test for every premise without a source
or contradicted, then a classification of each premise.

## The library and the version

- **MassTransit v8.5.13**, tag `v8.5.13`, commit `42e28676e3037acdf496b36b35b959bfe6318802`,
  the NuGet packages of the same version (`bench/Bench.csproj`). v8 is the last
  Apache-licensed line.
- **Path:** the *bus outbox* of `MassTransit.EntityFrameworkCore`, with the PostgreSQL lock
  statements and the RabbitMQ transport, default options.
- **Why this one:** its outbox is a different design from CAP's. CAP sends right after the
  commit on the caller's thread, then retries in a separate pass. MassTransit never sends on the
  caller's thread: a single background loop, `BusOutboxDeliveryService`, delivers everything, in
  order, under a row lock. Wolverine's durable outbox was the other candidate; its path goes
  through a sending agent, circuit breakers and a leader-elected reassignment of envelopes
  between nodes, so it is much longer.

## The path, as the code has it

| Step | Code |
|---|---|
| `Send`/`Publish` from a scope adds an `OutboxState` (once per scope and commit) and an `OutboxMessage` to the caller's `DbContext`; nothing is sent | `EntityFrameworkScopedBusContext.cs:59-81` |
| the caller's `SaveChanges` writes them with the business rows, in one transaction | EF Core's transactional `SaveChanges` |
| after a commit, the next message goes to a new outbox | `EntityFrameworkScopedBusContext.cs:64-71` |
| each pass locks **the oldest** outbox: `ORDER BY "Created" LIMIT 1 FOR UPDATE SKIP LOCKED` | `PostgresLockStatementFormatter.cs:29` |
| in that transaction, the messages are sent in sequence order; each is removed once `Send` returned | `BusOutboxDeliveryService.cs:117-149`, `222-341` |
| sends await the broker's confirmation (publisher confirms on, `AwaitAck` true); a nack or a return is an exception | `ConfigurationHostSettings.cs:28`, `RabbitMqMessageSendContext.cs:19`, `RabbitMqChannelContext.cs:56-63` |
| a send fault ends the outbox's delivery (`break`), and a pass that delivered nothing ends; the loop waits `QueryDelay` and starts again | `BusOutboxDeliveryService.cs:296-302`, `171-186`, `72-98` |
| nothing is ever given up or expired: no retry count is stored; only delivered outboxes are removed | `BusOutboxDeliveryService.cs:61`, `72-98`, `206-220` |

Keel's design (`masstransit.design.json`): `DB_COMMIT[effect+outbox]` and one
`outbox_relay`, confirmed, not giving up, not ordered (`Created` is set before the commit, and
instances skip each other's rows), declared `batched`. No cleanup worker, no consumer (publish
path only).

**`message_ids_unique` (added 2026-12, with the hypothesis).** Keel's worst case without it
is a commit whose outbox row has another message's id, so the insert does nothing and no row is
written. Here the hypothesis is asserted with a source, because the rows the relay reads are not
keyed by an id the application chooses:

- **`OutboxState`.** Keyed by `OutboxId` (`EntityFrameworkOutboxConfigurationExtensions.cs:288-289`).
  The library sets it with `NewId.NextGuid()` in a private field and adds the row as an insert
  (`EntityFrameworkScopedBusContext.cs:45`, `64-77`).
- **`OutboxMessage`.** Keyed by `SequenceNumber` (`:324-325`), which no code of the integration
  sets, so the database assigns it (`EntityFrameworkOutboxExtensions.cs:24-61`).
- **`MessageId`.** Defaults to `NewId.Next()` (`MessageSendContext.cs:33-35`), but the
  application can set it. It is a plain column with no unique index (`:327`; both unique
  indexes include `SequenceNumber`), so a repeated `MessageId` is still written.

The consumer side of the hypothesis (the inbox's alternate key on `MessageId, ConsumerId`,
`:245-249`) is outside this model, which has no consumer.

Unlike CAP, Keel's relay matches the code here without over-approximation: there is no
separate first send, every message goes through the delivery loop, so a stopped loop stops
everything.

## Keel's verdict

`keel verify --problem masstransit.problem.json --protocol-file masstransit.design.json` gives
**REJECTED**:

| Property | Verdict | Why |
|---|---|---|
| INV-01, INV-02, INV-07, INV-08, INV-13 | VERIFIED | they hold with every hypothesis withdrawn |
| INV-03 recoverable publication gap | VERIFIED | rests on `commit_errors_propagate`, `relay_marks_only_sent_rows`, `workers_keep_no_volatile_state`, `single_instance(outbox_relay)`, each with a source |
| INV-05 database-first visibility, INV-06 | VERIFIED | rest on `commit_errors_propagate` (and INV-06 on `workers_keep_no_volatile_state`), with sources |
| LIV-01 eventual publication | REJECTED, contradicted premise | needs `batch_items_isolated`, which the code contradicts: the trace is two commits, then a record that fails at every pass, after which nothing is sent |
| LIV-02, LIV-05 | CONDITIONAL | `fair_progress` has no source |

No exception is declared: MassTransit documents no loss on this path (no give-up, no expiry,
confirms on by default). The LIV-01 counterexample therefore has no `until`: nothing in the
library ends the situation.

Worst case, every hypothesis withdrawn (for information): REJECTED on INV-03, INV-05, INV-06,
LIV-01 and LIV-02.

`tests/library_masstransit.rs` keeps this verdict as a test.

## The premises

The bench (`bench/`, results in `bench/results.txt`) runs MassTransit unmodified against
PostgreSQL 16 and RabbitMQ 4 in Docker. One option differs from the defaults: `QueryDelay`
1 s instead of 5 s.

| Premise | Status | Evidence |
|---|---|---|
| `commit_errors_propagate` | **confirmed by the code** | `Send` only adds entities and returns its task (`EntityFrameworkScopedBusContext.cs:59-81`); the caller's `SaveChanges` is one transaction (EF Core documentation) |
| `relay_marks_only_sent_rows` | **confirmed by the code**, and by a test | removal and position only after a confirmed send (`BusOutboxDeliveryService.cs:281-318`); one outbox per commit, so no late commit behind the position (`EntityFrameworkScopedBusContext.cs:64-77`). `kill-mid-delivery` |
| `workers_keep_no_volatile_state` | **confirmed by the code and by a test** | progress lives in the lock transaction (`BusOutboxDeliveryService.cs:117-149`). `kill-mid-delivery`: a process killed after 3 of 5 confirmed sends loses nothing; the 3 are sent again (8 deliveries, 5 distinct), the documented at-least-once |
| `single_instance(outbox_relay)` | **confirmed by the code, the documentation and a test** | the row lock is held for the whole delivery (`PostgresLockStatementFormatter.cs:29`); the documentation says instances "coexist without a conflict". `two-instances`: two delivery services drain 40 outboxes together (36 and 44 messages), none twice |
| `fair_progress` | **no source; one case confirmed by a test** | `broker-outage`: 5 outboxes committed while the broker is stopped are delivered 2 s after it comes back, without a restart. A finite test does not establish that every step eventually succeeds, so the premise stays without a source |
| `batch_items_isolated` | **contradicted by the code, reproduced** | see below |
| unconfirmed send (design claim, not a hypothesis) | **confirmed by the code and by a test** | `full-queue`: a message the broker nacks stays in the outbox and is delivered once the queue has room |

## The head-of-line block (`batch_items_isolated`)

**What the code does.** Every pass locks the oldest outbox. When a send fails, the delivery of
that outbox stops and the pass ends; the next pass, `QueryDelay` later, locks the same oldest
outbox again. One outbox whose message fails every time therefore stops the delivery of every
later outbox, to every destination, for as long as it stays.

**Reproduced twice.**

- `oversized-message`, a permanent refusal. A 17 MiB message is above RabbitMQ 4's default
  `max_message_size` (16 MiB). RabbitMQ closes the channel at every attempt
  (`PRECONDITION_FAILED - message size 17826798 is larger than configured max size 16777216`).
  For 30 s, none of 3 later outboxes, to another queue, is delivered. Once the oversized outbox
  is deleted by hand, the 3 are delivered within 1 s.
- `full-queue`, a temporary refusal. One queue is full and declared with
  `x-overflow: reject-publish`, so RabbitMQ nacks every publish to it. An outbox to another
  queue waits as long as that queue stays full; once it has room, both are delivered within
  3 s.

**What the documentation promises, and how far.** The sentence, word for word
(`doc/content/3.documentation/3.patterns/11.transactional-outbox.md:31` in MassTransit's
repository at tag `v8.5.8`, commit `c1e5caa9a49ba4e56dbad6ed1b9c8f7843a9dba5`, the last tag that
still carries the documentation; the same sentence is on the current site,
<https://masstransit.massient.com/concepts/outbox>, section "Bus Outbox Behavior"):

> The delivery service uses the _OutboxState_ table to ensure that messages are delivered to
> the broker in the order they were published/sent. The _OutboxState_ table is also used to
> lock messages so that multiple instances of the delivery service can coexist without conflict.

The sentence names no scope. Everything else points to an order **within one outbox**, that is
within one `SaveChanges`:

- `OutboxState` holds one row per outbox, and the position it keeps, `LastSequenceNumber`, is
  per outbox (`BusOutboxDeliveryService.cs:226-231`, `312-318`). The messages of an outbox are
  read in `SequenceNumber` order (lines 54-59), and the delivery stops at the first fault
  (lines 296-302), so a later message of the same outbox never overtakes an earlier one. That
  stop is what the order needs.
- Across outboxes, the code does not keep an order, by design:
  - the second sentence lets several instances run, and each skips the rows the others locked
    (`SKIP LOCKED`, `PostgresLockStatementFormatter.cs:29`);
  - within one instance, the delivery loop runs up to 10 requests at a time, each on its own
    outbox (`BusOutboxDeliveryService.cs:66-70`, `79`; `RequestRateAlgorithm.cs:394-396`). That
    concurrency was added on purpose, to deliver outboxes in parallel (MassTransit/MassTransit
    #5114).
  - `ORDER BY "Created"` only picks which outbox comes next; with several requests or instances,
    outboxes are delivered side by side.
- The consumer outbox's sentence is scoped to one consumer's messages: "delivered to the message
  broker in the order they were produced" (same file, line 47).
- No test of MassTransit checks an order between outboxes. The one test of a send that always
  fails, `Should_not_spin_when_send_repeatedly_fails`
  (`tests/MassTransit.EntityFrameworkCoreIntegration.Tests/ReliableMessaging/BusOutbox_Specs.cs:342-410`,
  after discussion #5768), checks only that the loop backs off instead of spinning; it uses a
  single outbox.
- In discussion #6180, a maintainer describes the design as running in order, about the
  messages of one outbox ("there is no mechanism to track individual messages, by design").

**Classification.** Two things, kept apart:

1. **The block between unrelated outboxes is an implementation choice that the documentation
   does not require.** The documented order holds within an outbox; across outboxes, the code
   already delivers in parallel when it has several requests or instances. The block comes from
   the loop falling back to one request at a time: a request that delivers fewer than 10
   messages halves the request count (`RequestRateAlgorithm.cs:394-396`), and a request stopped
   at the failing outbox delivers none, so the count stays at 1 and every pass starts from that
   outbox. (Read in the code: under a burst, while several requests run, later outboxes may still
   go out until the count falls back to 1. The bench ran at low load, one request.)
2. **A message that can never be delivered has no way out, and stops the whole delivery until it
   is deleted by hand: an undocumented design limit.** No retry count is kept, no dead letter or
   set-aside exists, and the documentation says nothing of this case. Each attempt is logged as a
   send fault (`S-FAULT`), and nothing marks the message undeliverable. Within its own outbox,
   stopping is what the order needs; that it also stops every other outbox is point 1.

Keel's verdict does not depend on the classification: the code stops at the failing record, so
`batch_items_isolated` stays contradicted and LIV-01 REJECTED.

**Upstream.** A search of MassTransit's issues and discussions (read-only) found nothing on this
block. The closest are send faults in a loop for other causes (#5609, #5477, discussion #5768,
whose fix added the back-off) and the delivery order within an outbox (discussion #6180).
MassTransit asks for questions in GitHub Discussions, not issues (README, "GitHub Issues"; the
issue form is for bugs only). A draft, framed as a question, is in
`issues/undeliverable-message-stops-the-bus-outbox.md`; nothing is posted.

## Observed along the way

- **Commits do not wait for the broker.** During the outage, each `SaveChanges` with its
  outbox took at most 89 ms. CAP's commits blocked for 80 to 105 s in the same situation
  (`../cap/REPORT.md`), since CAP sends on the caller's thread.
- **A message without `DestinationAddress` is skipped** with a warning, then removed with its
  outbox (`BusOutboxDeliveryService.cs:246-250`, `320-330`): a loss, but the send path always
  sets the address. Read in the code, not run.

## Limits

- One storage and one transport: PostgreSQL and RabbitMQ. The SQL Server and MySQL lock
  statements also take the oldest outbox (`SqlServerLockStatementFormatter.cs:38`,
  `MySqlLockStatementFormatter.cs:29`); read, not run.
- The consumer side (inbox, consumer outbox) is outside the model.
- Keel's bounds: 2 operations, 1 crash.

## Running it again

```powershell
cd validation/library/masstransit/bench
./run.ps1              # every test
./run.ps1 full-queue   # one test
```

It starts `keel-mt-pg` (port 55433) and `keel-mt-rmq` (port 55673), which stay up afterwards.
