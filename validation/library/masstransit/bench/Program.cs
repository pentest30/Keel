// Fault-injection bench for MassTransit v8.5.13's bus outbox (EF Core with PostgreSQL, RabbitMQ
// transport). Each test answers a premise of Keel's model of that path
// (../masstransit.design.json, ../masstransit.problem.json); ../REPORT.md gives the results.
//
// Needs PostgreSQL on localhost:55433 (password "bench") and RabbitMQ 4 on localhost:55673, in the
// containers keel-mt-pg and keel-mt-rmq (run.ps1 starts them). broker-outage stops and starts
// keel-mt-rmq with the docker CLI (the DOCKER environment variable, else "docker").
//
// MassTransit's code is not modified, and its options are the defaults but one: QueryDelay 1 s
// (default 5 s), so that a test takes seconds. Faults are injected from outside: a process killed
// by a send observer in the middle of a delivery, a second delivery service, docker stop/start of
// the broker, a message larger than RabbitMQ's max_message_size, a full queue that refuses
// publishes (x-overflow: reject-publish).

using System.Collections.Concurrent;
using System.Diagnostics;
using System.Text.Json;
using BenchMessages;
using MassTransit;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Hosting;
using Microsoft.Extensions.Logging;
using Npgsql;
using RabbitMQ.Client;

var mode = args.Length > 0 ? args[0] : "all";
if (mode == "child-kill")
{
    await B.ChildKill(args[1], args[2], int.Parse(args[3]));
    return 0;
}

await B.WaitReady();
var mt = typeof(IBus).Assembly;
B.Out.WriteLine($"MassTransit under test: "
    + (System.Reflection.CustomAttributeExtensions.GetCustomAttribute<System.Reflection.AssemblyInformationalVersionAttribute>(mt)?.InformationalVersion ?? "?"));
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
foreach (var (name, result) in results) B.Out.WriteLine($"{name,-20} {result}");
return results.Any(r => r.Result.StartsWith("ERROR") || r.Result.StartsWith("UNEXPECTED")) ? 1 : 0;

namespace BenchMessages
{
    public record Placed(string OrderId, int Line, string Payload);

    public class Order
    {
        public string Id { get; set; } = "";
    }

    public class BenchDb(DbContextOptions<BenchDb> options) : DbContext(options)
    {
        public DbSet<Order> Orders => Set<Order>();

        protected override void OnModelCreating(ModelBuilder b)
        {
            b.Entity<Order>().HasKey(x => x.Id);
            b.AddInboxStateEntity();
            b.AddOutboxMessageEntity();
            b.AddOutboxStateEntity();
        }
    }
}

static class B
{
    public static readonly TextWriter Out = new StreamWriter(Console.OpenStandardOutput()) { AutoFlush = true };

    const int PgPort = 55433;
    const int RmqPort = 55673;
    const string RmqContainer = "keel-mt-rmq";

    public static readonly (string Name, Func<Task<string>> Run)[] Tests =
    {
        ("kill-mid-delivery", KillMidDelivery),
        ("two-instances", TwoInstances),
        ("broker-outage", BrokerOutage),
        ("oversized-message", OversizedMessage),
        ("full-queue", FullQueue),
    };

    // ---- tests ---------------------------------------------------------------------------

