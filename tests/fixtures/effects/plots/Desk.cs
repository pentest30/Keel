namespace Plots;

// What makes the report of the order long: the same tests for each write, one call that several
// classes answer. Read, never run.
public sealed class Desk(Garden garden, Journal journal, IUnit unit, IBell bell)
{
    // The first write comes before the tests: the next ones have them all.
    public async Task<string> Lends(Plot plot, bool dry, CancellationToken stop)
    {
        await journal.NoteAsync(plot.Name, stop);
        if (plot.Closed)
        {
            return "closed";
        }

        if (plot.Held)
        {
            return "held";
        }

        if (plot.Size > 9)
        {
            return "large";
        }

        await garden.SaveChangesAsync(stop);
        if (dry)
        {
            await unit.SaveAsync(stop);
        }

        if (plot.Name.Length == 0)
        {
            return "unnamed";
        }

        await journal.CloseAsync(plot.Name, stop);
        return "lent";
    }

    // Whatever the class, the first write is over before the second.
    public async Task Keeps(string name, CancellationToken stop)
    {
        await unit.SaveAsync(stop);
        await journal.NoteAsync(name, stop);
    }

    // One of the classes writes nothing.
    public async Task Rings(string name, CancellationToken stop)
    {
        await bell.RingAsync(name, stop);
        await journal.NoteAsync(name, stop);
    }

    // Two calls on one line are two writes.
    public async Task Repeats(CancellationToken stop)
    {
        await unit.SaveAsync(stop); await unit.SaveAsync(stop);
    }

    // The same call at each turn.
    public async Task Turns(IReadOnlyList<string> names, CancellationToken stop)
    {
        foreach (var name in names)
        {
            await bell.RingAsync(name, stop);
        }
    }
}
