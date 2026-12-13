// Reproduction: does CAP mark a message Succeeded when RabbitMQ nacks it?
//
// A queue bound to CAP's exchange holds at most one message and rejects new publishes
// (x-overflow: reject-publish). It is pre-filled, so the broker nacks every further
// publish routed to it. With PublishConfirms = true, CAP should see the nack.
//
// Modes:
//   setup              declare exchange, the full queue, its binding; fill it
//   raw <tracked:bool> publish once with RabbitMQ.Client 7.3.0, confirms on,
//                      tracking on/off, and print what BasicPublishAsync did
//   cap <confirms:bool> publish once with CAP and print the stored status
using DotNetCore.CAP;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Hosting;
using Microsoft.Extensions.Logging;
using Npgsql;
using RabbitMQ.Client;
using RabbitMQ.Client.Exceptions;

const string Exchange = "cap.default.router";
const string Topic = "repro.order.placed";
const string Queue = "repro.full.queue";
const string Pg = "Host=localhost;Username=postgres;Password=pw;Database=postgres";

var mode = args.Length > 0 ? args[0] : "cap";
var flag = args.Length > 1 && bool.Parse(args[1]);

switch (mode)
{
    case "setup": await Setup(); break;
    case "raw": await Raw(flag); break;
    case "cap": await Cap(flag); break;
}

static async Task Setup()
{
    var factory = new ConnectionFactory { HostName = "localhost" };
    await using var conn = await factory.CreateConnectionAsync();
    await using var ch = await conn.CreateChannelAsync();
    await ch.ExchangeDeclareAsync(Exchange, "topic", durable: true);
    await ch.QueueDeleteAsync(Queue);
    await ch.QueueDeclareAsync(Queue, durable: true, exclusive: false, autoDelete: false,
        arguments: new Dictionary<string, object?> { ["x-max-length"] = 1, ["x-overflow"] = "reject-publish" });
    await ch.QueueBindAsync(Queue, Exchange, Topic);
    await ch.BasicPublishAsync(Exchange, Topic, false, new BasicProperties { DeliveryMode = DeliveryModes.Persistent },
        "filler"u8.ToArray());
    await Task.Delay(500);
    var q = await ch.QueueDeclarePassiveAsync(Queue);
    Console.WriteLine($"setup: queue {Queue} holds {q.MessageCount} message(s), max 1, reject-publish");
}

static async Task Raw(bool tracked)
{
    var factory = new ConnectionFactory { HostName = "localhost" };
    await using var conn = await factory.CreateConnectionAsync();
    await using var ch = await conn.CreateChannelAsync(new CreateChannelOptions(true, tracked));
    try
    {
        await ch.BasicPublishAsync(Exchange, Topic, false, new BasicProperties { DeliveryMode = DeliveryModes.Persistent },
            "raw"u8.ToArray());
        Console.WriteLine($"raw (confirms on, tracking {(tracked ? "on" : "off")}): BasicPublishAsync returned normally");
    }
    catch (PublishException e)
    {
        Console.WriteLine($"raw (confirms on, tracking {(tracked ? "on" : "off")}): PublishException, IsReturn={e.IsReturn}: broker nacked");
    }
    var q = await ch.QueueDeclarePassiveAsync(Queue);
    Console.WriteLine($"raw: queue holds {q.MessageCount} message(s)");
}

static async Task Cap(bool confirms)
{
    var builder = Host.CreateApplicationBuilder();
    builder.Logging.ClearProviders();
    builder.Services.AddCap(x =>
    {
        x.UsePostgreSql(Pg);
        x.UseRabbitMQ(o => { o.HostName = "localhost"; o.PublishConfirms = confirms; });
    });
    using var host = builder.Build();
    await host.StartAsync();
    await Task.Delay(TimeSpan.FromSeconds(5)); // let CAP create its tables and declare its exchange

    var publisher = host.Services.GetRequiredService<ICapPublisher>();
    var id = Guid.NewGuid().ToString("N");
    await publisher.PublishAsync(Topic, new { OrderId = id },
        new Dictionary<string, string?> { ["repro-id"] = id });
    await Task.Delay(TimeSpan.FromSeconds(5));

    await using var db = new NpgsqlConnection(Pg);
    await db.OpenAsync();
    await using var cmd = new NpgsqlCommand(
        "SELECT \"StatusName\", \"Retries\" FROM cap.published WHERE \"Content\" LIKE @p", db);
    cmd.Parameters.AddWithValue("p", $"%{id}%");
    await using (var r = await cmd.ExecuteReaderAsync())
        while (await r.ReadAsync())
            Console.WriteLine($"cap (PublishConfirms={confirms}): cap.published row status={r.GetString(0)} retries={r.GetInt32(1)}");

    var factory = new ConnectionFactory { HostName = "localhost" };
    await using var conn = await factory.CreateConnectionAsync();
    await using var ch = await conn.CreateChannelAsync();
    var q = await ch.QueueDeclarePassiveAsync(Queue);
    Console.WriteLine($"cap: queue holds {q.MessageCount} message(s) (only the filler means CAP's message was rejected)");
    await host.StopAsync();
}