    // Premise workers_keep_no_volatile_state. One outbox of 5 messages is committed with the
    // delivery service off. A child process then delivers it and is killed right after the
    // broker confirmed the 3rd message, before the delivery transaction commits. A delivery
    // service started afterwards must deliver all 5: the progress was only in that transaction.
    static async Task<string> KillMidDelivery()
    {
        const string db = "mt_kill", dest = "mt-kill";
        await Reset(db);
        await DeclareQueue(dest);
        using (var publisher = Host(db, deliver: false, new Recorder()))
        {
            await publisher.StartAsync();
            await Commit(publisher, dest, 5);
            await publisher.StopAsync();
        }

        var child = Process.Start(new ProcessStartInfo("dotnet")
        {
            ArgumentList = { typeof(B).Assembly.Location, "child-kill", db, dest, "3" },
            RedirectStandardOutput = true,
            RedirectStandardError = true,
        })!;
        _ = child.StandardOutput.ReadToEndAsync();
        _ = child.StandardError.ReadToEndAsync();
        if (!child.WaitForExit(TimeSpan.FromSeconds(90)))
        {
            child.Kill();
            return "ERROR the child was not killed by its send observer within 90 s";
        }
        var afterKill = await Count(dest);
        var leftAfterKill = await Outstanding(db);

        var rec = new Recorder();
        using (var deliverer = Host(db, deliver: true, rec))
        {
            await deliverer.StartAsync();
            var done = await WaitFor(TimeSpan.FromSeconds(60), async () => await Outstanding(db) == 0);
            await deliverer.StopAsync();
            if (!done) return $"UNEXPECTED: {await Outstanding(db)} message(s) still in the outbox after 60 s";
        }
        var ids = await Drain(dest);
        var distinct = ids.Distinct().Count();
        var detail = $"after the kill: {afterKill} in the queue, {leftAfterKill} still in the outbox; "
            + $"after a restart: {ids.Count} delivered, {distinct} distinct";
        return distinct == 5
            ? $"CONFIRMED: nothing is lost; the messages sent before the kill are sent again (at least once). {detail}"
            : $"DEFECT REPRODUCED: {5 - distinct} message(s) lost. {detail}";
    }

    public static async Task ChildKill(string db, string dest, int killAfter)
    {
        var sent = 0;
        using var h = Host(db, deliver: true, new Recorder(), bus: cfg => cfg.ConnectSendObserver(new OnSent(() =>
        {
            if (Interlocked.Increment(ref sent) == killAfter) Process.GetCurrentProcess().Kill();
        })));
        await h.StartAsync();
        await Task.Delay(TimeSpan.FromSeconds(80));
    }

    // Premise single_instance(outbox_relay). 40 outboxes of 2 messages are committed with the
    // delivery service off, then two delivery services drain them at the same time. The row lock
    // (FOR UPDATE SKIP LOCKED, held for the whole delivery) must let each outbox be delivered by
    // one of them only.
    static async Task<string> TwoInstances()
    {
        const string db = "mt_two", dest = "mt-two";
        await Reset(db);
        await DeclareQueue(dest);
        using (var publisher = Host(db, deliver: false, new Recorder()))
        {
            await publisher.StartAsync();
            for (var i = 0; i < 40; i++) await Commit(publisher, dest, 2);
            await publisher.StopAsync();
        }

        int a = 0, b = 0;
        using var first = Host(db, deliver: true, new Recorder(), bus: cfg => cfg.ConnectSendObserver(new OnSent(() => Interlocked.Increment(ref a))));
        using var second = Host(db, deliver: true, new Recorder(), bus: cfg => cfg.ConnectSendObserver(new OnSent(() => Interlocked.Increment(ref b))));
        await Task.WhenAll(first.StartAsync(), second.StartAsync());
        var done = await WaitFor(TimeSpan.FromSeconds(120), async () => await Outstanding(db) == 0);
        await Task.WhenAll(first.StopAsync(), second.StopAsync());
        if (!done) return $"UNEXPECTED: {await Outstanding(db)} message(s) still in the outbox after 120 s";

        var ids = await Drain(dest);
        var distinct = ids.Distinct().Count();
        var detail = $"80 messages; instance 1 sent {a}, instance 2 sent {b}; the queue holds {ids.Count}, {distinct} distinct";
        if (distinct != 80) return $"DEFECT REPRODUCED: {80 - distinct} message(s) lost. {detail}";
        if (a == 0 || b == 0) return $"UNEXPECTED: one instance delivered nothing, so the test shows nothing. {detail}";
        return ids.Count == 80
            ? $"CONFIRMED: both instances delivered, no message twice. {detail}"
            : $"REPRODUCED: {ids.Count - 80} duplicate(s). {detail}";
    }

