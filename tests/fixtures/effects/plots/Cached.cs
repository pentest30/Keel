using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.Caching.Distributed;

namespace Plots;

// A cache filled because it held nothing, and what only looks like it.
public sealed class Cached(Garden garden, Journal journal, ICache cache, IDistributedCache shared)
{
    // What the database says is kept for the next time. Nothing is lost if the program stops there.
    private async Task<Guid?> IdOf(string name, CancellationToken stop)
    {
        var key = $"plot:{name}";
        var id = await cache.GetAsync<Guid?>(key, stop);
        if (id is null)
        {
            id = await garden.Plots.Where(p => p.Name == name).Select(p => (Guid?)p.Id).FirstOrDefaultAsync(stop);
            await cache.SetAsync(key, id, stop);
        }

        return id;
    }

    // The write before the cache is filled and the one after still follow each other.
    public async Task Moves(string name, CancellationToken stop)
    {
        await journal.NoteAsync(name, stop);
        var id = await IdOf(name, stop);
        await journal.CloseAsync($"{id}", stop);
    }

    // The same with the framework's cache, and a way out when it held something.
    public async Task<string?> Reads(Guid id, CancellationToken stop)
    {
        var key = "name:" + id;
        var held = await shared.GetStringAsync(key, stop);
        if (held is not null)
        {
            return held;
        }

        var name = await garden.Plots.Where(p => p.Id == id).Select(p => p.Name).FirstAsync(stop);
        await shared.SetStringAsync(key, name, stop);
        await journal.NoteAsync(name, stop);
        return name;
    }

    // Reads, changes, writes back: the cache is where the state is.
    public async Task Takes(string key, int size, CancellationToken stop)
    {
        var plot = await cache.GetAsync<Plot>(key, stop);
        if (plot != null)
        {
            plot.Size -= size;
            await cache.SetAsync(key, plot, stop);
        }

        await journal.NoteAsync(key, stop);
    }

    // A mark that this was done: no other place says it.
    public async Task Marks(string key, CancellationToken stop)
    {
        var done = await cache.GetAsync<string>(key, stop);
        if (done is null)
        {
            done = "done";
            await cache.SetAsync(key, done, stop);
            await journal.NoteAsync(key, stop);
        }
    }

    // Read from the database, then changed before it is kept.
    public async Task Starts(string key, Guid id, int size, CancellationToken stop)
    {
        var plot = await cache.GetAsync<Plot>(key, stop);
        if (plot is null)
        {
            plot = await garden.Plots.FirstAsync(p => p.Id == id, stop);
            plot.Size -= size;
            await cache.SetAsync(key, plot, stop);
        }

        await journal.NoteAsync(key, stop);
    }

    // The query itself puts what the caller asked for in what is kept.
    public async Task Holds(string key, Guid id, int size, CancellationToken stop)
    {
        var left = await cache.GetAsync<int?>(key, stop);
        if (left is null)
        {
            left = await garden.Plots.Where(p => p.Id == id).Select(p => p.Size - size).FirstAsync(stop);
            await cache.SetAsync(key, left, stop);
        }

        await journal.NoteAsync(key, stop);
    }

    // Written even when the cache held something.
    public async Task Forces(string key, bool again, CancellationToken stop)
    {
        var size = await cache.GetAsync<int?>(key, stop);
        if (size is null || again)
        {
            size = await garden.Plots.CountAsync(stop);
            await cache.SetAsync(key, size, stop);
        }

        await journal.NoteAsync(key, stop);
    }

    // Another key than the one that was read.
    public async Task Mixes(string key, string other, CancellationToken stop)
    {
        var size = await cache.GetAsync<int?>(key, stop);
        if (size is null)
        {
            size = await garden.Plots.CountAsync(stop);
            await cache.SetAsync(other, size, stop);
        }

        await journal.NoteAsync(key, stop);
    }

    // The key changes between the two.
    public async Task Slips(string key, CancellationToken stop)
    {
        var size = await cache.GetAsync<int?>(key, stop);
        if (size is null)
        {
            key += ":size";
            size = await garden.Plots.CountAsync(stop);
            await cache.SetAsync(key, size, stop);
        }

        await journal.NoteAsync(key, stop);
    }

    // The query gives back the object that is followed here: it may be changed and not saved.
    public async Task Grows(string key, Guid id, CancellationToken stop)
    {
        var plot = await cache.GetAsync<Plot>(key, stop);
        if (plot is null)
        {
            plot = await garden.Plots.FirstAsync(p => p.Id == id, stop);
            await cache.SetAsync(key, plot, stop);
        }

        await journal.NoteAsync(key, stop);
    }

    // The same, without a request when the object is already followed.
    public async Task Finds(string key, Guid id, CancellationToken stop)
    {
        var plot = await cache.GetAsync<Plot>(key, stop);
        if (plot is null)
        {
            plot = await garden.Plots.FindAsync([id], stop);
            await cache.SetAsync(key, plot, stop);
        }

        await journal.NoteAsync(key, stop);
    }

    // The projection gives the object itself.
    public async Task Picks(string key, Guid id, CancellationToken stop)
    {
        var plot = await cache.GetAsync<Plot>(key, stop);
        if (plot is null)
        {
            plot = await garden.Plots.Where(p => p.Id == id).Select(p => p).FirstAsync(stop);
            await cache.SetAsync(key, plot, stop);
        }

        await journal.NoteAsync(key, stop);
    }

    // A copy of the row: nothing here has changed it.
    public async Task Rests(string key, Guid id, CancellationToken stop)
    {
        var plot = await cache.GetAsync<Plot>(key, stop);
        if (plot is null)
        {
            plot = await garden.Plots.AsNoTracking().FirstAsync(p => p.Id == id, stop);
            await cache.SetAsync(key, plot, stop);
        }

        await journal.NoteAsync(key, stop);
    }

    // Columns of the row, put in an object of their own.
    public async Task Labels(string key, Guid id, CancellationToken stop)
    {
        var label = await cache.GetAsync<Label>(key, stop);
        if (label is null)
        {
            label = await garden.Plots.Where(p => p.Id == id).Select(p => new Label { Name = p.Name, Size = p.Size }).FirstAsync(stop);
            await cache.SetAsync(key, label, stop);
        }

        await journal.NoteAsync(key, stop);
    }

    // If the transaction is undone, the cache keeps what was never saved.
    public async Task Buys(string name, CancellationToken stop)
    {
        await using var all = await garden.Database.BeginTransactionAsync(stop);
        await garden.SaveChangesAsync(stop);
        await IdOf(name, stop);
        await all.CommitAsync(stop);
    }
}

public sealed class Label
{
    public required string Name { get; init; }

    public int Size { get; init; }
}
