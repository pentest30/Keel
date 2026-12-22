namespace Accounts;

/// <summary>What the remote service answered to a creation: an identifier, a conflict, or nothing.</summary>
public sealed record Creation(string? Id, bool Conflict);

public interface IRemoteAccounts
{
    Task<string?> FindAsync(string name, CancellationToken stop);
    Task<Creation> CreateAsync(string name, CancellationToken stop);
    Task AuditAsync(string id, CancellationToken stop);
}

public interface IAccountStore
{
    Task<bool> SaveAsync(string id, CancellationToken stop);
}

public interface ICounters
{
    void Add(string name);
}