    // Premise fair_progress, for a broker outage: the broker is stopped, 5 outboxes are committed,
    // the broker comes back. The delivery service must deliver them without a restart. Also
    // measures how long SaveChanges takes while the broker is down.
    static async Task<string> BrokerOutage()
    {
        const string db = "mt_outage", dest = "mt-outage";
        await Reset(db);
        await DeclareQueue(dest);
        var rec = new Recorder();
        using var h = Host(db, deliver: true, rec);
        await h.StartAsync();
        await Commit(h, dest, 1);
        if (!await WaitFor(TimeSpan.FromSeconds(30), async () => await Outstanding(db) == 0))
            return "ERROR the first message was not delivered with the broker up";

        await BrokerDown();
        var slowest = TimeSpan.Zero;
        for (var i = 0; i < 5; i++)
        {
            var sw = Stopwatch.StartNew();
            await Commit(h, dest, 1);
            if (sw.Elapsed > slowest) slowest = sw.Elapsed;
        }
        await Task.Delay(TimeSpan.FromSeconds(10));
        var waiting = await Outstanding(db);
        await BrokerUp();
        var sw2 = Stopwatch.StartNew();
        var done = await WaitFor(TimeSpan.FromSeconds(180), async () => await Outstanding(db) == 0);
        var after = sw2.Elapsed;
        await h.StopAsync();
        var ids = await Drain(dest);
        var detail = $"commits during the outage took at most {slowest.TotalMilliseconds:F0} ms; "
            + $"{waiting} message(s) waited in the outbox; the queue holds {ids.Count} ({ids.Distinct().Count()} distinct, 1 sent before the outage)";
        if (!done) return $"DEFECT REPRODUCED: {await Outstanding(db)} message(s) still in the outbox 180 s after the broker came back. {detail}";
        return ids.Distinct().Count() == 6
            ? $"CONFIRMED: delivered {after.TotalSeconds:F0} s after the broker came back, without a restart. {detail}"
            : $"UNEXPECTED: the outbox is empty but {6 - ids.Distinct().Count()} message(s) are missing. {detail}";
    }

    // Premise batch_process_isolated. One outbox holds a message the broker refuses at every
    // attempt: 17 MiB, above RabbitMQ 4's default max_message_size of 16 MiB. Three later outboxes
    // go to another queue. Each pass locks the oldest outbox, fails on its message and stops.
    static async Task<string> OversizedMessage()
    {
        const string db = "mt_big", big = "mt-big", next = "mt-next";
        await Reset(db);
        await DeclareQueue(big);
        await DeclareQueue(next);
        var rec = new Recorder();
        var errors = new ConcurrentQueue<string>();
        using var h = Host(db, deliver: true, rec, bus: cfg => cfg.ConnectSendObserver(new OnSent(() => { }, e => errors.Enqueue(Describe(e)))));
        await h.StartAsync();
        await Commit(h, big, 1, new string('x', 17 * 1024 * 1024));
        await Task.Delay(500);
        for (var i = 0; i < 3; i++) await Commit(h, next, 1);

        await Task.Delay(TimeSpan.FromSeconds(30));
        var blocked = await Count(next);
        var faults = errors.Count;
        var inBig = await Count(big);
        var states = await Scalar<long>(db, """SELECT count(*) FROM "OutboxState" """);

        // Set the oversized outbox aside by hand.
        await Sql(db, """DELETE FROM "OutboxMessage" WHERE "OutboxId" = (SELECT "OutboxId" FROM "OutboxState" ORDER BY "Created" LIMIT 1)""");
        await Sql(db, """DELETE FROM "OutboxState" WHERE "OutboxId" = (SELECT "OutboxId" FROM "OutboxState" ORDER BY "Created" LIMIT 1)""");
        var sw = Stopwatch.StartNew();
        var freed = await WaitFor(TimeSpan.FromSeconds(30), async () => await Count(next) == 3);
        await h.StopAsync();

        var detail = $"after 30 s: {blocked} of 3 later messages delivered, {inBig} in the oversized message's queue, {states} outbox(es) waiting, {faults} send fault(s) ({errors.FirstOrDefault() ?? "none"}); log: {rec.First("")}; "
            + $"once the oversized outbox is deleted: the 3 are delivered {(freed ? $"within {sw.Elapsed.TotalSeconds:F0} s" : "NOT within 30 s")}";
        if (blocked == 0 && freed)
            return $"REPRODUCED: one outbox whose message the broker always refuses stops the delivery of every later outbox. {detail}";
        return blocked == 3 ? $"CONFIRMED: the later outboxes were delivered. {detail}" : $"UNEXPECTED. {detail}";
    }

