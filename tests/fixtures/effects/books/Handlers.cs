using MediatR;

namespace Books;

// The program's own names for the library's interfaces.
public interface IAsk<T> : IRequest<T>;

public interface IAskHandler<TAsk, T> : IRequestHandler<TAsk, T>
    where TAsk : IAsk<T>;

public sealed record Lend(string Id) : IAsk<string>;

public sealed record Stamp(string Id) : IRequest;

public sealed record GiveBack(string Id) : IRequest;

public sealed record Renew(string Id) : IRequest;

public sealed record Lose(string Id) : IRequest;

public sealed record Reserve(string Id) : IRequest;

public sealed record ListTitles : IStreamRequest<string>;

public sealed record Find<T>(string Id) : IRequest<string>;

// A handler that sends a request of its own.
public sealed class LendHandler(ISender sender) : IAskHandler<Lend, string>
{
    public async Task<string> Handle(Lend request, CancellationToken stop)
    {
        File.WriteAllText("lent.txt", request.Id);
        await sender.Send(new Stamp(request.Id), stop);
        return request.Id;
    }
}

// The class says nothing of Handle: its base does.
public sealed class StampHandler : Recorded<Stamp>
{
    protected override string Map(Stamp request) => File.ReadAllText("stamp.txt");
}

public abstract class Recorded<T> : IRequestHandler<T>
    where T : IRequest
{
    Task IRequestHandler<T>.Handle(T request, CancellationToken stop)
    {
        File.AppendAllText("log.txt", Map(request));
        return Task.CompletedTask;
    }

    protected abstract string Map(T request);
}

public sealed class GiveBackHandler : IRequestHandler<GiveBack>
{
    public Task Handle(GiveBack request, CancellationToken stop)
    {
        File.Delete("lent.txt");
        return Task.CompletedTask;
    }
}

public sealed class RenewAtDesk : IRequestHandler<Renew>
{
    public Task Handle(Renew request, CancellationToken stop)
    {
        File.WriteAllText("desk.txt", request.Id);
        return Task.CompletedTask;
    }
}

public sealed class RenewByPost : IRequestHandler<Renew>
{
    public Task Handle(Renew request, CancellationToken stop)
    {
        File.AppendAllText("post.txt", request.Id);
        return Task.CompletedTask;
    }
}

public sealed class ReserveHandler : IRequestHandler<Reserve>
{
    public Task Handle(Reserve request, CancellationToken stop)
    {
        File.Create("reserved.txt");
        return Task.CompletedTask;
    }
}

public sealed class ListTitlesHandler : IStreamRequestHandler<ListTitles, string>
{
    public async IAsyncEnumerable<string> Handle(ListTitles request, [System.Runtime.CompilerServices.EnumeratorCancellation] CancellationToken stop)
    {
        await Task.CompletedTask;
        yield return File.ReadAllText("titles.txt");
    }
}

public sealed class FindHandler<T> : IRequestHandler<Find<T>, string>
{
    public async Task<string> Handle(Find<T> request, CancellationToken stop)
    {
        await Task.CompletedTask;
        return File.ReadAllText("find.txt");
    }
}

// Runs around every request, if the program registers it.
public sealed class Timed<TRequest, TResponse> : IPipelineBehavior<TRequest, TResponse>
    where TRequest : notnull
{
    public async Task<TResponse> Handle(TRequest request, RequestHandlerDelegate<TResponse> next, CancellationToken stop)
    {
        File.AppendAllText("times.txt", "");
        return await next();
    }
}
