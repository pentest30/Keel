# Brighter 10.8.2: the transactional outbox's publication path

The third library run through the circuit of CAP (`../cap/REPORT.md`) and MassTransit
(`../masstransit/REPORT.md`), with one rule added: **Keel's vocabulary is frozen.** Nothing in
`src/` was changed for Brighter, so what Keel says here comes from primitives and hypotheses
that existed before it saw this library. The question is what Keel finds alone, what it cannot
express, and what only the bench finds.

## The library and the version

- **Brighter 10.8.2**, tag `10.8.2`, commit `d79d5cd70fe830d061f382ad5c416056c055d304`
  (2026-11-23), the NuGet packages of the same version (`bench/Bench.csproj`). The bench prints
  the loaded assembly's version, `10.8.2+d79d5cd7…`.
- **Path:** `DepositPostAsync` with the caller's PostgreSQL transaction, `ClearOutboxAsync` after
  the commit, and the `TimedOutboxSweeper`; the RabbitMQ async transport; default options.
- **Master** (`fc5d04ac`, 2026-12-15) has the same code at every line cited below that matters to
  the findings (read, not run).

## The path, as the code has it

All paths under `src/`, at the pinned commit.

| Step | Code |
|---|---|
| `DepositPostAsync` writes the message to the outbox in the caller's open transaction; a failed write throws `ChannelFailureException` | `RelationDatabaseOutbox.cs:1334-1338`, `OutboxProducerMediator.cs:295-308` |
| only a duplicate key is swallowed; PostgreSQL then aborts the transaction | `RelationDatabaseOutbox.cs:1344-1349` |
| after its commit, the application calls `ClearOutboxAsync`, which reads the deposited messages **by id** and sends them | `CommandProcessor.cs:1398-1450`, `OutboxProducerMediator.cs:449-514` |
| the `TimedOutboxSweeper` takes a lock, then reads up to `BatchSize` (100) undispatched messages older than `MinimumMessageAge` (5 s), **newest first**, skipping tripped topics | `TimedOutboxSweeper.cs:251-284`, `OutboxProducerMediator.cs:742-806`, `PostgreSqlQueries.cs:8-9` |
| the batch is mapped **inside the read loop**, with no catch per row | `RelationDatabaseOutbox.cs:1697-1712` |
| sends are isolated: each goes through a resilience pipeline that catches and logs, the loop goes on; a failed send trips its topic | `OutboxProducerMediator.cs:1314-1366`, `1584-1589` |
| the RabbitMQ producer always uses publisher confirms; a message is marked dispatched (by id) only in the ack callback | `RmqMessageGateway.cs:164-167`, `OutboxProducerMediator.cs:915-982`, `PostgreSqlQueries.cs:23` |
| a failed sweep is logged; the next one reads the same batch | `OutboxProducerMediator.cs:787-791`, `TimedOutboxSweeper.cs:236-249` |
| nothing is given up or expired: the circuit breaker only delays a topic; the archiver removes only dispatched messages | `OutboxCircuitBreakerOptions.cs`, `OutboxArchiver.cs:110-174` |
| the sweeper's lock is `InMemoryLock` by default, "localised to your process" | `ServiceCollectionExtensions.cs:538-542`, `InMemoryLock.cs:31-33` |
| messages are transient and the exchange is not durable by default | `RmqMessagingGatewayConnection.cs:61-64`, `195` |

Keel's design (`brighter.design.json`): `DB_COMMIT[effect+outbox]` and one `outbox_relay`,
confirmed, not giving up, not ordered (newest first), declared `batched`. No consumer (publish
path only).

## Keel's verdict

`keel verify --problem brighter.problem.json --protocol-file brighter.design.json` gives
**REJECTED**:

| Property | Verdict | Why |
|---|---|---|
| INV-01, INV-02, INV-07, INV-08, INV-13 | VERIFIED | they hold with every hypothesis withdrawn |
| INV-05 database-first visibility, INV-06 | VERIFIED | rest on `commit_errors_propagate` (and INV-06 on `workers_keep_no_volatile_state`), with sources |
| INV-03 recoverable publication gap | UNKNOWN, contradicted premise | may need `single_instance(outbox_relay)`, which the code contradicts; Keel does not model several relays |
| LIV-01 eventual publication | REJECTED, contradicted premise | needs `batch_items_isolated`, which the code contradicts: two commits, then a record that fails at every pass, after which no record of the batch advances |
| LIV-02, LIV-05 | CONDITIONAL | `fair_progress` has no source |

