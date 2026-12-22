using MediatR;

namespace Layers;

// What the layers share. A body in an abstract class runs only if a concrete class derives from it.
public interface IUnit
{
    void Save();
}

public abstract class UnitOf<T> : IUnit
{
    public void Save()
    {
        File.ReadAllText("before.txt");
        File.WriteAllText("unit.txt", "");
    }
}

public abstract class TenantUnit : IUnit
{
    public void Save() => File.WriteAllText("tenant.txt", "");
}

public interface IAudit
{
    void Write();
}

public abstract class FileAudit : IAudit
{
    public void Write() => File.AppendAllText("audit.txt", "");
}

public abstract class Gate
{
    public virtual void Open() => File.Delete("gate.txt");

    public void Close() => File.Create("gate.txt");
}

public abstract class Tee : StringWriter
{
    public override void WriteLine(string? value) => File.AppendAllText("tee.txt", value);
}

public interface IDomainEvent : INotification;

// The handler a mediator finds is a class that derives from this one: it says nothing of Handle.
public abstract class EventHandlerOf<T> : INotificationHandler<T>
    where T : IDomainEvent
{
    Task INotificationHandler<T>.Handle(T notification, CancellationToken stop)
    {
        File.AppendAllText("outbox.txt", Map(notification));
        After(notification);
        return Task.CompletedTask;
    }

    protected abstract string Map(T notification);

    protected virtual void After(T notification) => File.Delete("after.txt");
}
