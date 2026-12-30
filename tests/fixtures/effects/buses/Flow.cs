using System.Net.Mail;
using System.Text.Json;
using MediatR;

namespace Buses;

// MediatR 8, where IMediator itself declares Send and Publish, and a bus written around it.
// Read, never run.
public sealed class Flow
{
    public async Task Sends(IMediator mediator)
    {
        await mediator.Send(new Open("1"));
        await mediator.Publish(new Opened("1"));
    }

    // Several commands through one bus: each leads to its own handler.
    public async Task Buys(ICommandBus bus, Pay pay)
    {
        await bus.SendAsync(new Reserve("1"));
        await bus.SendAsync(pay);
        File.WriteAllText("bought.txt", "1");
    }

    // A method on the way to the bus.
    public async Task Hurries(Desk desk)
    {
        await desk.NowAsync(new Reserve("2"));
        await desk.LaterAsync(new Pay("2"));
    }

    // Nothing here says which command it is: the handlers of all those that the flow builds.
    public async Task Relays(ICommandBus bus, ICommand<int> any)
    {
        await bus.SendAsync(any);
    }

    // Nothing that is known to write, and calls that nobody knows.
    public async Task Loses(IMediator mediator, SmtpClient mail, Stream page)
    {
        await JsonSerializer.DeserializeAsync<string>(page);
        page.Flush();
        await mail.SendMailAsync("a@example.invalid", "b@example.invalid", "", "");
        await mediator.Send(new Lose("1"));
    }
}

public sealed class Desk(ICommandBus bus)
{
    public Task<int> NowAsync(ICommand<int> command) => bus.SendAsync(command);

    public async Task LaterAsync<TCommand>(TCommand command)
        where TCommand : ICommand<int>
    {
        await bus.SendAsync(command);
    }
}