No exception is declared: Brighter documents no loss on the publication path (no give-up, no
expiry, confirms always on). So the LIV-01 counterexample has no `until`.

The ablation (`keel ablate`), every hypothesis asserted, then one withdrawn at a time:

| | commit_errors_propagate | relay_marks_only_sent_rows | workers_keep_no_volatile_state | batch_items_isolated | fair_progress | single_instance(outbox_relay) |
|---|---|---|---|---|---|---|
| INV-03 | needed | needed | unmodeled | - | - | unmodeled |
| INV-05 | needed | - | - | - | - | - |
| INV-06 | needed | - | unmodeled | - | - | - |
| LIV-01 | needed | needed | unmodeled | **needed** | unmodeled | unmodeled |
| LIV-02 | needed | - | unmodeled | - | unmodeled | - |
| LIV-05 | - | - | unmodeled | - | unmodeled | - |

Worst case, every hypothesis withdrawn (for information): REJECTED on INV-03, INV-05, INV-06,
LIV-01, LIV-02, 19,744 states; 674 with every hypothesis asserted; 27 ablation runs.

## The premises

| Premise | Status | How |
|---|---|---|
| `commit_errors_propagate` | confirmed by the code | `OutboxProducerMediator.cs:295-308`, `RelationDatabaseOutbox.cs:1344-1349` |
| `relay_marks_only_sent_rows` | confirmed by the code | marked by id in the ack callback: `OutboxProducerMediator.cs:915-948`, `PostgreSqlQueries.cs:23` |
| `workers_keep_no_volatile_state` | confirmed by the code and a test | each sweep reads the database; bench `kill-after-commit` |
| `batch_items_isolated` | **contradicted; defect reproduced** | the read loop, `RelationDatabaseOutbox.cs:1697-1712`; bench `unreadable-header`, `unreadable-row` |
| `single_instance(outbox_relay)` | contradicted by the code; the test shows no loss, only duplicates | `InMemoryLock` by default, and `ClearOutbox` beside the sweeper; bench `two-sweepers` |
| `fair_progress` | no source; confirmed by a test for one scenario | bench `backlog-after-outage`; stays unsourced in the model, a test is not a proof for every run |

The sends being isolated is confirmed by the code and by two tests (`poison-other-topic`,
`poison-same-topic`): a message over RabbitMQ's 16 MiB limit fails, and the 4 messages read in
the same batch after it are delivered, on another topic or on the same one. Keel's
`batch_items_isolated` asks for the whole pass to be isolated, and the pass is not: its read is
the weak point.

## The defect: one unreadable row stops the sweeper

**What happens.** The sweeper reads its batch in one query and maps each row inside the read
loop (`RelationDatabaseOutbox.cs:1697-1712`). A row that fails to map fails the whole read. The
error is logged (`OutboxProducerMediator.cs:787-791`), the next sweep reads the same batch, newest
first, and fails again. Nothing sets the row aside. Until someone deletes the row, the sweeper
sends nothing: not the messages whose `ClearOutbox` failed while the broker was down, not those of
a process that died between its commit and its `ClearOutbox`.

