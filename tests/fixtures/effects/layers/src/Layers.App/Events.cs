using MediatR;

namespace Layers;

public sealed record OrderPlaced(string Id) : IDomainEvent;

public sealed record OrderBilled(string Id) : IDomainEvent;

public sealed record OrderDropped(string Id) : IDomainEvent;

public interface IUnheard : INotification;

public sealed record Unheard(string Id) : IUnheard;

public sealed class Wrapped<T> : INotification;

public sealed class Pending(IPublisher publisher)
{
    private readonly List<IDomainEvent> _events = [];

    public void Add(IDomainEvent e) => _events.Add(e);

    public Task Tell(IUnheard e, CancellationToken stop) => publisher.Publish(e, stop);

    public async Task SendAsync(CancellationToken stop)
    {
        foreach (var e in _events)
        {
            await publisher.Publish(e, stop);
        }

        var wrapped = (INotification)Activator.CreateInstance(
            typeof(Wrapped<>).MakeGenericType(typeof(OrderPlaced)))!;
        await publisher.Publish(wrapped, stop);
    }
}

public sealed class OrderPlacedHandler : EventHandlerOf<OrderPlaced>
{
    protected override string Map(OrderPlaced notification) => File.ReadAllText("placed.txt");
}

public sealed class OrderBilledHandler : EventHandlerOf<OrderBilled>
{
    protected override string Map(OrderBilled notification) => File.ReadAllText("billed.txt");

    protected override void After(OrderBilled notification) => File.Create("billed.txt");
}

public sealed class OrderDroppedHandler : INotificationHandler<OrderDropped>
{
    public Task Handle(OrderDropped notification, CancellationToken stop)
    {
        File.Delete("dropped.txt");
        return Task.CompletedTask;
    }
}

public sealed class EveryEventHandler : INotificationHandler<IDomainEvent>
{
    public Task Handle(IDomainEvent notification, CancellationToken stop)
    {
        File.WriteAllText("last.txt", "");
        return Task.CompletedTask;
    }
}
