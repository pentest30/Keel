using MediatR;
using Polly;

namespace Layers;

// The shapes that made the inventory of a layered program long or incomplete. Read, never run.
public sealed class Flow
{
    public void Saves(IUnit unit, IAudit audit, Gate gate, TextWriter log)
    {
        unit.Save();
        audit.Write();
        gate.Open();
        gate.Close();
        log.WriteLine("saved");
        unit.Save();
    }

    public async Task Retries(
        Steps steps, IShop shop, ResiliencePipeline pipeline, Func<CancellationToken, Task> given,
        CancellationToken stop)
    {
        await steps.RunAsync("lambda", async token => await shop.OrderAsync(token), stop);
        await steps.RunAsync("group", shop.BillAsync, stop);
        await steps.AgainAsync(shop.BillAsync, stop);
        await steps.RunAsync("inner", Inner, stop);
        Func<CancellationToken, Task> later = async token => await shop.OrderAsync(token);
        await steps.RunAsync("later", later, stop);
        await steps.RunAsync("given", given, stop);
        await steps.OnceAsync(async token => await shop.OrderAsync(token), stop);
        await pipeline.ExecuteAsync(async token => await shop.BillAsync(token), stop);
        await shop.OrderAsync(stop);

        async Task Inner(CancellationToken token) => await shop.BillAsync(token);
    }

    public void Relays(Relay relay, object payload) => relay.Send(payload);

    public async Task Publishes(IPublisher publisher, Pending pending, CancellationToken stop)
    {
        await publisher.Publish(new OrderPlaced("1"), stop);
        pending.Add(new OrderBilled("1"));
        await pending.SendAsync(stop);
    }

    public async Task Doubts(Notify notify, Steps steps, IShop shop, Pending pending, CancellationToken stop)
    {
        notify("doubts");
        Func<CancellationToken, Task> later = shop.BillAsync;
        later = async token => await shop.OrderAsync(token);
        await steps.RunAsync("later", later, stop);
        await pending.Tell(new Unheard("1"), stop);
    }
}

public delegate void Notify(string text);

public sealed class OrderUnit : UnitOf<OrderPlaced>;
