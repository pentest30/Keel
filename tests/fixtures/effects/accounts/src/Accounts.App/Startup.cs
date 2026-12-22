using System.Data.Common;
using System.Net.Sockets;

namespace Accounts.App;

public static class Startup
{
    public static AccountHandler Build(Uri remote, DbDataSource database, UdpClient udp)
    {
        var trace = new TraceHandler { InnerHandler = new HttpClientHandler() };
        var http = new HttpClient(trace) { BaseAddress = remote };
        return new AccountHandler(
            new RemoteAccounts(http), new AccountStore(database), new UdpCounters(udp));
    }
}
