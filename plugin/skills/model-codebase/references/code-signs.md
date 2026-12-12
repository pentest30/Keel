# What to search for

Names differ from one codebase to the next: search for these, then read the code around
each hit. A hit is a lead, not evidence; the evidence is the lines you read.

## Contents

- [Commit point](#commit-point)
- [Sends on the request path](#sends-on-the-request-path)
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
transaction that decides whether to write is a `read_check`.

## Sends on the request path

- Brokers: Kafka `send` or `Produce`, RabbitMQ `BasicPublish` or `convertAndSend`, Azure
  Service Bus `SendMessage`, Amazon SNS `publish`, SQS `sendMessage`, EventBridge
  `PutEvents`, NATS `Publish`, Redis `XADD` or `PUBLISH`, MassTransit or NServiceBus
  `Publish` and `Send` (check whether their outbox is enabled).
- Partners: HTTP clients (`HttpClient`, `fetch`, `axios`, `requests`, `RestTemplate`,
  `WebClient`), webhooks, SFTP uploads, writes to shared folders.
- In-process notifications (MediatR, Spring application events) are not sends: follow
  them to their handlers.

## Outbox tables and relays

- Tables or entities named like `outbox`, `outbox_messages`, `integration_events`,
  `pending_*`, `message_queue`; columns like `sent_at`, `processed_at`, `published`,
  `status`, `attempts`.
- Libraries with an outbox: MassTransit, NServiceBus, CAP, Wolverine, Debezium's outbox
  event router, Spring Modulith's event publication registry, Eventuate Tram.
- Schedulers that run relays: recurring jobs of a job library, Quartz, `BackgroundService`
  or `IHostedService` loops, Spring `@Scheduled`, cron entries, Celery beat, Sidekiq,
  Kubernetes `CronJob`, systemd timers.

For each relay, read: which rows it selects and in what order; when it marks a row sent
(after the send is acknowledged, or before); what it does when a send fails; whether each
attempt reuses the row's identity; whether two instances can run at once. For each purge
job, read its `WHERE` clause.

## Change data capture

Debezium connector configurations, SQL Server `sp_cdc_enable_table`, PostgreSQL
replication slots and publications, MySQL binlog readers, DynamoDB Streams, MongoDB change
streams. The retention setting bounds the history.

## Consumers and deduplication

- Handlers: `IConsumer<T>`, `IHandleMessages<T>`, `@KafkaListener`, `@RabbitListener`,
  `poll` loops, serverless triggers, jobs that pick up files.
- Deduplication: tables like `processed_messages`, `inbox`, `idempotency_keys`; a unique
  index on a message id; `INSERT ... ON CONFLICT DO NOTHING`; cache checks such as Redis
  `SETNX`. It is atomic only if the record commits in the same transaction as the effect.
- Acknowledgement: automatic before processing, or manual after the commit
  (`enable.auto.commit`, `autoAck`, where `BasicAck` or `commitSync` is called).

## Retries

- Clients: Polly, Resilience4j, Spring Retry, tenacity, `axios-retry`, hand-written
  loops. Note whether a retry reuses the operation id (an idempotency key).
- Brokers: maximum delivery count, redelivery delay, dead-letter queues.

## Order

Partition or message keys (Kafka key, Service Bus `SessionId`, SQS FIFO
`MessageGroupId`), a single active relay, sequence or version numbers checked by the
consumer.
