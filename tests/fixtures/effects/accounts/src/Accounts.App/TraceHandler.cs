namespace Accounts.App;

/// <summary>Writes a line per request. The HTTP client calls it; no line of the flow does.</summary>
public sealed class TraceHandler : DelegatingHandler
{
    protected override async Task<HttpResponseMessage> SendAsync(
        HttpRequestMessage request, CancellationToken stop)
    {
        await File.AppendAllTextAsync("requests.log", request.Method + "\n", stop);
        return await base.SendAsync(request, stop);
    }
}
