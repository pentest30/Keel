**Category:** Q&A

**Title:** Bus outbox: should one message the broker never accepts stop the delivery of every later outbox?

---

Hi! I have a question about how the EF Core bus outbox handles a message that can never be
delivered, and how far the delivery order is meant to reach.

**Setup:** MassTransit 8.5.13 (also `develop` at the time of writing, `42e28676`), EF Core bus
outbox with `UsePostgres()`, RabbitMQ 4 transport. All default options, except `QueryDelay` set
to 1 s for the test.

## What I observed

**1. A message the broker always refuses.** A message whose serialized size is above RabbitMQ 4's
default `max_message_size` (16 MiB):

```csharp
// One scope, one SaveChanges: one outbox
db.Orders.Add(new Order { Id = id });
var endpoint = await sendEndpointProvider.GetSendEndpoint(new Uri("exchange:big"));
await endpoint.Send(new Placed(id, new string('x', 17 * 1024 * 1024)));
await db.SaveChangesAsync();

// Then three more outboxes, one message each, to another destination ("exchange:next")
```

Every attempt fails, as expected:

```
AlreadyClosedException: Already closed: The AMQP operation was interrupted: AMQP close-reason,
initiated by Peer, code=406, text='PRECONDITION_FAILED - message size 17826798 is larger than
configured max size 16777216', classId=60, methodId=40
```

What surprised me: for as long as that outbox exists, **none of the three later outboxes is
delivered**, even though they go to a different exchange. After 30 s, 0 of 3 had been delivered.
Deleting the oversized outbox by hand (`OutboxMessage` and `OutboxState` rows) lets the other
three go out within 1 s.

**2. A queue that temporarily refuses publishes.** Same shape, with a queue declared with
`x-max-length: 1` and `x-overflow: reject-publish`, already full. The publish is nacked (good:
the message stays in the outbox, the nack is not taken for a success). But an outbox to another
queue, committed just after, waits until the full queue has room. Once it does, both are
delivered within a few seconds.

## What I read in the code

- Each pass locks the oldest outbox:
  `SELECT *, xmin FROM "OutboxState" ORDER BY "Created" LIMIT 1 FOR UPDATE SKIP LOCKED`
  (`PostgresLockStatementFormatter.cs:29`; SQL Server and MySQL use the same order).
- A send fault ends the delivery of that outbox (`BusOutboxDeliveryService.cs:296-302`), a pass
  that delivered nothing ends (lines 171-186), and after `QueryDelay` the next pass locks the
  same oldest outbox again.
- No retry count is kept and nothing sets a message aside, so a message that can never be
  delivered stays at the head until someone deletes it.
- When the loop runs several requests (`RequestRateAlgorithm`, after #5114), other outboxes can
  still go out in parallel. Once it falls back to one request, which it does when a request
  delivers fewer than 10 messages, every pass starts from the failing outbox again. My tests ran
  at low load, so with one request.

I saw that #5768 led to the back-off in `Should_not_spin_when_send_repeatedly_fails`, which
avoids spinning. My question is about what happens to the other outboxes meanwhile.

## What the documentation says about order

From the transactional outbox page ("Bus Outbox Behavior"):

> The delivery service uses the _OutboxState_ table to ensure that messages are delivered to the
> broker in the order they were published/sent. The _OutboxState_ table is also used to lock
> messages so that multiple instances of the delivery service can coexist without conflict.

The way I read it, the order is per outbox: `LastSequenceNumber` is kept per `OutboxState`, and
several instances, or several requests in one instance, already deliver different outboxes side by
side. If that is right, stopping at a failed message makes sense within its own outbox, but
nothing in the documented order seems to require that unrelated outboxes wait behind it.

## Questions

1. Is the delivery order meant to cover only the messages of one outbox (one `SaveChanges`), or
   all outboxes of a service?
2. Is it intended that one undeliverable outbox stops the delivery of every later outbox, to every
   destination, until it is deleted?
3. Is a cap on delivery attempts, or a way to set an undeliverable message aside (a dead letter,
   a fault event, a status on the row), being considered for the bus outbox?
4. In the meantime, what do you recommend in production: monitoring for repeated send faults and
   deleting the row by hand, or something else?

Thanks for MassTransit, and for any pointers.
