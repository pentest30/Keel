// Same experiment with CAP 8.3.2 (RabbitMQ.Client 6.x), the last version before d3e90d88.
using DotNetCore.CAP;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Hosting;
using Microsoft.Extensions.Logging;
using Npgsql;

const string Topic = "repro.order.placed";
const string Pg = "Host=localhost;Username=postgres;Password=pw;Database=cap832";
var confirms = args.Length > 0 && bool.Parse(args[0]);

var builder = Host.CreateApplicationBuilder();
builder.Logging.ClearProviders();
builder.Services.AddCap(x =>
{
    x.UsePostgreSql(Pg);
    x.UseRabbitMQ(o => { o.HostName = "localhost"; o.PublishConfirms = confirms; });
});
using var host = builder.Build();
await host.StartAsync();
await Task.Delay(TimeSpan.FromSeconds(5));

var publisher = host.Services.GetRequiredService<ICapPublisher>();
var id = Guid.NewGuid().ToString("N");
await publisher.PublishAsync(Topic, new { OrderId = id });
await Task.Delay(TimeSpan.FromSeconds(10));

await using var db = new NpgsqlConnection(Pg);
await db.OpenAsync();
await using var cmd = new NpgsqlCommand(
    "SELECT \"StatusName\", \"Retries\" FROM cap.published WHERE \"Content\" LIKE @p", db);
cmd.Parameters.AddWithValue("p", $"%{id}%");
await using (var r = await cmd.ExecuteReaderAsync())
    while (await r.ReadAsync())
        Console.WriteLine($"cap 8.3.2 (PublishConfirms={confirms}): cap.published row status={r.GetString(0)} retries={r.GetInt32(1)}");
await host.StopAsync();