`ClearOutbox` itself still works for other messages, since it reads by id (bench: a sixth
message cleared explicitly is delivered). So new traffic flows while the backlog that only the
sweeper can deliver is stuck. This is the same structure as CAP's retry pass
([dotnetcore/CAP#1827](https://github.com/dotnetcore/CAP/issues/1827)).

**How Brighter writes such a row by itself.** The header bag is written as JSON with Brighter's
options (`RelationDatabaseOutbox.cs:1633`) and read back with `DictionaryStringObjectJsonConverter`,
which reads a number that is not an `Int32` with `GetDecimal`
(`Serialization/DictionaryStringObjectJsonConverter.cs:99-103`). A `double` past `decimal`'s range
(about 7.9e28) is written without complaint and cannot be read back. In the bench, a message
mapper sets `header.Bag["score"] = 1e30`; the deposit succeeds, the row holds
`{"score":1E+30}`, and every sweep then fails with
`JsonException: The JSON value could not be converted to …Dictionary[String,Object]`.

So there are two defects, and either is enough to be worth reporting:

1. **Brighter writes a header bag it cannot read** (the serializer is not symmetric for numbers).
2. **One unreadable row stops the sweeper for every message** (the read is not isolated per row).

**Tests** (`bench/results.txt`):

- `unreadable-header`: 4 ordinary messages, then one whose bag holds 1e30, all deposited and not
  cleared. With the row, after 20 s: 0 of the 4 delivered, 42 errors logged. After deleting
  it: 4 of 4 at once.
- `unreadable-row`: the minimal reproduction, by hand. One of 5 rows gets a `MessageType` this
  version does not know (`Enum.Parse` throws). 0 of 4 delivered in 20 s; a sixth message, cleared
  explicitly, is delivered; after deleting the row, the 4 go at once.

**Upstream, read only.** Nothing in BrighterCommand/Brighter's issues on either point. The
closest is #4151 (closed): the naming policy changed header-bag *keys* on a round trip. A
different symptom of the same JSON options.

## What Keel found, what it could not express, what only the bench found

**Found by Keel alone.** With the vocabulary frozen, the ablation named `batch_items_isolated` as
needed by LIV-01, without a source, with the trace of the stopped batch. That is what sent the
bench to the read loop. Two caveats keep this modest:

- `batch_items_isolated` was added to the vocabulary after CAP, for exactly this kind of defect.
  Brighter is the first library where it was already there before the model was written.
- I knew CAP's defect. The reading of the read loop was not blind.

**Not expressible, and Keel says so.**

- *Several senders.* `single_instance(outbox_relay)` is unmodeled: Keel cannot show what goes
  wrong without it, and gives UNKNOWN on INV-03 rather than VERIFIED. The bench answers what Keel
  could not: two sweepers lose nothing, and send each of the 40 messages twice.
- *Fairness under load.* `fair_progress` is unmodeled; the bench drains one backlog of 250, in
  40 s once the broker is back.

**Not expressible, and Keel is silent.**

- *The broker losing what it confirmed.* With the defaults (transient messages, non-durable
  exchange), a RabbitMQ restart loses messages that Brighter already marked dispatched (bench
  `broker-restart`: 3 marked, 0 left; with `PersistMessages` and a durable exchange,
  `broker-restart-durable` keeps all 3). Keel's `broker_keeps_accepted` only reaches the consumer
  side, and this model has no consumer, so no property of the model sees it. It is a documented
  default (`RmqMessagingGatewayConnection.cs:61-64`: "Defaults to false"), not a defect. It also
  caught the bench itself: the first `backlog-after-outage` run counted 250 of 251, the missing one
  being the message left in the queue when the broker stopped.

**Only from the bench.** The realistic way to produce the unreadable row (a number in the header
bag) comes from reading the serializer, which Keel does not model. So do the duplicates' rate
(every message, with two sweepers) and the drain time of a backlog.

## Observed along the way

- With the broker down, each commit followed by `ClearOutboxAsync` took about 0.6 s (250 in
  144 s); CAP's took 80 to 105 s.
- Brighter keeps its logger factory in a static field, set by the first host that builds a command
  processor. The bench builds several hosts in one process and had to share one factory (the
  first run failed with `ObjectDisposedException` on `LoggerFactory`). Not a defect for an
  application with one host.

## Limits

- The bench shortens `TimerInterval` and `MinimumMessageAge` to 1 s (defaults 5 s and 5 s).
- One store, PostgreSQL. The read loop and the header-bag reader are in `RelationDatabaseOutbox`,
  the base class of the MySQL, SQL Server, SQLite and Spanner outboxes too, and none of them
  overrides `MapListFunctionAsync`, `MapAMessage` or `GetContextBag` (read, not run).
- The consumer side (inbox) is not modeled.
- Master was read, not run.

## Running it again

From `bench/`, with Docker and the .NET 10 SDK:

```powershell
./run.ps1
```

It starts `keel-br-pg` (PostgreSQL 16, port 55434) and `keel-br-rmq` (RabbitMQ 4, port 55674),
builds the bench against the NuGet packages of Brighter 10.8.2 and runs every test;
`./run.ps1 <test>` runs one. The model is checked by `cargo test --test library_brighter`.
