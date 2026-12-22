namespace Parcels;

// What runs here is chosen when the program runs: no call of the code names it.
public sealed record Arrived(string Id);

public sealed record Billed(string Id);

public sealed class Board(object[] listeners)
{
    public async Task AnnounceAsync(object news)
    {
        foreach (dynamic listener in listeners)
        {
            await listener.HearAsync(news);
        }
    }
}

public sealed class Ledger(Board board)
{
    public async Task HearAsync(Arrived news)
    {
        await File.AppendAllTextAsync("ledger.txt", news.Id);
        await board.AnnounceAsync(new Billed(news.Id));
    }

    public Task HearAsync(Billed news) => File.WriteAllTextAsync("billed.txt", news.Id);
}

public sealed class Mail(IParcelsApi parcels)
{
    public Task HearAsync(Arrived news) => parcels.FindAsync(news.Id);
}

public sealed class Night
{
    public Task HearAsync(Arrived news) => File.ReadAllTextAsync("night.txt");
}

// One method runs every step of every machine: who calls it says which.
public sealed class Machines
{
    public void Start(Type machine) => Run(machine, "Start");

    public void Stop(Type machine) => Run(machine, "Stop");

    private static void Run(Type machine, string step) =>
        machine.GetMethod(step)!.Invoke(Activator.CreateInstance(machine), null);
}

public sealed class Sorter
{
    public void Start() => File.Create("sorter.txt");

    public void Stop() => File.Delete("sorter.txt");
}
