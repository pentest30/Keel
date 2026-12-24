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
}
