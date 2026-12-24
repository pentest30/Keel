using System.ServiceModel;

namespace Couriers;

[ServiceContract]
public interface IOrders
{
    [OperationContract]
    Task<string> CreateAsync(string name);

    [OperationContract]
    Task<string> FindAsync(string name);
}

// Each call of the contract is sent by the channel, whose class no code holds.
public class OrdersClient : ClientBase<IOrders>, IOrders
{
    Task<string> IOrders.CreateAsync(string name) => base.Channel.CreateAsync(name);

    public Task<string> CreateAsync(int id) => ((IOrders)this).CreateAsync(id > 0 ? "some" : "none");

    public Task<string> FindAsync(string name)
    {
        return Channel.FindAsync(name);
    }
}

[ServiceContract]
public interface IStock
{
    [OperationContract]
    Task TakeAsync(string name);

    [OperationContract]
    Task PutAsync(string name);

    [OperationContract]
    Task CountAsync();
}

// A class of the code implements the contract too: a proxy never leads to it.
public sealed class StoredStock : IStock
{
    public Task TakeAsync(string name) => File.WriteAllTextAsync("taken.txt", name);

    public Task PutAsync(string name) => File.WriteAllTextAsync("put.txt", name);

    public Task CountAsync() => File.ReadAllTextAsync("count.txt");
}

public sealed class Depot(ChannelFactory<IStock> factory, bool remote)
{
    private readonly IStock _kept = factory.CreateChannel();
    private readonly IStock _either = remote ? factory.CreateChannel() : new StoredStock();

    private IStock Fresh => factory.CreateChannel();

    public async Task TakeAsync(string name)
    {
        var stock = factory.CreateChannel();
        await stock.TakeAsync(name);
    }

    public Task PutAsync(string name) => _kept.PutAsync(name);

    public Task CountAsync() => Fresh.CountAsync();

    public Task KeepAsync(string name) => _either.PutAsync(name);
}

// A contract that no class read implements: only a proxy can.
[ServiceContract]
public interface IRates
{
    [OperationContract]
    Task TodayAsync();
}
