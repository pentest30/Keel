namespace Layers;

public sealed class Relay(IBus bus)
{
    public void Send(object payload)
    {
        dynamic late = payload;
        Deliver(late, "orders.txt");
        Choose(late);
        _ = new Note(late);
    }

    private void Deliver(dynamic payload, string topic) => bus.Publish(payload, topic);

    private static void Choose(string path) => File.Delete(path);

    private static void Choose(int number) => File.Delete("number.txt");
}

public interface IBus
{
    void Publish<T>(T message, string topic)
        where T : class;
}

public sealed class FileBus : IBus
{
    public void Publish<T>(T message, string topic)
        where T : class => File.AppendAllText(topic, "sent");
}

public sealed class Note
{
    public Note(string path) => File.Create(path);
}
