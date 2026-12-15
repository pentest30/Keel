// CAP 8.3.2 publishes one message in a transaction and prints the row's status.
// Arguments: <database> <exchange> <topic> <PublishConfirms>. The bench prepares the database
// (with an orders table) and the queue that nacks, and reads the queue afterwards.
using DotNetCore.CAP;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Hosting;
using Microsoft.Extensions.Logging;
using Npgsql;

var (db, exchange, topic, confirms) = (args[0], args[1], args[2], bool.Parse(args[3]));
var pg = $"Host=localhost;Port=55432;Username=postgres;Password=bench;Database={db}";

var builder = Host.CreateApplicationBuilder(Array.Empty<string>());
builder.Logging.ClearProviders();
builder.Services.AddCap(x =>
{
    x.UsePostgreSql(pg);
    x.UseRabbitMQ(o =>
    {
        o.HostName = "localhost";
        o.Port = 55672;
        o.ExchangeName = exchange;
        o.PublishConfirms = confirms;
    });
});
using var host = builder.Build();
await host.StartAsync();
await Task.Delay(TimeSpan.FromSeconds(3));

var publisher = host.Services.GetRequiredService<ICapPublisher>();
await using (var conn = new NpgsqlConnection(pg))
{
    await conn.OpenAsync();
    using var tx = conn.BeginTransaction(publisher, autoCommit: false);
    await using (var cmd = new NpgsqlCommand("INSERT INTO orders(id) VALUES (@id)", conn, (NpgsqlTransaction)tx.DbTransaction!))
    {
        cmd.Parameters.AddWithValue("id", Guid.NewGuid().ToString("N"));
        await cmd.ExecuteNonQueryAsync();
    }
    await publisher.PublishAsync(topic, new { Hello = "nack" });
    await tx.CommitAsync();
}
await Task.Delay(TimeSpan.FromSeconds(5));

await using var read = new NpgsqlConnection(pg);
await read.OpenAsync();
await using var q = new NpgsqlCommand("""SELECT "StatusName" || ' retries=' || "Retries" FROM cap.published""", read);
Console.WriteLine(await q.ExecuteScalarAsync());
await host.StopAsync();
