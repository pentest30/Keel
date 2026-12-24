namespace Couriers;

// Calls that another program answers, on an object that WCF makes. Read, never run.
public sealed class Flow
{
    // The client that WCF's tool generates: the only class that implements the contract.
    public async Task Orders(OrdersClient client, IOrders orders)
    {
        await client.CreateAsync(7);
        File.WriteAllText("order.txt", "7");
        await orders.FindAsync("7");
    }

    // The proxies of a factory, wherever they are kept.
    public async Task Moves(Depot depot, IRates rates)
    {
        await depot.TakeAsync("nail");
        await depot.PutAsync("nail");
        await depot.CountAsync();
        await depot.KeepAsync("nail");
        await rates.TodayAsync();
    }

    // Calls that only lead back to where they start.
    public async Task Circles(Rounds rounds, IPost post)
    {
        rounds.Down(3);
        rounds.Plain();
        await post.SendAsync("done");
    }
}
