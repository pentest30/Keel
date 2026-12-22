namespace Accounts;

/// <summary>Creates an account at the remote service, once, and saves its identifier.</summary>
public sealed class AccountHandler(IRemoteAccounts remote, IAccountStore store, ICounters counters)
{
    public async Task<string> CreateAsync(string name, CancellationToken stop)
    {
        var id = await remote.FindAsync(name, stop);
        if (id is null)
        {
            var answer = await remote.CreateAsync(name, stop);
            if (answer.Conflict)
            {
                return "CONFLICT";
            }

            // No answer: the account may exist. Read again, never create twice.
            id = answer.Id ?? await remote.FindAsync(name, stop);
            if (id is null)
            {
                return "UNKNOWN";
            }
        }

        if (!await store.SaveAsync(id, stop))
        {
            return "SAVE_FAILED";
        }

        await remote.AuditAsync(id, stop);
        counters.Add("accounts.created");
        return "OK";
    }
}
