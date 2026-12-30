using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.Caching.Distributed;
using Microsoft.Extensions.Caching.Memory;
using StackExchange.Redis;

namespace Stocks;

public sealed class Shop(DbContextOptions<Shop> options) : DbContext(options);

// What a cache shared by several programs keeps, and what only looks like a write. Read, never run.
public sealed class Desk(Shop shop, IDatabase redis, IDistributedCache shared, IMemoryCache own)
{
    private const string Lock = "SELECT pg_advisory_xact_lock({0})";

    // The stock left is in Redis: it stays when the program stops. The program's own cache does not.
    public async Task Reserves(string name, CancellationToken stop)
    {
        var left = await redis.StringGetAsync(name);
        own.Set(name, left);
        await redis.StringDecrementAsync(name);
        own.Remove(name);
        await shop.SaveChangesAsync(stop);
        await shared.GetStringAsync(name, stop);
        await shared.RemoveAsync(name, stop);
    }

    // Only reads of the shared caches, before one write.
    public async Task Looks(string name, CancellationToken stop)
    {
        await redis.KeyExistsAsync(name);
        await redis.SetMembersAsync(name);
        await redis.HashGetAllAsync(name);
        await shared.GetAsync(name, stop);
        await shop.SaveChangesAsync(stop);
    }

    // A text that only takes or gives back a lock keeps nothing.
    public async Task Locks(long key, string name, CancellationToken stop)
    {
        await shop.Database.ExecuteSqlRawAsync(Lock, [key], stop);
        await shop.Database.ExecuteSqlAsync($"select pg_try_advisory_xact_lock(hashtext({name}), 1);", stop);
        await shop.Database.ExecuteSqlRawAsync("EXEC sp_getapplock @Resource = {0}, @LockMode = 'Exclusive'", [name], stop);
        await shop.SaveChangesAsync(stop);
        await shop.Database.ExecuteSqlRawAsync("SELECT pg_advisory_unlock({0})", [key], stop);
    }

    // In doubt, a write: another function, a second statement, a text put together.
    public async Task Doubts(long key, string table, CancellationToken stop)
    {
        await shop.Database.ExecuteSqlRawAsync("SELECT close_day({0})", [key], stop);
        await shop.Database.ExecuteSqlRawAsync("SELECT pg_advisory_xact_lock({0}); UPDATE stock SET kept = 0", [key], stop);
        await shop.Database.ExecuteSqlRawAsync("SELECT pg_advisory_xact_lock(close_day({0}))", [key], stop);
        await shop.Database.ExecuteSqlRawAsync("SELECT pg_advisory_xact_lock(" + table + ")", stop);
        await shop.Database.ExecuteSqlRawAsync($"SELECT pg_advisory_xact_lock({table})", stop);
    }
}
