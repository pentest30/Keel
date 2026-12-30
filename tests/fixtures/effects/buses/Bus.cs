using MediatR;

namespace Buses;

public interface ICommand<out T> : IRequest<T>;

public interface ICommandBus
{
    Task<T> SendAsync<T>(ICommand<T> command);
}

public sealed class CommandBus(IMediator mediator) : ICommandBus
{
    private readonly IMediator _mediator = mediator;

    public Task<T> SendAsync<T>(ICommand<T> c) => _mediator.Send(c);
}

public sealed record Open(string Id) : IRequest;

public sealed record Opened(string Id) : INotification;

public sealed record Reserve(string Id) : ICommand<int>;

public sealed record Pay(string Id) : ICommand<int>;

public sealed record Note(string Id) : ICommand<string>;

public sealed record Lose(string Id) : IRequest;

// The library's class implements the interface, and calls the Handle written here.
public sealed class OpenHandler : AsyncRequestHandler<Open>
{
    protected override Task Handle(Open request, CancellationToken stop) =>
        File.WriteAllTextAsync("open.txt", request.Id, stop);
}

public sealed class OpenedHandler : INotificationHandler<Opened>
{
    public Task Handle(Opened notification, CancellationToken stop) =>
        File.AppendAllTextAsync("opened.txt", notification.Id, stop);
}

public sealed class OpenedBell : NotificationHandler<Opened>
{
    protected override void Handle(Opened notification) => File.AppendAllText("bell.txt", notification.Id);
}

// A handler that sends a command of its own on the same bus.
public sealed class ReserveHandler(ICommandBus bus) : IRequestHandler<Reserve, int>
{
    public async Task<int> Handle(Reserve request, CancellationToken stop)
    {
        File.WriteAllText("reserve.txt", request.Id);
        await bus.SendAsync(new Note(request.Id));
        return 1;
    }
}

public sealed class PayHandler : RequestHandler<Pay, int>
{
    protected override int Handle(Pay request)
    {
        File.WriteAllText("pay.txt", request.Id);
        return 1;
    }
}

public sealed class NoteHandler : IRequestHandler<Note, string>
{
    public async Task<string> Handle(Note request, CancellationToken stop)
    {
        await Task.CompletedTask;
        File.AppendAllText("notes.txt", request.Id);
        return request.Id;
    }
}