    // Premise batch_process_isolated with a transient refusal, and the claim unconfirmed = false.
    // A queue declared with x-max-length 1 and x-overflow reject-publish is full: the broker nacks
    // every publish to it. An outbox to that queue is committed, then one to another queue.
    static async Task<string> FullQueue()
    {
        const string db = "mt_full", full = "mt-full", other = "mt-other";
        await Reset(db);
        await DeclareQueue(full, new Dictionary<string, object?> { ["x-max-length"] = 1, ["x-overflow"] = "reject-publish" });
        await DeclareQueue(other);
        await Fill(full);
        var rec = new Recorder();
        var errors = new ConcurrentQueue<string>();
        using var h = Host(db, deliver: true, rec, bus: cfg => cfg.ConnectSendObserver(new OnSent(() => { }, e => errors.Enqueue(Describe(e)))));
        await h.StartAsync();
        await Commit(h, full, 1);
        await Task.Delay(500);
        await Commit(h, other, 1);

        await Task.Delay(TimeSpan.FromSeconds(15));
        var waitingRefused = await Outstanding(db);
        var otherWhileFull = await Count(other);
        var faults = errors.Count;

        var filler = await Drain(full);
        var sw = Stopwatch.StartNew();
        var drained = await WaitFor(TimeSpan.FromSeconds(30), async () => await Outstanding(db) == 0);
        var inFull = await Count(full);
        var inOther = await Count(other);
        await h.StopAsync();

        var detail = $"while the queue is full (15 s): {waitingRefused} message(s) in the outbox, {otherWhileFull} delivered to the other queue, "
            + $"{faults} send fault(s) ({errors.FirstOrDefault() ?? "none"}); log: {rec.First("")}; after draining it ({filler.Count} filler): "
            + $"{(drained ? $"outbox empty within {sw.Elapsed.TotalSeconds:F0} s" : "outbox NOT empty within 30 s")}, {inFull} in the full queue, {inOther} in the other";
        if (waitingRefused == 2 && otherWhileFull == 0 && drained && inFull == 1 && inOther == 1)
            return $"REPRODUCED: the refused message stays in the outbox (a nack is not taken for a success), and the outbox behind it, to another queue, waits until the queue has room. {detail}";
        return $"UNEXPECTED. {detail}";
    }

    // ---- MassTransit -----------------------------------------------------------------------

    static IHost Host(string db, bool deliver, Recorder rec, Action<IRabbitMqBusFactoryConfigurator>? bus = null)
    {
        var b = new HostApplicationBuilder(new HostApplicationBuilderSettings { DisableDefaults = true });
        b.Logging.ClearProviders();
        b.Logging.AddProvider(rec);
        b.Logging.SetMinimumLevel(LogLevel.Warning);
        b.Services.AddDbContext<BenchDb>(o => o.UseNpgsql(Pg(db)));
        b.Services.AddMassTransit(x =>
        {
            x.AddEntityFrameworkOutbox<BenchDb>(o =>
            {
                o.UsePostgres();
                o.QueryDelay = TimeSpan.FromSeconds(1);
                o.UseBusOutbox(bo =>
                {
                    if (!deliver) bo.DisableDeliveryService();
                });
            });
            x.UsingRabbitMq((ctx, cfg) =>
            {
                cfg.Host("localhost", RmqPort, "/", r =>
                {
                    r.Username("guest");
                    r.Password("guest");
                    r.RequestedConnectionTimeout(TimeSpan.FromSeconds(3));
                });
                bus?.Invoke(cfg);
            });
        });
        return b.Build();
    }

