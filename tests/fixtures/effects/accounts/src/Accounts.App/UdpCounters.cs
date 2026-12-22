using System.Net.Sockets;
using System.Text;

namespace Accounts.App;

/// <summary>Counters sent over UDP: a call the catalogue of effects does not know.</summary>
public sealed class UdpCounters(UdpClient udp) : ICounters
{
    public void Add(string name)
    {
        var line = Encoding.UTF8.GetBytes(name + ":1|c");
        udp.Send(line, line.Length);
    }
}
