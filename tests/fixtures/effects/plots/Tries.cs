using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.Logging;

namespace Plots;

// What a write depends on when a function is run again, or when several ways lead to a catch.
public sealed class Tries(Garden garden, Journal journal, ILogger<Tries> log)
{
    // The catch comes after what is run again: what the function throws does not lead there.
    public async Task Lends(Guid id, CancellationToken stop)
    {
        await garden.Database.CreateExecutionStrategy().ExecuteAsync(async () =>
        {
            await using var all = await garden.Database.BeginTransactionAsync(stop);
            var plot = await garden.Plots.FirstOrDefaultAsync(p => p.Id == id, stop) ?? throw new KeyNotFoundException();
            if (plot.Closed)
            {
                throw new InvalidOperationException("closed");
            }

            await garden.SaveChangesAsync(stop);
            await all.CommitAsync(stop);
        });
        try
        {
            await journal.NoteAsync($"{id}", stop);
        }
        catch (IOException e)
        {
            log.LogError(e, "{Id}", id);
        }
    }

    // The catch is around what is run again: what the function throws leads there in the end.
    public async Task Keeps(Guid id, CancellationToken stop)
    {
        try
        {
            await garden.Database.CreateExecutionStrategy().ExecuteAsync(async () =>
            {
                await using var all = await garden.Database.BeginTransactionAsync(stop);
                var plot = await garden.Plots.FirstAsync(p => p.Id == id, stop);
                if (plot.Closed)
                {
                    throw new InvalidOperationException("closed");
                }

                await garden.SaveChangesAsync(stop);
                await all.CommitAsync(stop);
            });
        }
        catch (Exception e)
        {
            await journal.NoteAsync(e.Message, stop);
        }

        await journal.CloseAsync($"{id}", stop);
    }

    // Several ways to one catch, with tests between them.
    public async Task Rents(Guid id, CancellationToken stop)
    {
        try
        {
            var plot = await garden.Plots.FirstAsync(p => p.Id == id, stop);
            if (plot.Held)
            {
                throw new InvalidOperationException("held");
            }

            await garden.SaveChangesAsync(stop);
            if (plot.Closed)
            {
                throw new InvalidOperationException("closed");
            }

            await garden.SaveChangesAsync(stop);
        }
        catch (Exception e)
        {
            await journal.NoteAsync(e.Message, stop);
        }
    }

    // Both sides of the test go on: that one of its calls may fail makes it no condition of what
    // comes next, nor of what the catch writes.
    public async Task Buys(Plot plot, CancellationToken stop)
    {
        try
        {
            await garden.SaveChangesAsync(stop);
            if (plot.Held)
            {
                await journal.NoteAsync(plot.Name, stop);
            }

            await garden.SaveChangesAsync(stop);
        }
        catch (Exception)
        {
            await journal.CloseAsync(plot.Name, stop);
            throw;
        }

        await journal.NoteAsync("bought", stop);
    }

    // What the catch writes depends on the test before every call that may lead there.
    public async Task Sells(Plot plot, CancellationToken stop)
    {
        await journal.NoteAsync(plot.Name, stop);
        try
        {
            if (plot.Held)
            {
                return;
            }

            await garden.SaveChangesAsync(stop);
        }
        catch (Exception)
        {
            await journal.CloseAsync(plot.Name, stop);
        }
    }

    // A test before a query does not decide what comes after both of its sides.
    public async Task Starts(Plot? plot, Guid id, CancellationToken stop)
    {
        if (plot is null)
        {
            plot = await garden.Plots.FirstAsync(p => p.Id == id, stop);
            await garden.SaveChangesAsync(stop);
        }

        await journal.NoteAsync(plot.Name, stop);
    }

    // A guard in a loop, then one on each side of a test: the test itself decides nothing.
    public async Task Counts(IReadOnlyList<Plot> plots, bool strict, CancellationToken stop)
    {
        foreach (var plot in plots)
        {
            if (plot.Closed)
            {
                throw new InvalidOperationException("closed");
            }
        }

        if (strict)
        {
            if (plots.Count > 9)
            {
                throw new InvalidOperationException("many");
            }
        }
        else if (plots.Count > 99)
        {
            throw new InvalidOperationException("too many");
        }

        await garden.SaveChangesAsync(stop);
        await journal.NoteAsync("counted", stop);
    }
}