    // One business row and its messages, in one SaveChanges: one outbox.
    static async Task Commit(IHost h, string dest, int messages, string payload = "")
    {
        await using var scope = h.Services.CreateAsyncScope();
        var dbc = scope.ServiceProvider.GetRequiredService<BenchDb>();
        var endpoints = scope.ServiceProvider.GetRequiredService<ISendEndpointProvider>();
        var id = Guid.NewGuid().ToString("N");
        dbc.Orders.Add(new Order { Id = id });
        var endpoint = await endpoints.GetSendEndpoint(new Uri($"exchange:{dest}"));
        for (var i = 0; i < messages; i++) await endpoint.Send(new Placed(id, i, payload));
        await dbc.SaveChangesAsync();
    }

    sealed class OnSent(Action sent, Action<Exception>? fault = null) : ISendObserver
    {
        public Task PreSend<T>(SendContext<T> context) where T : class => Task.CompletedTask;
        public Task PostSend<T>(SendContext<T> context) where T : class
        {
            sent();
            return Task.CompletedTask;
        }
        public Task SendFault<T>(SendContext<T> context, Exception exception) where T : class
        {
            fault?.Invoke(exception);
            return Task.CompletedTask;
        }
    }

    static string Describe(Exception e)
    {
        var text = $"{e.GetType().Name}: {e.Message}";
        for (var inner = e.InnerException; inner != null; inner = inner.InnerException) text += $" <- {inner.GetType().Name}: {inner.Message}";
        return text.Length > 300 ? text[..300] + "…" : text;
    }

    sealed class Recorder : ILoggerProvider
    {
        readonly ConcurrentQueue<string> _lines = new();
        public int Count(string text) => _lines.Count(l => l.Contains(text));
        public string First(string text)
        {
            var line = _lines.FirstOrDefault(l => l.Contains(text)) ?? "none";
            return line.Length > 220 ? line[..220] + "…" : line;
        }
        public ILogger CreateLogger(string category) => new Logger(this);
        public void Dispose() { }

        sealed class Logger(Recorder r) : ILogger
        {
            public IDisposable? BeginScope<TState>(TState state) where TState : notnull => null;
            public bool IsEnabled(LogLevel level) => level >= LogLevel.Warning;
            public void Log<TState>(LogLevel level, EventId id, TState state, Exception? e, Func<TState, Exception?, string> format)
            {
                if (IsEnabled(level))
                    r._lines.Enqueue($"{level}: {format(state, e)}{(e is null ? "" : $" [{e.GetType().Name}: {e.Message}]")}");
            }
        }
    }

    // ---- PostgreSQL ------------------------------------------------------------------------

    static string Pg(string db) => $"Host=localhost;Port={PgPort};Username=postgres;Password=bench;Database={db}";

    static async Task Reset(string db)
    {
        NpgsqlConnection.ClearAllPools();
        await using (var c = new NpgsqlConnection(Pg("postgres")))
        {
            await c.OpenAsync();
            await using (var drop = new NpgsqlCommand($"DROP DATABASE IF EXISTS {db} WITH (FORCE)", c)) await drop.ExecuteNonQueryAsync();
            await using (var create = new NpgsqlCommand($"CREATE DATABASE {db}", c)) await create.ExecuteNonQueryAsync();
        }
        var options = new DbContextOptionsBuilder<BenchDb>().UseNpgsql(Pg(db)).Options;
        await using var dbc = new BenchDb(options);
        await dbc.Database.EnsureCreatedAsync();
    }

    static Task<long> Outstanding(string db) => Scalar<long>(db, """SELECT count(*) FROM "OutboxMessage" """);

    static async Task Sql(string db, string sql)
    {
        await using var c = new NpgsqlConnection(Pg(db));
        await c.OpenAsync();
        await using var cmd = new NpgsqlCommand(sql, c);
        await cmd.ExecuteNonQueryAsync();
    }

    static async Task<T> Scalar<T>(string db, string sql)
    {
        await using var c = new NpgsqlConnection(Pg(db));
        await c.OpenAsync();
        await using var cmd = new NpgsqlCommand(sql, c);
        return (T)Convert.ChangeType((await cmd.ExecuteScalarAsync())!, typeof(T));
    }

