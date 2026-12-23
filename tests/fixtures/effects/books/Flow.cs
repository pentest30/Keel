using MediatR;

namespace Books;

// Requests that a mediator takes to the class that handles them. Read, never run.
public sealed class Flow
{
    // The type of the request is known where it is sent.
    public async Task Asks(ISender sender, IMediator mediator, MediatR.Mediator direct, CancellationToken stop)
    {
        await sender.Send(new Lend("1"), stop);
        var back = new GiveBack("1");
        await mediator.Send(back, stop);
        await direct.Send(new GiveBack("2"), stop);
        await sender.Send((object)new Lend("2"), stop);
        _ = mediator.CreateStream(new ListTitles(), stop);
        await sender.Send(new Find<Flow>("1"), stop);
    }

    // What can only be guessed, or not followed.
    public async Task Doubts(Desk desk, ISender sender, CancellationToken stop)
    {
        await desk.AskAsync(new Renew("1"), stop);
        await sender.Send(new Renew("2"), stop);
        await sender.Send(new Lose("1"), stop);
        await sender.Send(Activator.CreateInstance(typeof(Lend), "3")!, stop);
    }
}

public sealed class Desk(ISender sender)
{
    public Task AskAsync(IRequest request, CancellationToken stop) => sender.Send(request, stop);
}
