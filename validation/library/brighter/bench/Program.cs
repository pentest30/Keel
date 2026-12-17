// Fault-injection bench for Brighter 10.8.2's transactional outbox (PostgreSQL outbox, RabbitMQ
// async transport, TimedOutboxSweeper). Each test answers a premise of Keel's model of that path
// (../brighter.design.json, ../brighter.problem.json); ../REPORT.md gives the results.
//
// Needs PostgreSQL on localhost:55434 (password "bench") and RabbitMQ 4 on localhost:55674, in the
// containers keel-br-pg and keel-br-rmq (run.ps1 starts them). Tests that stop the broker use the
// docker CLI (the DOCKER environment variable, else "docker").
//
// Brighter's code is not modified, and its options are the defaults but two: the sweeper's
// TimerInterval 1 s and MinimumMessageAge 1 s (defaults 5 s and 5 s), so that a test takes
// seconds. Faults are injected from outside: a process killed after its commit, a second process
// sweeping the same outbox, docker stop/start of the broker, a message larger than RabbitMQ's
// max_message_size, and a row of the outbox that this version cannot read.

using System.Collections.Concurrent;
using System.Data.Common;
using System.Diagnostics;
using BenchMessages;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Hosting;
using Microsoft.Extensions.Logging;
using Npgsql;
using Paramore.Brighter;
using Paramore.Brighter.Extensions.DependencyInjection;
using Paramore.Brighter.MessagingGateway.RMQ.Async;
using Paramore.Brighter.Outbox.Hosting;
using Paramore.Brighter.Outbox.PostgreSql;
using Paramore.Brighter.PostgreSql;
using RabbitMQ.Client;

var mode = args.Length > 0 ? args[0] : "all";
switch (mode)
{
    case "child-commit-kill":
        await B.ChildCommitKill(args[1], int.Parse(args[2]));
        return 0;
    case "child-sweep":
        await B.ChildSweep(args[1], int.Parse(args[2]));
        return 0;
}

await B.WaitReady();
var brighter = typeof(IAmACommandProcessor).Assembly;
B.Out.WriteLine("Brighter under test: "
    + (System.Reflection.CustomAttributeExtensions.GetCustomAttribute<System.Reflection.AssemblyInformationalVersionAttribute>(brighter)?.InformationalVersion ?? "?"));
var selected = mode == "all" ? B.Tests : B.Tests.Where(t => t.Name == mode).ToArray();
if (selected.Length == 0)
{
    Console.Error.WriteLine($"unknown test '{mode}'; tests: {string.Join(", ", B.Tests.Select(t => t.Name))}");
    return 2;
}

var results = new List<(string Name, string Result)>();
foreach (var (name, run) in selected)
{
    B.Out.WriteLine($"== {name}");
    string result;
    try { result = await run().WaitAsync(TimeSpan.FromMinutes(10)); }
    catch (Exception e)
    {
        result = $"ERROR {e.GetType().Name}: {e.Message}";
        await B.EnsureBrokerUp();
    }
    B.Out.WriteLine($"[{name}] RESULT: {result}");
    results.Add((name, result));
}
B.Out.WriteLine("== summary");
foreach (var (name, result) in results) B.Out.WriteLine($"{name,-24} {result}");
return results.Any(r => r.Result.StartsWith("ERROR") || r.Result.StartsWith("UNEXPECTED")) ? 1 : 0;

namespace BenchMessages
{
    public class Placed : Event
    {
        public Placed() : base(Id.Random()) { }
        public int Line { get; set; }
        public string Payload { get; set; } = "";
    }

    public class Poison : Event
    {
        public Poison() : base(Id.Random()) { }
        public string Payload { get; set; } = "";
    }

    // An event whose mapper puts a number in the message's header bag, as an application does to
    // pass a value to its consumers without opening the body.
    public class Scored : Event
    {
        public Scored() : base(Id.Random()) { }
        public double Score { get; set; }
    }

    // An event whose mapper copies its tags into the header bag, to see what type each comes back as.
    public class Tagged : Event
    {
        public Tagged() : base(Id.Random()) { }
        public Dictionary<string, object> Tags { get; set; } = new();
    }

    public class TaggedMapper : IAmAMessageMapperAsync<Tagged>
    {
        public IRequestContext? Context { get; set; }

        public Task<Message> MapToMessageAsync(Tagged request, Publication publication, CancellationToken cancellationToken = default)
        {
            var header = new MessageHeader(request.Id, publication.Topic!, MessageType.MT_EVENT);
            foreach (var (k, v) in request.Tags) header.Bag[k] = v;
            return Task.FromResult(new Message(header, new MessageBody("{}")));
        }

