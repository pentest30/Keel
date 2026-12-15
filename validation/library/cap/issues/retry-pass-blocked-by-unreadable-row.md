<!-- DRAFT, not published. To be reviewed before anything is posted on dotnetcore/CAP. -->

# [Bug] One row the serializer cannot read stops every publish retry

## Version

- CAP 10.1.0 (NuGet), and `master` at 601a52ac251dc971391b0c0da68b5897226563a5 built from source
- DotNetCore.CAP.PostgreSql 10.1.0, DotNetCore.CAP.RabbitMQ 10.1.0
- PostgreSQL 16, RabbitMQ 4, .NET 10

## Description

The retry processor reads the messages waiting for a retry in one query (up to 200 rows), and
deserializes each row's `Content` inside the read loop:

- `src/DotNetCore.CAP.PostgreSql/IDataStorage.PostgreSql.cs:348-376`:
  `Origin = _serializer.Deserialize(reader.GetString(1))!,`
- `src/DotNetCore.CAP/Processor/IProcessor.NeedRetry.cs:110-121`: `GetSafelyAsync` catches
  the exception, logs `Get messages from storage failed. Retrying...` and returns an empty list.

If one of the fetched rows does not deserialize, the whole read fails and the pass retries
nothing. The next pass reads the same rows and fails the same way. For as long as that row
stays in `cap.published` with `Retries < FailedRetryCount`, no published message is retried.
That includes messages whose first send failed (broker outage), and messages whose process
stopped between the commit and the send.

`FailedThresholdCallback` never fires, because no retry happens. First sends are not affected,
so the application looks healthy; the only signal is the warning at every pass.

## A realistic way to get such a row

A rollback across a change of `ISerializer`, the documented extension point
(`docs/content/user-guide/en/cap/serialization.md`):

1. Version 2 of an application registers a custom `ISerializer` whose `Serialize(Message)`
   stores the content compressed (gzip, then base64).
2. During a rolling rollback to version 1, both versions run. The broker is briefly unavailable,
   and each version leaves one message `Failed`, waiting for a retry.
3. Version 2 stops. Version 1 uses CAP's default `JsonUtf8Serializer`, which cannot read
   version 2's row (`JsonException: 'H' is an invalid start of a value`).
4. The broker is back, but version 1's own message is never retried. When version 2's row is
   deleted, version 1's message is published within a second.

Other triggers that leave unreadable content include a row truncated or edited by hand, and a
serializer configuration that changed between deployments.

## Minimal reproduction

Use PostgreSQL and RabbitMQ with short timings: `FailedRetryInterval = 1` and
`FallbackWindowLookbackSeconds = 2`. The timings only make the test fast; the defaults behave
the same, one pass a minute.

1. Start a CAP host, publish one message and let it succeed. Copy its `Content` (a valid
   content).
2. Insert two rows that wait for a retry:

   ```sql
   INSERT INTO cap.published ("Id","Version","Name","Content","Retries","Added","ExpiresAt","StatusName")
   VALUES (9001, 'v1', '<topic>', '<the valid content>',            1, TIMESTAMP '2000-01-01', TIMESTAMP '2100-01-01', 'Failed'),
          (9002, 'v1', '<topic>', '{"Headers":{"cap-msg-id":',      1, TIMESTAMP '2000-01-01', TIMESTAMP '2100-01-01', 'Failed');
   ```

3. Wait 15 seconds (about 15 retry passes).
4. Delete row 9002.

## Expected

Row 9001 is retried and published. Row 9002, which cannot be read, is skipped and reported, or
marked so that it is not fetched again (for example `Failed` with `Retries = FailedRetryCount`).
Either way, it does not prevent the others from being retried.

## Observed

During the 15 seconds:
- row 9001 is never sent and its `Retries` stays at 1;
- the warning `Get messages from storage failed. Retrying... [JsonException: Expected depth to
  be zero at the end of the JSON payload…]` is logged at every pass.

After row 9002 is deleted, row 9001 is published within a second.

## Notes

- The same read loop exists in the MySQL, SQL Server and MongoDB storages
  (`IDataStorage.MySql.cs:371`, `IDataStorage.SqlServer.cs:367`, `IDataStorage.MongoDB.cs:352`),
  and `GetReceivedMessagesOfNeedRetry` shares it for consumed messages. Only the PostgreSQL
  publish path was tested.
- A possible fix: deserialize each row in its own `try`. A row that fails is logged and
  excluded (or marked as permanently failed), and the other rows are returned.
