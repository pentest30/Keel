# Brighter 10.8.2: the transactional outbox's publication path

The third library run through the circuit of CAP (`../cap/REPORT.md`) and MassTransit
(`../masstransit/REPORT.md`), with one rule added: **Keel's vocabulary is frozen.** Nothing in
`src/` was changed for Brighter, so what Keel says here comes from primitives and hypotheses
that existed before it saw this library. The question is what Keel finds alone, what it cannot
express, and what only the bench finds. One property was added after the study, out of the
freeze, and is marked as such (INV-14, below).

The model was re-run with the vocabulary of 2026-12: see the last section.

## The library and the version

- **Brighter 10.8.2**, tag `10.8.2`, commit `d79d5cd70fe830d061f382ad5c416056c055d304`
  (2026-11-23), the NuGet packages of the same version (`bench/Bench.csproj`). The bench prints
  the loaded assembly's version, `10.8.2+d79d5cd7…`.
- **Path:** `DepositPostAsync` with the caller's PostgreSQL transaction, `ClearOutboxAsync` after
  the commit, and the `TimedOutboxSweeper`; the RabbitMQ async transport; default options.
- **Master** `6b9ae028` (2026-12-16), after PR #4836: the two defect tests and the header-type
  test were rerun against Brighter built from that source (`bench/master-results.txt`), with the
  same results. The read loop is at `RelationDatabaseOutbox.cs:1699` and `1714` there, the
  `GetDecimal` at `DictionaryStringObjectJsonConverter.cs:108`.

## The path, as the code has it

All paths under `src/`, at the pinned commit.

| Step | Code |
|---|---|
| `DepositPostAsync` writes the message to the outbox in the caller's open transaction; a failed write throws `ChannelFailureException` | `RelationDatabaseOutbox.cs:1334-1338`, `OutboxProducerMediator.cs:295-308` |
| on PostgreSQL the insert ends with `ON CONFLICT ("messageid") DO NOTHING`: a second message with an id already in the outbox raises nothing and is not written, while the rest of the transaction commits (bench `duplicate-id`). The duplicate-key catch of `RelationDatabaseOutbox.cs:1344-1349` is not reached on PostgreSQL. The id is `request.Id`, which the application chooses | `PostgreSqlQueries.cs:16`, `JsonMessageMapper.cs:49`, `Event.cs:62-68` |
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
| INV-14 a confirmed message stays held by the broker (added after the study) | UNKNOWN, contradicted premise | rests on `broker_keeps_accepted` alone, which the transient defaults contradict |

No exception is declared: Brighter documents no loss on the publication path (no give-up, no
expiry, confirms always on). So the LIV-01 counterexample has no `until`.

The ablation (`keel ablate`), every hypothesis asserted, then one withdrawn at a time:

| | commit_errors_propagate | relay_marks_only_sent_rows | workers_keep_no_volatile_state | batch_items_isolated | fair_progress | single_instance(outbox_relay) | broker_keeps_accepted |
|---|---|---|---|---|---|---|---|
| INV-03 | needed | needed | unmodeled | - | - | unmodeled | - |
| INV-05 | needed | - | - | - | - | - | - |
| INV-06 | needed | - | unmodeled | - | - | - | - |
| INV-14 (added after) | - | - | - | - | - | - | unmodeled |
| LIV-01 | needed | needed | unmodeled | **needed** | unmodeled | unmodeled | - |
| LIV-02 | needed | - | unmodeled | - | unmodeled | - | - |
| LIV-05 | - | - | unmodeled | - | unmodeled | - | - |

Worst case, every hypothesis withdrawn (for information): REJECTED on INV-03, INV-05, INV-06,
LIV-01, LIV-02, 19,744 states; 674 with every hypothesis asserted; 27 ablation runs.

## The premises