        public Task<Tagged> MapToRequestAsync(Message message, CancellationToken cancellationToken = default) =>
            throw new NotSupportedException();
    }

    public class ScoredMapper : IAmAMessageMapperAsync<Scored>
    {
        public IRequestContext? Context { get; set; }

        public Task<Message> MapToMessageAsync(Scored request, Publication publication, CancellationToken cancellationToken = default)
        {
            var header = new MessageHeader(request.Id, publication.Topic!, MessageType.MT_EVENT);
            header.Bag["score"] = request.Score;
            var body = new MessageBody(System.Text.Json.JsonSerializer.Serialize(request));
            return Task.FromResult(new Message(header, body));
        }

        public Task<Scored> MapToRequestAsync(Message message, CancellationToken cancellationToken = default) =>
            throw new NotSupportedException();
    }
}

static class B
{
    public static readonly TextWriter Out = new StreamWriter(Console.OpenStandardOutput()) { AutoFlush = true };

    const int PgPort = 55434;
    const int RmqPort = 55674;
    const string RmqContainer = "keel-br-rmq";
    static string ExchangeName(bool durable) => durable ? "keel.brighter.durable" : "keel.brighter";
    static readonly string Amqp = $"amqp://guest:guest@localhost:{RmqPort}";

    public static readonly (string Name, Func<Task<string>> Run)[] Tests =
    {
        ("kill-after-commit", KillAfterCommit),
        ("poison-other-topic", () => PoisonSend(sameTopic: false)),
        ("poison-same-topic", () => PoisonSend(sameTopic: true)),
        ("unreadable-row", UnreadableRow),
        ("unreadable-header", UnreadableHeader),
        ("header-types", HeaderTypes),
        ("duplicate-id", DuplicateId),
        ("two-sweepers", TwoSweepers),
        ("backlog-after-outage", BacklogAfterOutage),
        ("broker-restart", () => BrokerRestart(durable: false)),
        ("broker-restart-durable", () => BrokerRestart(durable: true)),
    };

    // ---- tests ---------------------------------------------------------------------------

    // Premise workers_keep_no_volatile_state, and the path itself. A child process commits 5
    // messages and is killed right after the commit, before ClearOutbox. A process with the
    // sweeper must deliver all 5: nothing of the send was kept in the killed process.
    static async Task<string> KillAfterCommit()
    {
        const string db = "kill_after_commit";
        await Reset(db);
        await DeclareQueue("q.kill", "placed");
        var code = await RunChild("child-commit-kill", db, "5");
        var pending = await Scalar<long>(db, "SELECT count(*) FROM outbox WHERE dispatched IS NULL");
        Out.WriteLine($"child exit code {code}; undispatched after the kill: {pending}");
        using var h = BuildHost(db, sweeper: true);
        await h.StartAsync();
        var ok = await WaitFor(TimeSpan.FromSeconds(30), async () => await Count("q.kill") >= 5);
        var ids = await Drain("q.kill");
        var left = await Scalar<long>(db, "SELECT count(*) FROM outbox WHERE dispatched IS NULL");
        await h.StopAsync();
        Out.WriteLine($"after the sweeper: {ids.Count} delivered, {ids.Distinct().Count()} distinct, {left} undispatched");
        return ok && ids.Distinct().Count() == 5 && left == 0
            ? "CONFIRMED: the sweeper delivered the 5 messages of the killed process."
            : $"UNEXPECTED: {ids.Distinct().Count()} of 5 delivered, {left} undispatched.";
    }

    public static async Task ChildCommitKill(string db, int n)
    {
        using var h = BuildHost(db, sweeper: false);
        await h.StartAsync();
        await Commit(h, Enumerable.Range(1, n).Select(i => (IRequest)new Placed { Line = i }).ToArray(), clear: false);
        Process.GetCurrentProcess().Kill();
    }

