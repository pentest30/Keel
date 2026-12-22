using Polly;

namespace Layers;

public sealed class Steps(ResiliencePipeline pipeline)
{
    public async Task RunAsync(string name, Func<CancellationToken, Task> action, CancellationToken stop)
    {
        await pipeline.ExecuteAsync(async token => await action(token), stop);
        File.WriteAllText("step.txt", name);
    }

    public Task AgainAsync(Func<CancellationToken, Task> action, CancellationToken stop) =>
        RunAsync("again", action, stop);

    public async Task OnceAsync(Func<CancellationToken, Task> action, CancellationToken stop) =>
        await action(stop);
}

public interface IShop
{
    Task OrderAsync(CancellationToken stop);

    Task BillAsync(CancellationToken stop);
}

public sealed class HttpShop(HttpClient http) : IShop
{
    public Task OrderAsync(CancellationToken stop) => http.PostAsync("order", null, stop);

    public Task BillAsync(CancellationToken stop) => http.GetAsync("bill", stop);
}
