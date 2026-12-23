using System.Data.Common;

namespace Trips;

// One entry per shape. The expected answers are in trips.expected.json, written by hand.
public sealed class Desk(
    DbConnection db, Store store, Bank bank, Printer printer, Journal journal, IMail mail, IHook hook)
{
    // Three writes in a row, a way out between the first two.
    public async Task<string> Books(string seat, decimal fare, CancellationToken stop)
    {
        if (seat.Length == 0)
        {
            return "no seat";
        }

        await store.HoldAsync(seat, stop);
        if (fare <= 0)
        {
            return "held";
        }

        Rules.Check(fare);
        await bank.ChargeAsync(fare, stop);
        printer.Print(seat);
        return "booked";
    }

    // Conditions: a switch, a value that may be missing, a condition in two parts.
    public async Task Chooses(string kind, string? seat, CancellationToken stop)
    {
        switch (kind)
        {
            case "hold":
                await store.HoldAsync(kind, stop);
                break;
            case "print":
                printer.Print(kind);
                break;
        }

        var name = seat ?? throw new ArgumentNullException(nameof(seat));
        if (kind == "note" || name.Length > 3)
        {
            journal.Note(name);
        }
    }

    // What an exception changes.
    public async Task Cleans(string seat, decimal fare, CancellationToken stop)
    {
        try
        {
            await store.HoldAsync(seat, stop);
            await bank.ChargeAsync(fare, stop);
        }
        catch (HttpRequestException)
        {
            await store.SellAsync("nobody", stop);
        }
        finally
        {
            printer.Print(seat);
        }

        journal.Note("closed");
    }

    public async Task Repeats(IReadOnlyList<string> seats, CancellationToken stop)
    {
        foreach (var seat in seats)
        {
            await store.HoldAsync(seat, stop);
            printer.Print(seat);
        }

        journal.Note("all");
    }

    public async Task Together(string seat, decimal fare, CancellationToken stop)
    {
        await Task.WhenAll(store.HoldAsync(seat, stop), bank.ChargeAsync(fare, stop));
        printer.Print(seat);
    }

    public void Forgets(string seat, CancellationToken stop)
    {
        _ = store.HoldAsync(seat, stop);
        printer.Print(seat);
    }

    public async Task Waits(string seat, CancellationToken stop)
    {
        var hold = store.HoldAsync(seat, stop);
        printer.Print(seat);
        await hold.ConfigureAwait(false);
        journal.Note("held");
    }

    // Functions given to a library: one it runs who knows when, one it runs before it is over.
    public async Task Hands(List<string> seats, decimal fare, CancellationToken stop)
    {
        printer.Print("start");
        await Task.Run(() => bank.ChargeAsync(fare, stop), stop);
        seats.ForEach(seat => journal.Note(seat));
        await store.HoldAsync("last", stop);
    }

    // The body of Held runs while the loop reads it.
    public void Reads()
    {
        foreach (var seat in Held())
        {
            printer.Print(seat);
        }

        journal.Note("end");
    }

    private IEnumerable<string> Held()
    {
        File.WriteAllText("held.txt", "");
        yield return "1A";
        yield return "1B";
    }

    public async Task Commits(string seat, CancellationToken stop)
    {
        var scope = await db.BeginTransactionAsync(stop);
        await store.HoldAsync(seat, stop);
        await store.SellAsync(seat, stop);
        await scope.CommitAsync(stop);
        printer.Print(seat);
    }

    // Two classes for one call, then a call whose code is not here.
    public async Task Sends(string seat)
    {
        mail.Send(seat);
        await hook.FireAsync(seat);
        printer.Print(seat);
    }

    // A local function runs where it is called.
    public async Task Twice(string seat, CancellationToken stop)
    {
        await Save("before");
        printer.Print(seat);
        await Save("after");

        async Task Save(string name)
        {
            await store.HoldAsync(name, stop);
        }
    }
}