    // Premise batch_items_isolated, on the send. 4 ordinary messages are committed, then one
    // message larger than RabbitMQ's max_message_size (16 MiB by default); nothing is cleared
    // explicitly, so the sweeper reads them in one batch, newest first: the oversized one is sent
    // first. Brighter catches a failed send and goes on with the batch (OutboxProducerMediator.cs:
    // 1314-1366, 1584-1589): the 4 must be delivered.
    static async Task<string> PoisonSend(bool sameTopic)
    {
        var db = sameTopic ? "poison_same" : "poison_other";
        var queue = sameTopic ? "q.poison.same" : "q.poison.other";
        await Reset(db);
        await DeclareQueue(queue, "placed");
        var big = new string('x', 17 * 1024 * 1024);
        using (var w = BuildHost(db, sweeper: false))
        {
            await w.StartAsync();
            IRequest poison = sameTopic ? new Placed { Line = 0, Payload = big } : new Poison { Payload = big };
            await Commit(w, Enumerable.Range(1, 4).Select(i => (IRequest)new Placed { Line = i }).ToArray(), clear: false);
            await Task.Delay(50);
            await Commit(w, [poison], clear: false);
            await w.StopAsync();
        }
        using var h = BuildHost(db, sweeper: true);
        await h.StartAsync();
        var ok = await WaitFor(TimeSpan.FromSeconds(30), async () => await Count(queue) >= 4);
        await Task.Delay(2000);
        var delivered = (await Drain(queue)).Distinct().Count();
        var left = await Scalar<long>(db, "SELECT count(*) FROM outbox WHERE dispatched IS NULL");
        await h.StopAsync();
        Out.WriteLine($"delivered {delivered} of the 4 ordinary messages; undispatched rows: {left}; errors logged: {Log.Errors.Count}");
        Out.WriteLine($"first error: {Log.First()}");
        return ok && delivered == 4 && left == 1
            ? $"CONFIRMED: the oversized message fails{(sameTopic ? " on the same topic" : "")}, the 4 others are delivered; it stays undispatched."
            : $"UNEXPECTED: {delivered} of 4 delivered, {left} undispatched.";
    }

    // Premise batch_items_isolated, on the read: the minimal reproduction, by hand. 5 messages are
    // committed and not cleared; one row's MessageType is changed in SQL to a value this version
    // does not know. The sweeper reads its batch in one query and maps every row in the read loop
    // (RelationDatabaseOutbox.cs:1697-1712): if one row fails to map, the batch fails.
    static async Task<string> UnreadableRow()
    {
        const string db = "unreadable_row";
        await Reset(db);
        await DeclareQueue("q.unreadable", "placed");
        Id[] ids;
        using (var w = BuildHost(db, sweeper: false))
        {
            await w.StartAsync();
            ids = await Commit(w, Enumerable.Range(1, 5).Select(i => (IRequest)new Placed { Line = i }).ToArray(), clear: false);
            await w.StopAsync();
        }
        await Sql(db, $"UPDATE outbox SET messagetype = 'MT_FUTURE' WHERE messageid = '{ids[0].Value}'");
        using var h = BuildHost(db, sweeper: true);
        await h.StartAsync();
        await WaitFor(TimeSpan.FromSeconds(20), async () => await Count("q.unreadable") >= 4);
        var during = await Count("q.unreadable");
        var errors = Log.Errors.Count;
        Out.WriteLine($"with the unreadable row, after 20 s: {during} of the 4 readable messages delivered; errors logged: {errors}");
        Out.WriteLine($"first error: {Log.First()}");

        // A message cleared explicitly is read by its id, so the unreadable row does not stop it.
        await Commit(h, [new Placed { Line = 6 }], clear: true);
        var explicitOk = await WaitFor(TimeSpan.FromSeconds(10), async () => await Count("q.unreadable") >= during + 1);
        Out.WriteLine($"a sixth message, cleared explicitly: {(explicitOk ? "delivered" : "not delivered")}");

        await Sql(db, $"DELETE FROM outbox WHERE messageid = '{ids[0].Value}'");
        var after = await WaitFor(TimeSpan.FromSeconds(20), async () => await Count("q.unreadable") >= during + 1 + 4);
        var total = (await Drain("q.unreadable")).Distinct().Count();
        await h.StopAsync();
        Out.WriteLine($"after deleting the row: {total} distinct delivered in all");
        if (during == 0 && explicitOk && after)
            return "DEFECT REPRODUCED: one unreadable row stops the sweeper for every message; deleting it releases the 4 others at once.";
        if (during >= 4)
            return "CONFIRMED: the sweeper delivers the readable messages past the unreadable row.";
        return $"UNEXPECTED: {during} delivered with the row, explicit {explicitOk}, after deleting {after}.";
    }

