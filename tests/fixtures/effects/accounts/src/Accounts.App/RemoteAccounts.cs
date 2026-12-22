using System.Net;

namespace Accounts.App;

/// <summary>The remote service over HTTP. Every request goes through one method.</summary>
public sealed class RemoteAccounts(HttpClient http) : IRemoteAccounts
{
    public async Task<string?> FindAsync(string name, CancellationToken stop)
    {
        var path = "accounts/" + Uri.EscapeDataString(name);
        using var answer = await SendAsync(HttpMethod.Get, path, null, stop);
        return answer.StatusCode == HttpStatusCode.NotFound
            ? null
            : await answer.Content.ReadAsStringAsync(stop);
    }

    public async Task<Creation> CreateAsync(string name, CancellationToken stop)
    {
        try
        {
            using var answer = await SendAsync(HttpMethod.Post, "accounts", name, stop);
            return answer.StatusCode == HttpStatusCode.Conflict
                ? new Creation(null, true)
                : new Creation(await answer.Content.ReadAsStringAsync(stop), false);
        }
        catch (TaskCanceledException)
        {
            return new Creation(null, false);
        }
    }

    public async Task AuditAsync(string id, CancellationToken stop)
    {
        using var answer = await SendAsync(HttpMethod.Post, "audit", id, stop);
    }

    private async Task<HttpResponseMessage> SendAsync(
        HttpMethod method, string path, string? body, CancellationToken stop)
    {
        using var request = new HttpRequestMessage(method, path);
        if (body is not null)
        {
            request.Content = new StringContent(body);
        }

        return await http.SendAsync(request, stop);
    }
}
