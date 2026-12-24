using System.Data.Common;
using Polly;

namespace Retakes;

// A function that is run again when it fails, with a transaction and without. Read, never run.
// The expected answers are in retakes.expected.json, written by hand.
public sealed class Desk(DbConnection db, Store store, Bank bank, ResiliencePipeline pipeline)
{
    // Has nothing to tell: it only leads to Moves.
    public Task Passes(string seat, CancellationToken stop) => Moves(seat, stop);

    // Two writes in a transaction, and all of it is run again.
    public async Task Moves(string seat, CancellationToken stop)
    {
        await pipeline.ExecuteAsync(async token =>
        {
            await using var scope = await db.BeginTransactionAsync(token);
            await store.HoldAsync(seat, token);
            await store.SellAsync(seat, token);
            await scope.CommitAsync(token);
        }, stop);
    }

    // No transaction: the request may be sent twice.
    public async Task Posts(string seat, decimal fare, CancellationToken stop)
    {
        await pipeline.ExecuteAsync(async token => await bank.ChargeAsync(fare, token), stop);
        await store.SellAsync(seat, stop);
    }

    // A write after the transaction, in the function that is run again: nothing undoes it.
    public async Task Settles(string seat, decimal fare, CancellationToken stop)
    {
        await pipeline.ExecuteAsync(async token =>
        {
            await using (var scope = await db.BeginTransactionAsync(token))
            {
                await store.HoldAsync(seat, token);
                await scope.CommitAsync(token);
            }

            await bank.ChargeAsync(fare, token);
        }, stop);
    }

    // The transaction is around what is run again: it is not opened again.
    public async Task Keeps(string seat, CancellationToken stop)
    {
        await using var scope = await db.BeginTransactionAsync(stop);
        await pipeline.ExecuteAsync(async token => await store.HoldAsync(seat, token), stop);
        await scope.CommitAsync(stop);
    }

    // A transaction for each turn: the turns before are kept.
    public async Task Each(string[] seats, CancellationToken stop)
    {
        foreach (var seat in seats)
        {
            await using var scope = await db.BeginTransactionAsync(stop);
            await store.HoldAsync(seat, stop);
            await scope.CommitAsync(stop);
        }
    }

    // Calls a method that has windows of its own, and is not an entry.
    public async Task Both(string seat, decimal fare, CancellationToken stop)
    {
        await Swaps(seat, stop);
        await bank.ChargeAsync(fare, stop);
    }

    public Task Once(string seat, CancellationToken stop) => store.HoldAsync(seat, stop);

    private async Task Swaps(string seat, CancellationToken stop)
    {
        await pipeline.ExecuteAsync(async token =>
        {
            await using var scope = await db.BeginTransactionAsync(token);
            await store.SellAsync(seat, token);
            await store.HoldAsync(seat, token);
            await scope.CommitAsync(token);
        }, stop);
    }

    // One or the other: the writes follow one another in what it calls.
    public async Task Either(string seat, decimal fare, bool dear, CancellationToken stop)
    {
        if (dear)
        {
            await Charges(seat, fare, stop);
        }
        else
        {
            await Moves(seat, stop);
        }
    }

    private async Task Charges(string seat, decimal fare, CancellationToken stop)
    {
        await bank.ChargeAsync(fare, stop);
        await store.SellAsync(seat, stop);
    }
}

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
    public Task ChargeAsync(decimal fare, CancellationToken stop) =>
        http.PostAsync("/charges", new StringContent(fare.ToString()), stop);
}