    // The same, written by Brighter alone. A mapper puts a double into the header bag
    // (header.Bag["score"] = 1e30). Brighter writes the bag as JSON (RelationDatabaseOutbox.cs:1633)
    // and reads it back with DictionaryStringObjectJsonConverter, which reads a number that is not
    // an Int32 with GetDecimal (DictionaryStringObjectJsonConverter.cs): 1e30 is past decimal's
    // range. 4 ordinary messages, then the scored one, are committed and not cleared.
    static async Task<string> UnreadableHeader()
    {
        const string db = "unreadable_header";
        await Reset(db);
        await DeclareQueue("q.header", "placed");

        // Brighter's own JSON options, both ways.
        var bag = new Dictionary<string, object> { ["score"] = 1e30 };
        var json = System.Text.Json.JsonSerializer.Serialize(bag, Paramore.Brighter.JsonConverters.JsonSerialisationOptions.Options);
        string roundTrip;
        try
        {
            System.Text.Json.JsonSerializer.Deserialize<Dictionary<string, object>>(json, Paramore.Brighter.JsonConverters.JsonSerialisationOptions.Options);
            roundTrip = "reads back";
        }
        catch (Exception e) { roundTrip = $"{e.GetType().Name}: {e.Message.Split('\n')[0]}"; }
        Out.WriteLine($"Brighter's options write the bag as {json}; reading it back: {roundTrip}");

        Id scored;
        using (var w = BuildHost(db, sweeper: false))
        {
            await w.StartAsync();
            await Commit(w, Enumerable.Range(1, 4).Select(i => (IRequest)new Placed { Line = i }).ToArray(), clear: false);
            await Task.Delay(50);
            scored = (await Commit(w, [new Scored { Score = 1e30 }], clear: false))[0];
            await w.StopAsync();
        }
        var stored = await Scalar<string>(db, $"SELECT headerbag FROM outbox WHERE messageid = '{scored.Value}'");
        Out.WriteLine($"the deposit succeeded; the row's header bag: {stored}");
        // Past MinimumMessageAge (1 s), so that the first sweep already reads every row.
        await Task.Delay(2000);
        using var h = BuildHost(db, sweeper: true);
        await h.StartAsync();
        await WaitFor(TimeSpan.FromSeconds(20), async () => await Count("q.header") >= 4);
        var during = await Count("q.header");
        Out.WriteLine($"with the scored row, after 20 s: {during} of the 4 ordinary messages delivered; errors logged: {Log.Errors.Count}");
        Out.WriteLine($"first error: {Log.First()}");

        // ClearOutboxAsync reads the messages it is given by id, through the same read loop.
        var alone = await TryClear(h, [scored]);
        var fresh = (await Commit(h, [new Placed { Line = 5 }], clear: false))[0];
        var together = await TryClear(h, [scored, fresh]);
        await Task.Delay(3000);
        var freshSent = await Scalar<long>(db, $"SELECT count(*) FROM outbox WHERE messageid = '{fresh.Value}' AND dispatched IS NOT NULL") == 1;
        Out.WriteLine($"ClearOutboxAsync of the scored message alone: {alone}");
        Out.WriteLine($"ClearOutboxAsync of the scored message with a fifth ordinary one: {together}; the fifth {(freshSent ? "is" : "is not")} dispatched");

        await Sql(db, $"DELETE FROM outbox WHERE messageid = '{scored.Value}'");
        var after = await WaitFor(TimeSpan.FromSeconds(20), async () => await Count("q.header") >= 5);
        var total = (await Drain("q.header")).Distinct().Count();
        await h.StopAsync();
        Out.WriteLine($"after deleting the row: {total} of 5 delivered");
        if (during == 0 && after && total == 5 && !freshSent)
            return "DEFECT REPRODUCED: a message whose header bag holds 1e30 is written, then stops the sweeper for every message, and an explicit ClearOutbox that includes it, until its row is deleted.";
        return $"UNEXPECTED: {during} delivered with the row, fifth dispatched {freshSent}, {total} after deleting it.";
    }

    static async Task<string> TryClear(IHost h, Id[] ids)
    {
        using var scope = h.Services.CreateScope();
        var cp = scope.ServiceProvider.GetRequiredService<IAmACommandProcessor>();
        try
        {
            await cp.ClearOutboxAsync(ids);
            return "returned without an exception";
        }
        catch (Exception e)
        {
            return $"threw {e.GetType().Name}: {e.Message.Split('\n')[0]}";
        }
    }