    // ---- RabbitMQ --------------------------------------------------------------------------

    static Task<IConnection> Rmq() => new ConnectionFactory
    {
        HostName = "localhost",
        Port = RmqPort,
        RequestedConnectionTimeout = TimeSpan.FromSeconds(3),
    }.CreateConnectionAsync();

    // The exchange MassTransit sends to for exchange:<name> (fanout, durable), bound to a queue
    // of the same name that the bench declares with its own arguments.
    static async Task DeclareQueue(string name, IDictionary<string, object?>? arguments = null)
    {
        await using var conn = await Rmq();
        await using var ch = await conn.CreateChannelAsync();
        await ch.ExchangeDeclareAsync(name, ExchangeType.Fanout, durable: true);
        await ch.QueueDeleteAsync(name);
        await ch.QueueDeclareAsync(name, durable: true, exclusive: false, autoDelete: false, arguments: arguments);
        await ch.QueueBindAsync(name, name, "");
    }

    static async Task Fill(string queue)
    {
        await using var conn = await Rmq();
        await using var ch = await conn.CreateChannelAsync();
        await ch.BasicPublishAsync("", queue, false, new BasicProperties { DeliveryMode = DeliveryModes.Persistent }, "filler"u8.ToArray());
        await Task.Delay(500);
    }

    static async Task<uint> Count(string queue)
    {
        await using var conn = await Rmq();
        await using var ch = await conn.CreateChannelAsync();
        return (await ch.QueueDeclarePassiveAsync(queue)).MessageCount;
    }

    // Message ids of the messages in the queue, read from MassTransit's envelope.
    static async Task<List<string>> Drain(string queue)
    {
        await using var conn = await Rmq();
        await using var ch = await conn.CreateChannelAsync();
        var ids = new List<string>();
        while (await ch.BasicGetAsync(queue, autoAck: true) is { } m)
        {
            try
            {
                using var doc = JsonDocument.Parse(m.Body);
                ids.Add(doc.RootElement.GetProperty("messageId").GetString() ?? "?");
            }
            catch (JsonException)
            {
                ids.Add("filler");
            }
        }
        return ids;
    }

    // ---- environment -----------------------------------------------------------------------

    static async Task Docker(params string[] args)
    {
        var psi = new ProcessStartInfo(Environment.GetEnvironmentVariable("DOCKER") ?? "docker")
            { RedirectStandardOutput = true, RedirectStandardError = true };
        foreach (var a in args) psi.ArgumentList.Add(a);
        using var p = Process.Start(psi)!;
        var stdout = p.StandardOutput.ReadToEndAsync();
        var stderr = p.StandardError.ReadToEndAsync();
        await p.WaitForExitAsync();
        await stdout;
        if (p.ExitCode != 0) throw new Exception($"docker {string.Join(' ', args)}: {await stderr}");
    }

    static Task BrokerDown() => Docker("stop", RmqContainer);

    public static async Task EnsureBrokerUp()
    {
        if (!await RmqReady()) await BrokerUp();
    }

    static async Task BrokerUp()
    {
        await Docker("start", RmqContainer);
        if (!await WaitFor(TimeSpan.FromSeconds(90), RmqReady)) throw new Exception("RabbitMQ did not come back");
    }

    static async Task<bool> RmqReady()
    {
        try { await using var c = await Rmq(); return true; }
        catch { return false; }
    }

    static async Task<bool> PgReady()
    {
        try { await using var c = new NpgsqlConnection(Pg("postgres")); await c.OpenAsync(); return true; }
        catch { return false; }
    }

    public static async Task WaitReady()
    {
        if (!await WaitFor(TimeSpan.FromSeconds(60), PgReady)) throw new Exception("PostgreSQL is not reachable on localhost:55433");
        if (!await WaitFor(TimeSpan.FromSeconds(90), RmqReady)) throw new Exception("RabbitMQ is not reachable on localhost:55673");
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
}
