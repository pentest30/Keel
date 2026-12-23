using System.Data.Common;

namespace Trips;

// Each of these writes once, in a place that lasts.

public sealed class Store(DbConnection db)
{
    public async Task HoldAsync(string seat, CancellationToken stop)
    {
        var command = db.CreateCommand();
        command.CommandText = $"update seats set held = true where id = '{seat}'";
        await command.ExecuteNonQueryAsync(stop);
    }

    public async Task SellAsync(string seat, CancellationToken stop)
    {
        var command = db.CreateCommand();
        command.CommandText = $"update seats set sold = true where id = '{seat}'";
        await command.ExecuteNonQueryAsync(stop);
    }
}

public sealed class Bank(HttpClient http)
{
    // The task goes to the caller as it is.
    public Task ChargeAsync(decimal fare, CancellationToken stop) =>
        http.PostAsync("/charges", new StringContent(fare.ToString()), stop);
}

public sealed class Printer
{
    public void Print(string seat) => File.WriteAllText($"{seat}.txt", seat);
}

public sealed class Journal
{
    public void Note(string line) => File.AppendAllText("journal.txt", line);
}

public interface IMail
{
    void Send(string seat);
}

public sealed class Postcard : IMail
{
    public void Send(string seat) => File.WriteAllText("postcard.txt", seat);
}

public sealed class Courier : IMail
{
    public void Send(string seat) => File.WriteAllText("courier.txt", seat);
}

// No class of the program implements it: trips.declared.json says where it leads.
public interface IHook
{
    Task FireAsync(string seat);
}

public sealed class Archive
{
    public Task KeepAsync(string seat) => File.AppendAllTextAsync("archive.txt", seat);
}

public static class Rules
{
    public static void Check(decimal fare)
    {
        if (fare > 1000)
        {
            throw new InvalidOperationException("too dear");
        }
    }
}