    // What type each number in the header bag comes back as. A message whose bag holds an int, a
    // long and a double is deposited, then read back through the outbox (GetAsync by id).
    static async Task<string> HeaderTypes()
    {
        const string db = "header_types";
        await Reset(db);
        var tags = new Dictionary<string, object>
        {
            ["int"] = 7,
            ["long"] = 5_000_000_000L,
            ["double"] = 1.5,
            ["big_long"] = long.MaxValue,
        };
        Id id;
        using (var w = BuildHost(db, sweeper: false))
        {
            await w.StartAsync();
            id = (await Commit(w, [new Tagged { Tags = tags }], clear: false))[0];
            await w.StopAsync();
        }
        var stored = await Scalar<string>(db, $"SELECT headerbag FROM outbox WHERE messageid = '{id.Value}'");
        Out.WriteLine($"written: {stored}");
        var outbox = new PostgreSqlOutbox(new RelationalDatabaseConfiguration(Cs(db), db, "outbox"));
        var read = await outbox.GetAsync(id, new RequestContext());
        var changed = new List<string>();
        foreach (var (k, v) in tags)
        {
            var back = read.Header.Bag.TryGetValue(k, out var x) ? x : null;
            Out.WriteLine($"  {k,-9} {v.GetType().Name,-7} {v,-20} -> {back?.GetType().Name ?? "missing",-7} {back}");
            if (back?.GetType() != v.GetType()) changed.Add($"{k}: {v.GetType().Name} -> {back?.GetType().Name}");
        }
        return changed.Count == 0
            ? "CONFIRMED: every number comes back with its type."
            : $"OBSERVED: the type changes on the way back ({string.Join("; ", changed)}).";
    }

    // Premise outside Keel's vocabulary: message ids are unique per message. On PostgreSQL the
    // insert ends with ON CONFLICT ("messageid") DO NOTHING (PostgreSqlQueries.cs:16). A message is
    // committed; a second one, with the same id, is committed in another transaction.
    static async Task<string> DuplicateId()
    {
        const string db = "duplicate_id";
        await Reset(db);
        var first = new Placed { Line = 1, Payload = "first" };
        var second = new Placed { Line = 2, Payload = "second" };
        second.Id = first.Id;
        string outcome;
        using (var w = BuildHost(db, sweeper: false))
        {
            await w.StartAsync();
            await Commit(w, [first], clear: false);
            try { await Commit(w, [second], clear: false); outcome = "the second commit succeeded"; }
            catch (Exception e) { outcome = $"the second commit threw {e.GetType().Name}"; }
            await w.StopAsync();
        }
        var orders = await Scalar<long>(db, "SELECT count(*) FROM orders");
        var rows = await Scalar<long>(db, "SELECT count(*) FROM outbox");
        var body = await Scalar<string>(db, "SELECT body FROM outbox");
        Out.WriteLine($"{outcome}; business rows: {orders}; outbox rows: {rows}; the row's body: {body}");
        return outcome == "the second commit succeeded" && orders == 2 && rows == 1 && body.Contains("first")
            ? "CONFIRMED: the second message, with the same id, is dropped without an error; its business write commits."
            : $"UNEXPECTED: {outcome}, {orders} business rows, {rows} outbox rows.";
    }

    // Premise single_instance(outbox_relay). With the default IDistributedLock (InMemoryLock,
    // ServiceCollectionExtensions.cs:538-542) the lock is per process. 40 messages are committed
    // and not cleared; two processes then sweep the same outbox for 15 s.
    static async Task<string> TwoSweepers()
    {
        const string db = "two_sweepers";
        await Reset(db);
        await DeclareQueue("q.two", "placed");
        using (var w = BuildHost(db, sweeper: false))
        {
            await w.StartAsync();
            for (var i = 0; i < 40; i++) await Commit(w, [new Placed { Line = i }], clear: false);
            await w.StopAsync();
        }
        var a = RunChild("child-sweep", db, "15");
        var b = RunChild("child-sweep", db, "15");
        await Task.WhenAll(a, b);
        var ids = await Drain("q.two");
        var left = await Scalar<long>(db, "SELECT count(*) FROM outbox WHERE dispatched IS NULL");
        var dup = ids.Count - ids.Distinct().Count();
        Out.WriteLine($"{ids.Count} delivered, {ids.Distinct().Count()} distinct, {dup} sent twice; {left} undispatched");
        return ids.Distinct().Count() == 40 && left == 0
            ? $"CONFIRMED: two sweepers run at once; nothing lost, {dup} of 40 messages sent twice."
            : $"UNEXPECTED: {ids.Distinct().Count()} of 40 delivered, {left} undispatched.";
    }

    public static async Task ChildSweep(string db, int seconds)
    {
        using var h = BuildHost(db, sweeper: true);
        await h.StartAsync();
        await Task.Delay(TimeSpan.FromSeconds(seconds));
        await h.StopAsync();
    }

