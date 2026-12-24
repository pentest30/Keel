using System.CodeDom.Compiler;
using System.Diagnostics;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.Logging;

namespace Plots;

// As a tool writes a client: the calls to a part that nobody wrote are not compiled.
[DebuggerStepThrough]
[GeneratedCode("a tool", "1.0")]
public partial class Client
{
    public Client() => Configure("desk");

    static partial void Configure(string name);
}

// A generator may be told by the class what to write: this part is not lost.
[AttributeUsage(AttributeTargets.Class)]
public sealed class ShownAttribute : Attribute;

[Shown]
public partial class Sign
{
    public Sign() => Changed();

    partial void Changed();
}

// What runs a function, and what only says something.
public sealed partial class Calls(Garden garden, Journal journal, ILogger<Calls> log, Func<Task> kept)
{
    // The generator that writes its body is not run here: it is not lost.
    [LoggerMessage(Level = LogLevel.Information, Message = "{Name} opened")]
    static partial void Opened(ILogger log, string name);

    public async Task Opens(string name, CancellationToken stop)
    {
        _ = new Client();
        _ = new Sign();
        Opened(log, name);
        log.LogInformation("{Name}", name);
        Console.WriteLine(name);
        garden.ChangeTracker.Clear();
        await garden.Plots.AddAsync(new Plot { Name = name }, stop);
        await garden.SaveChangesAsync(stop);
    }

    // The function is written here: what it does is told here.
    public async Task Saves(string name, CancellationToken stop)
    {
        await garden.Database.CreateExecutionStrategy().ExecuteAsync(() => journal.NoteAsync(name, stop));
        await RunAsync(() => journal.CloseAsync(name, stop));
    }

    // The function comes from elsewhere: nobody knows what it writes.
    public async Task Hands(string name, System.Reflection.MethodInfo how, CancellationToken stop)
    {
        await garden.Database.CreateExecutionStrategy().ExecuteAsync(kept);
        await RunAsync(kept);
        how.Invoke(this, [name]);
        await journal.NoteAsync(name, stop);
    }

    private async Task RunAsync(Func<Task> work)
    {
        await garden.Database.CreateExecutionStrategy().ExecuteAsync(work);
        await work();
    }
}
