# What to search for

Names differ from one codebase to the next: search for these, then read the code around
each hit. A hit is a lead, not evidence; the evidence is the lines you read.

## Contents

- [Commit point](#commit-point)
- [Sends on the request path](#sends-on-the-request-path)
- [Partners called over HTTP](#partners-called-over-http)
- [Outbox tables and relays](#outbox-tables-and-relays)
- [Change data capture](#change-data-capture)
- [Consumers and deduplication](#consumers-and-deduplication)
- [Retries](#retries)
- [Order](#order)

## Commit point

| Stack | Search for |
|---|---|
| .NET | `BeginTransaction`, `TransactionScope`, `IDbContextTransaction`, `SaveChanges` (one call is one transaction), Dapper `IDbTransaction` |
| Java, Kotlin | `@Transactional`, `TransactionTemplate`, `getTransaction().begin`, `jdbcTemplate` |
| Node, TypeScript | `knex.transaction`, `prisma.$transaction`, `sequelize.transaction`, `startTransaction` |
| Python | `transaction.atomic`, `session.begin`, `session.commit`, `conn.commit` |
| Go | `BeginTx`, `tx.Commit`, `db.Transaction` |
| SQL | `BEGIN`, `COMMIT`, stored procedures called by the handler |

Read what the transaction writes, and whether a unique index, a version column or a
conditional update enforces the rule inside it (`check: true`). A read before the
transaction that decides whether to write is a `read_check`; a lookup that only finds a
retried request's earlier record decides how to write, and is not one.

A catch-all inside the transaction that returns normally (a command handler that catches
every exception and returns false, say) commits what was written before the exception
(`swallows_errors: true`): note what each handler writes before the code that can throw.

## Sends on the request path

- Brokers: Kafka `send` or `Produce`, RabbitMQ `BasicPublish` or `convertAndSend`, Azure
  Service Bus `SendMessage`, Amazon SNS `publish`, SQS `sendMessage`, EventBridge
  `PutEvents`, NATS `Publish`, Redis `XADD` or `PUBLISH`, MassTransit or NServiceBus
  `Publish` and `Send` (check whether their outbox is enabled).
- Partners: HTTP clients (`HttpClient`, `fetch`, `axios`, `requests`, `RestTemplate`,
  `WebClient`), webhooks, SFTP uploads, writes to shared folders.
- In-process notifications (MediatR, Spring application events) are not sends: follow
  them to their handlers.
- Whether a send waits for the broker's confirmation (RabbitMQ publisher confirms, Kafka
  `acks`): without it, a message the broker drops counts as sent (`unconfirmed: true` on
  an `outbox_relay`).

## Partners called over HTTP

When a handler or a job calls a partner's API, the response is the acknowledgement. Read:
- whether a success status proves the effect: a partner may answer success without
  applying, and incident notes in comments are evidence of it;
- the client's timeout, and whether one is set at all: a request whose caller stopped
  waiting may still be applied;
- what identity each call carries (an operation id, a business key, nothing), and what the
  caller keeps of the response (an identity the partner assigns), and when it records it;
- whether the partner's code is in the repository: then read how it handles a repeat,
  instead of assuming.

## Outbox tables and relays

- Tables or entities named like `outbox`, `outbox_messages`, `integration_events`,
  `pending_*`, `message_queue`; columns like `sent_at`, `processed_at`, `published`,
  `status`, `attempts`. A business table whose rows wait in a status such as `Pending` or
  `Planned` for a job to process them plays the same part.
- Libraries with an outbox: MassTransit, NServiceBus, CAP, Wolverine, Debezium's outbox
  event router, Spring Modulith's event publication registry, Eventuate Tram.
- Schedulers that run relays: recurring jobs of a job library, Quartz, `BackgroundService`
  or `IHostedService` loops, Spring `@Scheduled`, cron entries, Celery beat, Sidekiq,
  Kubernetes `CronJob`, systemd timers.

For each relay, read: which rows it selects and in what order; when it marks a row sent
(after the send succeeds, or before), and whether the send and the mark are separate
steps; what it does when a send fails, and whether it gives up (a row marked failed and
never selected again: `gives_up: true`), on which errors, and what else it does then
(undo the partners' effects, release what the request reserved); whether one failing row
stops the whole pass, and what else the same job runs before it; whether it checks the
decision again before sending; whether each attempt reuses the row's identity; whether
two instances can run at once, and whether they claim a row with a lock or a conditional
update. For each purge job, read its `WHERE` clause.

A handler that publishes its own outbox rows right after the commit is not a relay: look
for a job that reads the rows it left unpublished.

Jobs registered by configuration (a recurring-job list, a cron table) run only if the
configuration says so: whether and how often they run is a question.

## Change data capture

Debezium connector configurations, SQL Server `sp_cdc_enable_table`, PostgreSQL
replication slots and publications, MySQL binlog readers, DynamoDB Streams, MongoDB change
streams. The retention setting bounds the history.

## Consumers and deduplication

- Handlers: `IConsumer<T>`, `IHandleMessages<T>`, `@KafkaListener`, `@RabbitListener`,
  `poll` loops, serverless triggers, jobs that pick up files.
- Deduplication: tables like `processed_messages`, `inbox`, `idempotency_keys`; a unique
  index on a message id; `INSERT ... ON CONFLICT DO NOTHING`; cache checks such as Redis
  `SETNX`; a lookup by a business key that returns or updates the existing record. It is
  atomic only if the record, or the lookup, commits in the same transaction as the
  effect; a lookup outside it, or guarded by an in-process lock only, is not.
- Acknowledgement: automatic before processing, or manual after the commit
  (`enable.auto.commit`, `autoAck`, where `BasicAck` or `commitSync` is called), and
  whether a delivery whose handler failed is acknowledged anyway (after a catch-all, or
  in a `finally`: `acks_failures: true`).
- File pickups: whether the consumer removes or moves a file once loaded, and whether
  before or after its own commit; a file left in place can be read again.

## Retries

- Clients: Polly, Resilience4j, Spring Retry, tenacity, `axios-retry`, hand-written
  loops. Note whether a retry reuses the operation id (an idempotency key).
- Brokers: maximum delivery count, redelivery delay, dead-letter queues.

## Order

Partition or message keys (Kafka key, Service Bus `SessionId`, SQS FIFO
`MessageGroupId`), a single active relay, sequence or version numbers checked by the
consumer.