    // Premise fair_progress. The broker is stopped; 250 messages are committed and cleared
    // explicitly, which fails; the broker comes back. The sweeper reads the newest 100 first
    // (PostgreSqlQueries.cs:8) and skips a tripped topic for a while (OutboxCircuitBreakerOptions):
    // every message must still get out. The exchange is durable here, so that the queue's binding
    // survives the restart; broker-restart is the test of the default exchange.
    static async Task<string> BacklogAfterOutage()
    {
        const string db = "backlog";
        await Reset(db);
        await DeclareQueue("q.backlog", "placed", durableExchange: true);
        using var h = BuildHost(db, sweeper: true, durableExchange: true);
        await h.StartAsync();
        await Commit(h, [new Placed { Line = 0 }], clear: true);
        await WaitFor(TimeSpan.FromSeconds(10), async () => await Count("q.backlog") >= 1);
        // Drained before the stop: the messages are transient by default, so one left in the
        // queue would be lost by the restart (broker-restart), which is not what this test is about.
        var first = (await Drain("q.backlog")).Count;
        await Docker("stop", RmqContainer);
        var sw = Stopwatch.StartNew();
        for (var i = 1; i <= 250; i++) await Commit(h, [new Placed { Line = i }], clear: true);
        Out.WriteLine($"250 commits with the broker down in {sw.Elapsed.TotalSeconds:F1} s");
        await BrokerUp();
        sw.Restart();
        var ok = await WaitFor(TimeSpan.FromMinutes(6), async () => await Count("q.backlog") >= 250);
        var took = sw.Elapsed.TotalSeconds;
        var ids = await Drain("q.backlog");
        var left = await Scalar<long>(db, "SELECT count(*) FROM outbox WHERE dispatched IS NULL");
        await h.StopAsync();
        Out.WriteLine($"before the stop: {first} delivered; after: {ids.Distinct().Count()} of the 250 delivered {took:F0} s after the broker came back; {left} undispatched");
        return ok && first == 1 && ids.Distinct().Count() == 250 && left == 0
            ? $"CONFIRMED: the backlog of 250 drains, in {took:F0} s."
            : $"UNEXPECTED: {first} before, {ids.Distinct().Count()} of 250 after, {left} undispatched.";
    }

    // Outside Keel's vocabulary: the broker keeping what it confirmed. By default the exchange is
    // not durable and messages are not persistent (RmqMessagingGatewayConnection.cs:61-64, 176-180).
    // 3 messages are delivered to a durable queue and marked dispatched; RabbitMQ restarts.
    static async Task<string> BrokerRestart(bool durable)
    {
        var db = durable ? "restart_durable" : "restart_default";
        var queue = durable ? "q.restart.durable" : "q.restart";
        await Reset(db);
        await DeclareQueue(queue, "placed", durableExchange: durable);
        using var h = BuildHost(db, sweeper: false, persist: durable, durableExchange: durable);
        await h.StartAsync();
        await Commit(h, Enumerable.Range(1, 3).Select(i => (IRequest)new Placed { Line = i }).ToArray(), clear: true);
        await WaitFor(TimeSpan.FromSeconds(10), async () => await Count(queue) >= 3);
        await Task.Delay(1000);
        var before = await Count(queue);
        var dispatched = await Scalar<long>(db, "SELECT count(*) FROM outbox WHERE dispatched IS NOT NULL");
        await h.StopAsync();
        await Docker("stop", RmqContainer);
        await BrokerUp();
        var after = await Count(queue);
        Out.WriteLine($"before the restart: {before} in the queue, {dispatched} marked dispatched; after: {after} in the queue");
        if (durable)
            return after == 3
                ? "CONFIRMED: with PersistMessages and a durable exchange, the 3 messages survive the restart."
                : $"UNEXPECTED: {after} of 3 left after the restart.";
        return after == 0 && dispatched == 3
            ? "DOCUMENTED DEFAULT: the 3 messages, marked dispatched, are gone after the restart (transient by default)."
            : $"UNEXPECTED: {after} left, {dispatched} dispatched.";
    }

    // ---- Brighter --------------------------------------------------------------------------

