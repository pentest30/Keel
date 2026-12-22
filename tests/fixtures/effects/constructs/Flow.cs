namespace Constructs;

// What a reader of C# can miss: calls no parenthesis shows, calls behind a type, a delegate or a
// loop. It is read, never run, and one call does not compile on purpose.
public sealed class Flow(IQueryable<string> rows, IStep<int> step, INobody nobody, Base worker)
{
    private static readonly Timer Clock = new(_ => { }, null, 0, 1000);

    private readonly FileStream _log = File.OpenRead("flow.log");

    private string Latest => File.ReadAllText("latest.txt");

    public void Run(Func<int> given, dynamic late)
    {
        foreach (var row in rows)
        {
            File.Delete(row);
        }

        IEnumerable<string> handed = rows.Where(r => r != "");
        var all = rows.ToList();
        step.Do(1);
        nobody.Knows();
        worker.Work();
        _ = Latest;
        Again(3);
        given();
        late.Send(1);
        all.ForEach(Remove);
        this.Missing();
        Inner();

        void Inner() => File.Delete("inner.txt");
    }

    private void Again(int n)
    {
        while (n-- > 0)
        {
            Once(n);
        }
    }

    private void Once(int n)
    {
        File.Delete("once.txt");
        Again(n);
    }

    private static void Remove(string path) => File.Delete(path);

    public void Catches()
    {
        try
        {
            using var held = new Held();
        }
        catch (IOException)
        {
            throw;
        }
        catch (FormatException e)
        {
            throw new InvalidOperationException("wrapped", e);
        }
        catch (TimeoutException) when (rows.Any())
        {
        }
        catch
        {
            if (rows.Any())
            {
                throw;
            }
        }
    }

    public void Shares()
    {
        lock (_log)
        {
            Remove("shared.txt");
        }
    }
}

public interface INobody
{
    void Knows();
}

public interface IStep<T>
{
    void Do(T value);
}

public sealed class NumberStep : IStep<int>
{
    void IStep<int>.Do(int value) => File.Delete("number.txt");
}

public sealed class TextStep : IStep<string>
{
    public void Do(string value) => File.Delete("text.txt");
}

public class Base
{
    public virtual void Work() => File.Delete("base.txt");
}

public sealed class Derived : Base
{
    public override void Work()
    {
        base.Work();
        File.Delete("derived.txt");
    }
}

public sealed class Held : IDisposable
{
    private readonly FileStream _file = File.OpenRead("held.txt");

    public void Dispose() => _file.Dispose();
}
