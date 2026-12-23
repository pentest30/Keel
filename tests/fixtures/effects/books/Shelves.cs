using Mediator;

namespace Books;

// The library named Mediator, which also has commands and queries.
public sealed class Shelves
{
    public async Task Moves(IMediator mediator, CancellationToken stop)
    {
        await mediator.Send(new MoveShelf("1"), stop);
        await mediator.Send(new CountShelves(), stop);
        await mediator.Send(new PaintShelf("1"), stop);
        _ = mediator.CreateStream(new WatchShelves(), stop);
        await mediator.Publish(new ShelfMoved("1"), stop);
    }
}

public sealed record MoveShelf(string Id) : ICommand;

public sealed record CountShelves : IQuery<int>;

public sealed record PaintShelf(string Id) : IRequest<bool>;

public sealed record WatchShelves : IStreamQuery<string>;

public sealed record ShelfMoved(string Id) : INotification;

public sealed class MoveShelfHandler : ICommandHandler<MoveShelf>
{
    public ValueTask<Unit> Handle(MoveShelf command, CancellationToken stop)
    {
        File.Move("old.txt", "new.txt");
        return default;
    }
}

public sealed class CountShelvesHandler : IQueryHandler<CountShelves, int>
{
    public ValueTask<int> Handle(CountShelves query, CancellationToken stop)
    {
        File.ReadAllText("count.txt");
        return default;
    }
}

public sealed class PaintShelfHandler : IRequestHandler<PaintShelf, bool>
{
    public ValueTask<bool> Handle(PaintShelf request, CancellationToken stop)
    {
        File.WriteAllText("paint.txt", request.Id);
        return default;
    }
}

public sealed class WatchShelvesHandler : IStreamQueryHandler<WatchShelves, string>
{
    public async IAsyncEnumerable<string> Handle(WatchShelves query, [System.Runtime.CompilerServices.EnumeratorCancellation] CancellationToken stop)
    {
        await Task.CompletedTask;
        yield return File.ReadAllText("shelves.txt");
    }
}

public sealed class ShelfMovedHandler : INotificationHandler<ShelfMoved>
{
    public ValueTask Handle(ShelfMoved notification, CancellationToken stop)
    {
        File.AppendAllText("moved.txt", notification.Id);
        return default;
    }
}
