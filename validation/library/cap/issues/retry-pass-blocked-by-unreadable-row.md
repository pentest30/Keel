# [Bug] One unreadable row in cap.published stops the retry of every message

## Summary

One row of `cap.published` whose `Content` the serializer cannot read stops the retry of every published message, for as long as that row stays.

## Steps to Reproduce

PostgreSQL and RabbitMQ, with the configuration below. The shortened intervals only make the
test fast; with the defaults the same happens, one pass a minute.

1. Start a CAP host, publish one message and let it succeed. Copy its `Content`, which is a
   valid content.
2. Insert two rows waiting for a retry, one readable and one not:

   ```sql
   INSERT INTO cap.published ("Id","Version","Name","Content","Retries","Added","ExpiresAt","StatusName")
   VALUES (9001, 'v1', '<topic>', '<the valid content>',       1, TIMESTAMP '2000-01-01', TIMESTAMP '2100-01-01', 'Failed'),
          (9002, 'v1', '<topic>', '{"Headers":{"cap-msg-id":', 1, TIMESTAMP '2000-01-01', TIMESTAMP '2100-01-01', 'Failed');
   ```

3. Wait 15 seconds, about 15 retry passes.
4. Delete row 9002.

## Expected Behavior

The unreadable row is set aside: it is logged with its `Id`, marked so that it is not fetched
again (for example `Failed` with `Retries = FailedRetryCount`, its `Content` kept for
inspection), and the pass goes on with the other rows. Row 9001 is retried and published.

## Actual Behavior

During the 15 seconds, row 9001 is never sent and its `Retries` stays at 1. Each pass logs the
warning below. After row 9002 is deleted, row 9001 is published within a second.

While the unreadable row stays, no message waiting for a retry is sent again: neither those
whose first send failed, nor those whose process stopped between the commit and the send.
`FailedThresholdCallback` never fires, because no retry happens. First sends are not affected,
so the application looks healthy.

## Log Output

warn: DotNetCore.CAP.Processor.MessageNeedToRetryProcessor[1]
      Get messages from storage failed. Retrying...
      System.Text.Json.JsonException: Expected depth to be zero at the end of the JSON payload. There is an open JSON object or array that should be closed. Path: $.Headers.cap-msg-id | LineNumber: 0 | BytePositionInLine: 25.

## CAP Configuration

services.AddCap(x =>
{
    x.UsePostgreSql("<connection string>");
    x.UseRabbitMQ(o =>
    {
        o.HostName = "localhost";
        o.ExchangeName = "<exchange>";
        o.ConnectionFactoryOptions = f =>
        {
            f.RequestedConnectionTimeout = TimeSpan.FromSeconds(3);
            f.HandshakeContinuationTimeout = TimeSpan.FromSeconds(3);
            f.ContinuationTimeout = TimeSpan.FromSeconds(3);
        };
    });
    x.FailedRetryInterval = 1;           // default 60
    x.FallbackWindowLookbackSeconds = 2; // default 240
    x.CollectorCleaningInterval = 1;     // default 300
});

## Transport Used

RabbitMQ

## Storage Provider

PostgreSQL

## Environment

Windows 11 / .NET 10 / CAP 10.1.0 (NuGet), and master at 601a52ac251dc971391b0c0da68b5897226563a5 built from source; PostgreSQL 16, RabbitMQ 4

## Additional Context

### A realistic scenario

A rolling rollback across a change of `ISerializer`, the documented extension point
(`docs/content/user-guide/en/cap/serialization.md`):

1. Version 2 of an application registers a custom `ISerializer` that stores the content
   compressed (gzip, then base64).
2. During a rolling rollback to version 1, both versions run. The broker is briefly
   unavailable, and each version leaves one message `Failed`, waiting for a retry.
3. Version 2 stops. Version 1 uses CAP's default `JsonUtf8Serializer`, which cannot read
   version 2's row (`JsonException: 'H' is an invalid start of a value`).
4. The broker is back, but version 1's own message is never retried. When version 2's row is
   deleted, version 1's message is published within a second.

Reproduced on 10.1.0 and on `master` (601a52ac).

### Where it happens

The retry pass reads up to 200 rows in one query and deserializes each one inside the read
loop. One exception ends the whole read:

- `src/DotNetCore.CAP.PostgreSql/IDataStorage.PostgreSql.cs:348-382`, `GetMessagesOfNeedRetryAsync`:
  `Origin = _serializer.Deserialize(reader.GetString(1))!,` at line 372, inside the loop at
  lines 367-376.
- `src/DotNetCore.CAP/Processor/IProcessor.NeedRetry.cs:110-122`, `GetSafelyAsync`: catches the
  exception, logs the warning and returns an empty list, so the pass retries nothing. The next
  pass reads the same rows and fails the same way.

The other storages have the same structure (read in the code, not run):

- MySQL: `src/DotNetCore.CAP.MySql/IDataStorage.MySql.cs:347-381`, Deserialize at line 371.
- SQL Server: `src/DotNetCore.CAP.SqlServer/IDataStorage.SqlServer.cs:342-376`, Deserialize at
  line 367.
- MongoDB: `src/DotNetCore.CAP.MongoDB/IDataStorage.MongoDB.cs:256-275`. The query completes,
  then `Select(...).ToList()` deserializes each document (line 271); one exception fails the
  whole list.

Messages waiting on the consumer side are affected the same way (read in the code, not run).
`GetReceivedMessagesOfNeedRetry` calls the same `GetMessagesOfNeedRetryAsync` in PostgreSQL,
MySQL and SQL Server, and has its own copy of the loop in MongoDB
(`IDataStorage.MongoDB.cs:277-296`, Deserialize at line 292). `IProcessor.NeedRetry.cs:97`
reads it through the same `GetSafelyAsync`.

### Possible fix

Catch the deserialization error per row, inside the read loop. For PostgreSQL,
`IDataStorage.PostgreSql.cs:366-376` would become:

```csharp
var messages = new List<MediumMessage>();
var unreadable = new List<(string Id, Exception Error)>();
while (await reader.ReadAsync().ConfigureAwait(false))
{
    var dbId = reader.GetInt64(0).ToString();
    Message origin;
    try
    {
        origin = _serializer.Deserialize(reader.GetString(1))!;
    }
    catch (Exception ex)
    {
        unreadable.Add((dbId, ex)); // logged, then set aside, after the read
        continue;
    }

    messages.Add(new MediumMessage
    {
        DbId = dbId,
        Origin = origin,
        Retries = reader.GetInt32(2),
        Added = reader.GetDateTime(3)
    });
}
```

After the read, each unreadable row is logged with its `Id` and the exception, and set aside
with an `UPDATE` on its `Id` that leaves `Content` as it is. Two details:

- The storage has no logger today; it would need one injected, or it would return the
  unreadable ids to the retry processor to log.
- `ChangeMessageStateAsync` cannot be reused to set the row aside: it rewrites `Content` from
  `message.Origin` (`IDataStorage.PostgreSql.cs:309-318`).

The same change applies to the MySQL, SQL Server and MongoDB storages.

I can open a PR with this change if that helps.