| Premise | Status | How |
|---|---|---|
| `commit_errors_propagate` | confirmed by the code, under a premise outside the vocabulary | a failed write throws (`OutboxProducerMediator.cs:295-308`). A duplicate id does not fail: it is dropped in silence (`PostgreSqlQueries.cs:16`, bench `duplicate-id`). So the hypothesis holds only if **message ids are unique per message**, which Keel cannot express (it has one id per operation) and the application must ensure |
| `relay_marks_only_sent_rows` | confirmed by the code | marked by id in the ack callback: `OutboxProducerMediator.cs:915-948`, `PostgreSqlQueries.cs:23` |
| `workers_keep_no_volatile_state` | confirmed by the code and a test | each sweep reads the database; bench `kill-after-commit` |
| `batch_items_isolated` | **contradicted; defect reproduced, on 10.8.2 and on master after #4836** | the read loop, `RelationDatabaseOutbox.cs:1697-1712`; bench `unreadable-header`, `unreadable-row`; also the producer lookup outside the send's pipeline (`OutboxProducerMediator.cs:1321`), #4823, fixed by #4836 |
| `single_instance(outbox_relay)` | contradicted by the code; the test shows no loss, only duplicates | `InMemoryLock` by default, and `ClearOutbox` beside the sweeper; bench `two-sweepers` |
| `fair_progress` | no source; confirmed by a test for one scenario | bench `backlog-after-outage`; stays unsourced in the model, a test is not a proof for every run |
| `broker_keeps_accepted` (INV-14, added after) | contradicted by the defaults; documented | transient messages and a non-durable exchange (`RmqMessagingGatewayConnection.cs:61-64`, `195`); bench `broker-restart` |

The sends being isolated is confirmed by the code and by two tests (`poison-other-topic`,
`poison-same-topic`): a message over RabbitMQ's 16 MiB limit fails, and the 4 messages read in
the same batch after it are delivered, on another topic or on the same one. Keel's
`batch_items_isolated` asks for the whole pass to be isolated, and the pass is not: its read is
the weak point.

## Upstream: the same class of defect, at another place