    static IHost BuildHost(string db, bool sweeper, bool persist = false, bool durableExchange = false)
    {
        var dbConfig = new RelationalDatabaseConfiguration(Cs(db), db, "outbox");
        var rmq = new RmqMessagingGatewayConnection
        {
            AmpqUri = new AmqpUriSpecification(new Uri(Amqp)),
            Exchange = new Exchange(ExchangeName(durableExchange), durable: durableExchange),
            PersistMessages = persist,
        };
        var registry = new RmqProducerRegistryFactory(rmq, new RmqPublication[]
        {
            new RmqPublication<Placed> { Topic = new RoutingKey("placed"), MakeChannels = OnMissingChannel.Create },
            new RmqPublication<Poison> { Topic = new RoutingKey("poison"), MakeChannels = OnMissingChannel.Create },
            new RmqPublication<Scored> { Topic = new RoutingKey("scored"), MakeChannels = OnMissingChannel.Create },
            new RmqPublication<Tagged> { Topic = new RoutingKey("tagged"), MakeChannels = OnMissingChannel.Create },
        }).Create();

        var b = Host.CreateApplicationBuilder();
        // Brighter keeps the logger factory in a static field (ApplicationLogging.LoggerFactory),
        // set by the first host that builds a command processor. The bench builds several hosts
        // in one process, so they share one factory, given as an instance so that disposing a
        // host does not dispose it.
        b.Logging.ClearProviders();
        b.Services.AddSingleton<ILoggerFactory>(Log.Factory);
        b.Services.AddSingleton<IAmARelationalDatabaseConfiguration>(dbConfig);
        var brighter = b.Services
            .AddBrighter()
            .AddProducers(c =>
            {
                c.ProducerRegistry = registry;
                c.Outbox = new PostgreSqlOutbox(dbConfig);
                c.ConnectionProvider = typeof(PostgreSqlConnectionProvider);
                c.TransactionProvider = typeof(PostgreSqlTransactionProvider);
            })
            .AutoFromAssemblies();
        if (sweeper)
            brighter.UseOutboxSweeper(o =>
            {
                o.TimerInterval = 1;
                o.MinimumMessageAge = TimeSpan.FromSeconds(1);
            });
        return b.Build();
    }

    // One business row and the messages, in one transaction of the caller; then ClearOutbox if asked.
    static async Task<Id[]> Commit(IHost h, IRequest[] requests, bool clear)
    {
        using var scope = h.Services.CreateScope();
        var tp = scope.ServiceProvider.GetRequiredService<IAmATransactionConnectionProvider>();
        var cp = scope.ServiceProvider.GetRequiredService<IAmACommandProcessor>();
        var box = (IAmABoxTransactionProvider<DbTransaction>)tp;
        var ids = new List<Id>();
        try
        {
            var connection = await tp.GetConnectionAsync(CancellationToken.None);
            var transaction = await tp.GetTransactionAsync(CancellationToken.None);
            await using (var cmd = connection.CreateCommand())
            {
                cmd.Transaction = transaction;
                cmd.CommandText = $"INSERT INTO orders (id) VALUES ('{Guid.NewGuid()}')";
                await cmd.ExecuteNonQueryAsync();
            }
            foreach (var r in requests)
            {
                ids.Add(r switch
                {
                    Placed p => await cp.DepositPostAsync<Placed, DbTransaction>(p, box),
                    Poison p => await cp.DepositPostAsync<Poison, DbTransaction>(p, box),
                    Scored p => await cp.DepositPostAsync<Scored, DbTransaction>(p, box),
                    Tagged p => await cp.DepositPostAsync<Tagged, DbTransaction>(p, box),
                    _ => throw new InvalidOperationException(),
                });
            }
            await tp.CommitAsync(CancellationToken.None);
        }
        catch
        {
            await tp.RollbackAsync(CancellationToken.None);
            throw;
        }
        finally
        {
            tp.Close();
        }
        if (clear) await cp.ClearOutboxAsync(ids);
        return ids.ToArray();
    }

    // ---- database ----------------------------------------------------------------------------

    static string Cs(string db) => $"Host=localhost;Port={PgPort};Username=postgres;Password=bench;Database={db};Pooling=false";

    static async Task Reset(string db)
    {
        await using (var c = new NpgsqlConnection(Cs("postgres")))
        {
            await c.OpenAsync();
            await using var drop = new NpgsqlCommand($"DROP DATABASE IF EXISTS {db} WITH (FORCE)", c);
            await drop.ExecuteNonQueryAsync();
            await using var create = new NpgsqlCommand($"CREATE DATABASE {db}", c);
            await create.ExecuteNonQueryAsync();
        }
        await Sql(db, "CREATE TABLE orders (id text PRIMARY KEY)");
        await Sql(db, PostgreSqlOutboxBuilder.GetDDL("outbox"));
        Log.Errors.Clear();
    }

    static async Task Sql(string db, string sql)
    {
        await using var c = new NpgsqlConnection(Cs(db));
        await c.OpenAsync();
        await using var cmd = new NpgsqlCommand(sql, c);
        await cmd.ExecuteNonQueryAsync();
    }

    static async Task<T> Scalar<T>(string db, string sql)
    {
        await using var c = new NpgsqlConnection(Cs(db));
        await c.OpenAsync();
        await using var cmd = new NpgsqlCommand(sql, c);
        return (T)(await cmd.ExecuteScalarAsync())!;
    }

    // ---- broker ------------------------------------------------------------------------------

    static async Task<IConnection> Rmq() => await new ConnectionFactory { Uri = new Uri(Amqp) }.CreateConnectionAsync();

