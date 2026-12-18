<!-- Draft review comment for https://github.com/BrighterCommand/Brighter/pull/4725, not published.
     Checked on 2026-12-17: the PR is open, head 908de745; Brighter master is 6b9ae028. Check both
     again just before posting, and drop or adjust what the PR has changed since. -->

Two points about expired messages when the outbox holds a row it cannot read, at
[`908de745`](https://github.com/BrighterCommand/Brighter/tree/908de745902ea678cae1d2200740906717e4bf8d).

The context is #4878: on master, one row that fails to map makes the sweeper's whole read fail, and the
sweeper dispatches nothing while that row is in its batch. Such a row can come from a header bag that
cannot be read back (#4877), or from a `MessageType` the running version does not know.

### 1. `MaxAge` would end that block only for a topic with a max age, and by expiring its messages

The exclusion is in SQL: `ExcludingExpired` adds
[`ExpiredMessageFragment`](https://github.com/BrighterCommand/Brighter/blob/908de745902ea678cae1d2200740906717e4bf8d/src/Paramore.Brighter.Outbox.PostgreSql/PostgreSqlQueries.cs#L41)
to the sweep's query
([OutboxProducerMediator.cs#L775](https://github.com/BrighterCommand/Brighter/blob/908de745902ea678cae1d2200740906717e4bf8d/src/Paramore.Brighter/OutboxProducerMediator.cs#L775)).
So once the unreadable row is older than its topic's `MaxAge`, the sweep stops reading it, and the other
messages go out again. Three limits:

- It only applies if the unreadable row's topic has a `MaxAge`. With the default (no limit), the sweep stays
  stuck.
- Until the row expires, the sweep is stuck for every topic, not only that one.
- The block ends because the topic's undispatched messages older than `MaxAge` are left out too, so they
  expire instead of being sent.

### 2. The expired pass then fails on the same row, on every run

The expired pass reads through the same mapping as the sweep:

- `ArchiveExpiredOfTopic` calls `OutstandingMessages(..., args: OnlyExpiredArgs(topic))`
  ([OutboxArchiver.cs#L353](https://github.com/BrighterCommand/Brighter/blob/908de745902ea678cae1d2200740906717e4bf8d/src/Paramore.Brighter/OutboxArchiver.cs#L353);
  the async version is at
  [#L437-L440](https://github.com/BrighterCommand/Brighter/blob/908de745902ea678cae1d2200740906717e4bf8d/src/Paramore.Brighter/OutboxArchiver.cs#L437-L440)).
- On PostgreSQL that query is `PagedExpiredCommand`, `SELECT * ... ORDER BY "timestamp" ASC LIMIT @Take`
  ([PostgreSqlQueries.cs#L13](https://github.com/BrighterCommand/Brighter/blob/908de745902ea678cae1d2200740906717e4bf8d/src/Paramore.Brighter.Outbox.PostgreSql/PostgreSqlQueries.cs#L13)).
- Every row of the page is mapped inside the read loop, with no catch per row
  ([RelationDatabaseOutbox.cs#L1797](https://github.com/BrighterCommand/Brighter/blob/908de745902ea678cae1d2200740906717e4bf8d/src/Paramore.Brighter/RelationDatabaseOutbox.cs#L1797)
  and [#L1812](https://github.com/BrighterCommand/Brighter/blob/908de745902ea678cae1d2200740906717e4bf8d/src/Paramore.Brighter/RelationDatabaseOutbox.cs#L1812)).

The read fails before the per-message handling added in this review, so it lands in the per-topic catch, and
`failure?.Throw()` ends the run
([OutboxArchiver.cs#L325-L343](https://github.com/BrighterCommand/Brighter/blob/908de745902ea678cae1d2200740906717e4bf8d/src/Paramore.Brighter/OutboxArchiver.cs#L325-L343);
async at [#L409-L427](https://github.com/BrighterCommand/Brighter/blob/908de745902ea678cae1d2200740906717e4bf8d/src/Paramore.Brighter/OutboxArchiver.cs#L409-L427)).

The pass reads oldest first and archives nothing from that topic, so the unreadable row stays in the topic's
first page. Once it has expired:

- no expired message of that topic is ever archived, and `Expired` is never raised for them;
- every archiver run ends with the same exception. The other topics and the dispatched pass still run, thanks
  to the per-topic and per-pass `try`.

This is the case discussed above, "enough permanently failing messages to fill a page", but with a single
row, because the failure is in the read rather than in the archive provider.

I read this at `908de745` and did not run it. The read failure itself is reproduced on master in #4878. Making
the mapping per row in the read, as #4878 suggests for the sweep, would cover this pass too. Short of that,
the expired pass could treat a page it cannot read the way it now treats a message the provider rejects: log
it with the topic and carry on.