[BrighterCommand/Brighter#4823](https://github.com/BrighterCommand/Brighter/issues/4823) (opened
2026-12-07): the sweeper stopped dispatching every message when one outstanding message had no
matching producer. The producer lookup ran outside the send's resilience pipeline
(`OutboxProducerMediator.cs:1321` at 10.8.2), so its exception left the send loop and the rest of
the batch waited. PR [#4836](https://github.com/BrighterCommand/Brighter/pull/4836), merged on
2026-12-14, fixes it: it changes only `OutboxProducerMediator.cs`, where a sweep now logs, trips
the topic and goes on.

It is the same class as the defect below (one item of the batch stops the whole pass), at a
different place: #4823 is in the send loop, this one is in the read. #4836 does not touch the
read: `MapListFunctionAsync` is unchanged on master `6b9ae028`, and both tests below reproduce
there. I missed #4823 in my first search of the issues; it is cited here and in the model's
`contradicted_by` beside the read loop.

**PR [#4725](https://github.com/BrighterCommand/Brighter/pull/4725)** (open, branch at `908de745`)
adds an optional `MaxAge` per publication (`Publication.cs:115-128` there). The filter is in SQL:
the sweeper's query gets `AND NOT (topic = @t AND timestamp < @cutoff)` for each topic with a
MaxAge (`ExpiredMessageFragment`, `PostgreSqlQueries.cs:41` there). So once the unreadable row
is older than its topic's MaxAge, the sweeper no longer reads it, and the block ends. What it
would change, read and not run:

- **To Keel's verdict.** The expiry is documented, optional and notified, so it is declared as
  an exception (`expiry_before_done`, sourced to the PR) on both properties it touches: LIV-01 and
  INV-03. LIV-01 stays REJECTED on the stopped batch, but the counterexample gains its `until`
  ("… in the real system, only until an excepted behavior ends it: expiry_before_done: … MaxAge
  …"). INV-03 is then what it is without the expiry: UNKNOWN on several senders. Excepted on
  LIV-01 alone, the same behavior would make INV-03 REJECTED, which would count a documented loss
  against one property and not the other. The test
  `a_max_age_would_bound_the_stopped_batch_as_a_documented_loss` keeps both.
- **Why an expiry, and not a row kept as recoverable.** What becomes of an expired message
  depends on the archiver: without one, its row stays in the outbox and the sweeper leaves it
  out; with a provider that stores, it moves to the archive; with `NullOutboxArchiveProvider`,
  "messages just being deleted from the outbox and not stored". In the first two cases a copy
  survives, but nothing in Brighter sends it again. Keel has two ways to say it: a relay that
  gives up (the row stays, counted as recoverable) or an expiry (the row goes). The give-up
  does not fit: Keel's relay gives up after a failed send, inside the pass the bad row stops, so
  it cannot end the block (checked: no `until` appears), while the MaxAge filter acts before the
  read. So the model takes the expiry, the worst of the three ends, and the exception names the
  loss on both properties.
- **Its reach.** Only if the poison row's topic has a MaxAge; the default is no limit. And the
  block is bounded by losing data: every undispatched message of that topic older than MaxAge
  is left out with it.
- **The archiver trips on the same row.** The expiry pass reads the expired rows of a topic
  through the same mapping (`OutboxArchiver.cs:353` there, `SELECT *` through `MapAMessage`), and
  its error is caught per topic (`OutboxArchiver.cs:336-340`). With the poison row expired, that
  topic's expired rows are never archived nor notified; other topics are unaffected.

## The defect: one unreadable row stops the sweeper

**What happens.** The sweeper reads its batch in one query and maps each row inside the read
loop (`RelationDatabaseOutbox.cs:1697-1712`). A row that fails to map fails the whole read. The
error is logged (`OutboxProducerMediator.cs:787-791`), the next sweep reads the same batch, newest
first, and fails again. Nothing sets the row aside. Until someone deletes the row, the sweeper
sends nothing: not the messages whose `ClearOutbox` failed while the broker was down, not those of
a process that died between its commit and its `ClearOutbox`.

`ClearOutbox` itself still works for other messages, since it reads by id (bench: a sixth
message cleared explicitly is delivered). So new traffic flows while the backlog that only the
sweeper can deliver is stuck. `ClearOutbox` of the unreadable message itself throws the same
`JsonException`, since it reads it back by id through the same mapping; so does a
`ClearOutbox` that names it beside an ordinary message, and the ordinary one is then not sent
either (bench `unreadable-header`). This is the same structure as CAP's retry pass
([dotnetcore/CAP#1827](https://github.com/dotnetcore/CAP/issues/1827)).

**How Brighter writes such a row by itself.** The header bag is written as JSON with Brighter's
options (`RelationDatabaseOutbox.cs:1633`) and read back with `DictionaryStringObjectJsonConverter`,
which reads a number that is not an `Int32` with `GetDecimal`
(`Serialization/DictionaryStringObjectJsonConverter.cs:99-103`). A `double` past `decimal`'s range
(about 7.9e28) is written without complaint and cannot be read back. In the bench, a message
mapper sets `header.Bag["score"] = 1e30`; the deposit succeeds, the row holds
`{"score":1E+30}`, and every sweep then fails with
`JsonException: The JSON value could not be converted to …Dictionary[String,Object]`.

The reader also changes types on the way back: every number that is not an `Int32` comes back
as a `decimal`. Bench `header-types` writes an `int`, a `long` (5,000,000,000 and
`long.MaxValue`) and a `double` (1.5); the `int` comes back as `Int32`, the three others as
`Decimal`. A consumer of the header bag that casts to `long` or `double` throws. Past `decimal`'s
range, the read fails, which is the defect.

So there are two defects, and either is enough to be worth reporting:

1. **Brighter writes a header bag it cannot read** (the serializer is not symmetric for numbers;
   below the failure, `long` and `double` come back as `decimal`).
2. **One unreadable row stops the sweeper for every message** (the read is not isolated per row).

**Tests** (`bench/results.txt`):

- `unreadable-header`: 4 ordinary messages, then one whose bag holds 1e30, all deposited and not
  cleared. With the row, after 20 s: 0 of the 4 delivered, 42 errors logged. `ClearOutboxAsync`
  of the scored message throws `JsonException`, alone or with a fifth ordinary message, which is
  then not sent. After deleting the row: 5 of 5 at once.
- `unreadable-row`: the minimal reproduction, by hand. One of 5 rows gets a `MessageType` this
  version does not know (`Enum.Parse` throws). 0 of 4 delivered in 20 s; a sixth message, cleared
  explicitly, is delivered; after deleting the row, the 4 go at once.

Both reproduce on master `6b9ae028`, after #4836, built from source
(`bench/master-results.txt`): same counts, same exception.

**Upstream.** Before this study, nothing in BrighterCommand/Brighter's issues on the read loop or
on the number types; the closest were #4823 (above: the send loop, fixed) and #4151 (closed: the
naming policy changed header-bag *keys* on a round trip). The user has since reported both:
[#4877](https://github.com/BrighterCommand/Brighter/issues/4877) (the header bag does not
round-trip numbers) and [#4878](https://github.com/BrighterCommand/Brighter/issues/4878) (one
unreadable row stops the sweeper). Copies, and a draft review comment for PR #4725, are in
`upstream/`.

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
  10 to 40 s once the broker is back (two full runs).

**Not expressible, and Keel was silent; now UNKNOWN, out of the freeze.**

- *The broker losing what it confirmed.* With the defaults (transient messages, non-durable
  exchange), a RabbitMQ restart loses messages that Brighter already marked dispatched (bench
  `broker-restart`: 3 marked, 0 left; with `PersistMessages` and a durable exchange,
  `broker-restart-durable` keeps all 3). With the frozen vocabulary, `broker_keeps_accepted` only
  reached the consumer side, and this model has no consumer, so no property saw it. It is a
  documented default (`RmqMessagingGatewayConnection.cs:61-64`: "Defaults to false"), not a
  defect. It also caught the bench itself: the first `backlog-after-outage` run counted 250 of
  251, the missing one being the message left in the queue when the broker stopped.
- **Added after the study: INV-14**, `requirements.broker_holds_confirmed`, "a message the
  broker confirmed stays held by the broker until a consumer takes it". It comes from Brighter.
  Keel has no trace of a broker losing a confirmed message, so INV-14 is decided by
  `broker_keeps_accepted` alone: VERIFIED with a source, CONDITIONAL without, UNKNOWN when the
  hypothesis is not asserted or is contradicted. Here the defaults contradict it: UNKNOWN on a
  contradicted premise, with the citation. Keel still finds nothing here by itself; it no longer
  stays silent.

**Only from the bench.** The realistic way to produce the unreadable row (a number in the header
bag) comes from reading the serializer, which Keel does not model. So do the type changes of the
header bag, the silent drop of a duplicate id, the duplicates' rate (every message, with two
sweepers) and the drain time of a backlog.

## Observed along the way

- With the broker down, each commit followed by `ClearOutboxAsync` took about 0.6 to 0.7 s
  (250 in 144 s, then 177 s); CAP's took 80 to 105 s.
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
- On master, only `unreadable-row`, `unreadable-header` and `header-types` were run.
- PR #4725 was read, not run.

## Running it again

From `bench/`, with Docker and the .NET 10 SDK:

```powershell
./run.ps1
```

It starts `keel-br-pg` (PostgreSQL 16, port 55434) and `keel-br-rmq` (RabbitMQ 4, port 55674),
builds the bench against the NuGet packages of Brighter 10.8.2 and runs every test;
`./run.ps1 <test>` runs one. `./run.ps1 <test> <Brighter checkout>` builds it against Brighter
built from that source instead (master needs `Microsoft.Extensions.Hosting` 10.0.16, the
default there). The model is checked by `cargo test --test library_brighter`.

## Re-run with the vocabulary of 2026-12

Everything above is the study as it was done, with the vocabulary frozen. Since then Keel gained
four pieces of vocabulary, each found at least in part on this library
(`docs/superpowers/specs/2026-12-17-vocabulary-gaps-design.md`): a `dispatch` step, the split of
`batch_items_isolated` into `batch_read_isolated` and `batch_process_isolated`, a relay that
`skips_aged`, and `message_ids_unique`. The model is rewritten with them; the verdicts above are
left as they were.

### What changed in the model

- **`brighter.design.json`:** `DB_COMMIT[effect+outbox]` then `DISPATCH(own outbox row)`.
  `ClearOutboxAsync` is no longer part of the relay: it is the handler's dispatch
  (`CommandProcessor.cs:1427-1450`, `OutboxProducerMediator.cs:449-502`: it reads its messages
  by id, outside the sweeper's batch and lock, and a failed send is caught and logged,
  `1584-1589`). The relay is the `TimedOutboxSweeper` alone.
- **`brighter.problem.json`:**
  - `batch_read_isolated` stays contradicted by the read loop (`RelationDatabaseOutbox.cs:1697-1712`),
    the failed sweep that reads the same batch again (`OutboxProducerMediator.cs:787-791`), the
    header-bag reader (`DictionaryStringObjectJsonConverter.cs:99-103`) and the bench tests
    `unreadable-header` and `unreadable-row`. The producer lookup (`OutboxProducerMediator.cs:1321`)
    is taken out of this list: it is part of an item's processing, not of the read.
  - `batch_process_isolated` is contradicted, by that producer lookup
    (`OutboxProducerMediator.cs:1321` at 10.8.2) and by
    [#4823](https://github.com/BrighterCommand/Brighter/issues/4823). The send itself is isolated
    (`1333-1340`, `1584-1589`; bench `poison-other-topic` and `poison-same-topic`), the lookup
    before it is not. #4836 fixed it on master `6b9ae028`; that is named in the note, not cited
    as a source, since the model is pinned to 10.8.2. This contradiction was read in the code
    and reported upstream as #4823; it was not reproduced on the bench, which has no test of a
    message without a producer.
  - `message_ids_unique` is asserted **without a source**. `PostgreSqlQueries.cs:16` (`ON CONFLICT
    ("messageid") DO NOTHING`) and the bench test `duplicate-id` stay under
    `commit_errors_propagate`, their notes now saying that they show what a collision does, not
    that one happens: the id is `request.Id` (`JsonMessageMapper.cs:49-53`), chosen by the
    application (`Event.cs:68`).
  - The `ClearOutboxAsync` citation of `single_instance(outbox_relay)` now says that the overlap
    of the dispatch and the sweeper is a trace of the model (both send the row); several sweepers
    are still not modeled.

### What each piece changes

**First sends are no longer stopped.** Before, the stopped batch held every message, since the
sweeper was the only sender: LIV-01's counterexample was two commits, then the stop. Now the
dispatch sends its own row whatever the batch does, and the stopped batch holds only what the
dispatch did not send. The counterexample is now:

1. `op1: DB_COMMIT commits [A, D, outbox row]`
2. `CRASH: application process (volatile state lost)`, the process dies between its commit and
   its `ClearOutbox`
3. `BATCH: a record that fails at every pass enters the outbox relay's batch; …`

which is the report's own account of the defect ("not those of a process that died between its
commit and its `ClearOutbox`"). A failed dispatch (`DISPATCH fails: broker unavailable`) leads
to the same stop, with the same number of steps; Keel shows the crash. The over-approximation
that the spec names ("a stopped batch also stops first sends in the model") is gone: the
explored graph has, from states where the batch is stopped, a dispatch confirmed by the broker
(`a_stopped_batch_does_not_stop_first_sends`).

**The read and the processing are told apart.** LIV-01 needs both, and the pinned code
contradicts both. The read: LIV-01 is REJECTED on it, as before, with the same citations. The
processing: each send goes through a pipeline that catches its failure, but the producer lookup
runs before it, outside the pipeline (`OutboxProducerMediator.cs:1321`, #4823), so a message whose
topic has no producer throws out of the send loop, and the messages after it in the batch wait at
every sweep. #4836 fixed that on master after 10.8.2. So with the read's citations removed, LIV-01
is still REJECTED, now on the lookup. The plan for this re-run said to assert
`batch_process_isolated`, which was a mistake: the pinned code contradicts it, and a first
version of this re-run asserted it before it was corrected. Property by property, asserted then
contradicted: INV-01, INV-02, INV-05, INV-06, INV-07, INV-08, INV-13 VERIFIED, then VERIFIED;
INV-03 UNKNOWN, then UNKNOWN (it does not need the hypothesis); INV-14 UNKNOWN, then UNKNOWN;
LIV-02 and LIV-05 CONDITIONAL, then CONDITIONAL; LIV-01 REJECTED on the read with
`batch_process_isolated` needed and sourced, then REJECTED on the read with
`batch_process_isolated` needed and contradicted. The state counts are the same.

**The id premise.** `message_ids_unique` is needed by INV-03 and LIV-01: without it, a second
operation whose id collides commits its business write and writes no outbox row (`op2: DB_COMMIT
commits [A, D]; its outbox row has op1's id: the insert does nothing, no row`). That is the bench's
`duplicate-id`. It is named as a premise without a source on both properties. Their verdicts do
not move: INV-03 stays UNKNOWN on `single_instance(outbox_relay)`, LIV-01 stays REJECTED on the
read.

**#4725 as an age-out.** PR #4725 is still open, not merged: what follows models what it would
change, not what Brighter does. Its `MaxAge` is a filter in the sweeper's query
(`ExpiredMessageFragment`, `PostgreSqlQueries.cs:41` at `908de745`, applied by
`OutstandingMessagesAsync`, `RelationDatabaseOutbox.cs:1011-1025` there); `GetAsync`, which
`ClearOutboxAsync` uses, does not apply it, so the dispatch still sends an aged row, as Keel's
`Row::Aged` does. The earlier section had to model it as a deletion. It is now a relay that
`skips_aged`, with the documented behavior `relay_skips_aged` excepted on LIV-01 (sources
`Publication.cs:115-128` and `PostgreSqlQueries.cs:41` at `908de745`):

- LIV-01 stays REJECTED on the stopped batch, and its counterexample's `until` names
  `relay_skips_aged`: the age-out is what ends it in the real system.
- INV-03 is UNKNOWN on several senders, not REJECTED, without an exception: an aged row stays in
  the outbox, recoverable. The age-out loses nothing that INV-03 counts.
- With an archiver that deletes (`NullOutboxArchiveProvider`, an `outbox_cleanup` that does not
  wait for the send, `expiry_before_done` excepted on LIV-01 and INV-03 with
  `OutboxArchiver.cs:430-470` at `908de745`), the cleanup removes an aged row from the outbox
  (checked in the explored graph), LIV-01's `until` names both behaviors, INV-03 stays UNKNOWN,
  and INV-06 is CONDITIONAL on `single_instance(outbox_cleanup)`, as in the earlier variant.
  Excepted on LIV-01 alone, the deletion makes INV-03 REJECTED.

The tests `a_max_age_would_bound_the_stopped_batch_as_a_documented_age_out` and
`a_max_age_with_a_deleting_archiver_removes_the_aged_row` replace the one the earlier section
names (`a_max_age_would_bound_the_stopped_batch_as_a_documented_loss`).

### The new verdict

`keel verify --problem brighter.problem.json --protocol-file brighter.design.json`: **REJECTED**,
the same verdict per property.

| Property | With the frozen vocabulary (above) | Same model, Keel of 2026-12 before the rewrite | Rewritten model |
|---|---|---|---|
| INV-01, INV-02, INV-07, INV-08, INV-13 | VERIFIED | VERIFIED | VERIFIED |
| INV-05, INV-06 | VERIFIED | VERIFIED | VERIFIED |
| INV-03 | UNKNOWN, contradicted premise | UNKNOWN, contradicted premise; `message_ids_unique` needed, no source | UNKNOWN, contradicted premise; `message_ids_unique` needed, no source |
| LIV-01 | REJECTED on `batch_items_isolated` | REJECTED on `batch_read_isolated`; `batch_process_isolated` and `message_ids_unique` needed, no source | REJECTED on `batch_read_isolated`; `batch_process_isolated` needed, contradicted; `message_ids_unique` needed, no source |
| LIV-02, LIV-05 | CONDITIONAL on `fair_progress` | same | same |
| INV-14 | UNKNOWN, contradicted premise | same | same |

The ablation, every hypothesis asserted, then one withdrawn at a time (the hypotheses that are
`-` everywhere are left out: `commit_replay_is_noop`, `commit_outcome_known`,
`consumer_redelivers_failures`, `single_instance(consumer)`):

| | commit_errors_propagate | message_ids_unique | relay_marks_only_sent_rows | workers_keep_no_volatile_state | batch_read_isolated | batch_process_isolated | fair_progress | single_instance(outbox_relay) | broker_keeps_accepted |
|---|---|---|---|---|---|---|---|---|---|
| INV-03 | needed | needed | needed | unmodeled | - | - | - | unmodeled | - |
| INV-05 | needed | - | - | - | - | - | - | - | - |
| INV-06 | needed | - | - | unmodeled | - | - | - | - | - |
| INV-14 | - | - | - | - | - | - | - | - | unmodeled |
| LIV-01 | needed | needed | needed | unmodeled | **needed** | **needed** | unmodeled | unmodeled | - |
| LIV-02 | needed | - | - | unmodeled | - | - | unmodeled | - | - |
| LIV-05 | - | - | - | unmodeled | - | - | unmodeled | - | - |

States, every hypothesis asserted / every hypothesis withdrawn (information) / ablation runs:

| Model | Baseline | Worst case | Runs |
|---|---|---|---|
| With the frozen vocabulary (above) | 674 | 19,744 | 27 |
| Same model, Keel of 2026-12 before the rewrite | 674 | 71,552 | 42 |
| Rewritten model | 4,032 | 350,144 | 42 |
| #4725 variant (`skips_aged`, `relay_skips_aged` on LIV-01) | 13,104 | 850,144, budget reached | 42 |
| #4725 variant with the deleting archiver | 40,166 | 1,500,000, budget reached | 43 |

The withdrawn runs that decide the verdict are all complete (the largest, without
`commit_errors_propagate` and `batch_process_isolated`, is 64,230 states). The worst case of the two
variants reaches its budget; it is shown for information and decides nothing.

After the branch's final review, a collision records which operation's row took the id, and a
dispatch whose row was dropped reads by id and sends that operation's message (as `GetAsync`
does, `PostgreSqlQueries.cs:26`: no filter on the dispatched state). The verdicts and every
premise above are unchanged; the runs without `message_ids_unique` grow (the worst case of the
rewritten model is now 356,108 states), and no deciding run is larger than the one above.

Since the engine `model/4` (2026-12-24), a response can also be lost when a write was swallowed or an
id collided: the worst case has 483,060 states. The verdicts, the premises and the largest deciding
run are unchanged.

### Limits of the re-run

- The dispatch is the handler's last step, before it answers, as the bench calls
  `ClearOutboxAsync` right after its commit. An application that clears later, or not at all,
  leaves more to the sweeper.
- The `ClearOutbox` of an unreadable message fails the same way as the sweep (bench
  `unreadable-header`); the model leaves that case to the read hypothesis, since the record that
  fails is not one of the modeled operations.
- For a message with no producer, `ClearOutboxAsync` re-throws to the caller
  (`CommandProcessor.cs:1441-1444`), while Keel's dispatch answers success whatever its send does.
- PR #4725 was read, not run, as before.

`cargo test --release --test library_brighter` checks all of it.