    static async Task DeclareQueue(string queue, string routingKey, bool durableExchange = false)
    {
        await using var c = await Rmq();
        await using var ch = await c.CreateChannelAsync();
        await ch.ExchangeDeclareAsync(ExchangeName(durableExchange), ExchangeType.Direct, durable: durableExchange);
        await ch.QueueDeclareAsync(queue, durable: true, exclusive: false, autoDelete: false);
        await ch.QueuePurgeAsync(queue);
        await ch.QueueBindAsync(queue, ExchangeName(durableExchange), routingKey);
    }

    static async Task<uint> Count(string queue)
    {
        try
        {
            await using var c = await Rmq();
            await using var ch = await c.CreateChannelAsync();
            return await ch.MessageCountAsync(queue);
        }
        catch (Exception) { return 0; }
    }

    static async Task<List<string>> Drain(string queue)
    {
        var ids = new List<string>();
        await using var c = await Rmq();
        await using var ch = await c.CreateChannelAsync();
        while (await ch.BasicGetAsync(queue, autoAck: true) is { } m)
            ids.Add(m.BasicProperties.MessageId ?? "");
        return ids;
    }

    static async Task Docker(params string[] args)
    {
        var psi = new ProcessStartInfo(Environment.GetEnvironmentVariable("DOCKER") ?? "docker")
        {
            RedirectStandardOutput = true,
            RedirectStandardError = true,
        };
        foreach (var a in args) psi.ArgumentList.Add(a);
        using var p = Process.Start(psi)!;
        await p.WaitForExitAsync();
    }

    public static async Task EnsureBrokerUp()
    {
        if (!await RmqReady()) await BrokerUp();
    }

    static async Task BrokerUp()
    {
        await Docker("start", RmqContainer);
        await WaitFor(TimeSpan.FromSeconds(60), RmqReady);
    }

    static async Task<bool> RmqReady()
    {
        try { await using var c = await Rmq(); return true; }
        catch (Exception) { return false; }
    }

    static async Task<bool> PgReady()
    {
        try { await using var c = new NpgsqlConnection(Cs("postgres")); await c.OpenAsync(); return true; }
        catch (Exception) { return false; }
    }

    public static async Task WaitReady()
    {
        if (!await WaitFor(TimeSpan.FromSeconds(90), async () => await PgReady() && await RmqReady()))
            throw new InvalidOperationException("PostgreSQL or RabbitMQ is not up");
    }

    static async Task<bool> WaitFor(TimeSpan max, Func<Task<bool>> condition)
    {
        var sw = Stopwatch.StartNew();
        while (sw.Elapsed < max)
        {
            if (await condition()) return true;
            await Task.Delay(250);
        }
        return await condition();
    }

    static async Task<int> RunChild(params string[] args)
    {
        var psi = new ProcessStartInfo(Environment.ProcessPath!) { RedirectStandardOutput = true, RedirectStandardError = true };
        psi.ArgumentList.Add(typeof(B).Assembly.Location);
        foreach (var a in args) psi.ArgumentList.Add(a);
        if (Path.GetFileNameWithoutExtension(Environment.ProcessPath!) != "dotnet")
        {
            psi = new ProcessStartInfo(Environment.ProcessPath!) { RedirectStandardOutput = true, RedirectStandardError = true };
            foreach (var a in args) psi.ArgumentList.Add(a);
        }
        using var p = Process.Start(psi)!;
        await p.WaitForExitAsync();
        return p.ExitCode;
    }
}

// Keeps the warnings and errors Brighter logs, to quote the first one.
static class Log
{
    public static readonly ConcurrentQueue<string> Errors = new();
    public static readonly ILoggerProvider Provider = new P();
    public static readonly ILoggerFactory Factory = LoggerFactory.Create(b => b.AddProvider(Provider));

    public static string First() => Errors.TryPeek(out var e) ? e : "(none)";

    sealed class P : ILoggerProvider
    {
        public ILogger CreateLogger(string category) => new L(category);
        public void Dispose() { }
    }

    sealed class L(string category) : ILogger
    {
        public IDisposable? BeginScope<TState>(TState state) where TState : notnull => null;
        public bool IsEnabled(LogLevel level) => level >= LogLevel.Error;
        public void Log<TState>(LogLevel level, EventId id, TState state, Exception? e, Func<TState, Exception?, string> format)
        {
            if (level < LogLevel.Error) return;
            var text = $"{category.Split('.').Last()}: {format(state, e)}";
            if (e is not null) text += $" | {e.GetType().Name}: {e.Message.Split('\n')[0]}";
            Errors.Enqueue(text);
        }
    }
}
