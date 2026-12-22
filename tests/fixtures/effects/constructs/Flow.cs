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

    public void Borrows<T>(TextWriter trace, IProgress<int> progress, System.Timers.Timer timer)
        where T : new()
    {
        trace.WriteLine("one");
        progress.Report(1);
        timer.Elapsed += OnTick;
        _shared[1] = _shared[0];
        _ = new T();
        _ = trace.ToString();
        _ = new FileTrace();
    }

    public async Task Walks(Rows rows, Sequence sequence, Iterated iterated, IScope scope, IElsewhere elsewhere)
    {
        foreach (var row in rows)
        {
            File.Delete("row.txt");
        }

        foreach (var n in sequence)
        {
        }

        foreach (var n in iterated)
        {
        }

        using var quiet = new Quiet();
        await using var later = new Later();
        using (scope)
        {
        }

        foreach (var row in elsewhere)
        {
        }
    }

    private readonly System.Collections.Concurrent.ConcurrentDictionary<int, int> _shared = new();

    private static void OnTick(object? sender, System.Timers.ElapsedEventArgs e) => File.Delete("tick.txt");
}

public sealed class FileTrace : StringWriter
{
    public override void WriteLine(string? value) => File.AppendAllText("trace.txt", value);

    public override string ToString() => File.ReadAllText("trace.txt");
}

public sealed class FileProgress : IProgress<int>
{
    public void Report(int value) => File.WriteAllText("progress.txt", "");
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

// Enumerators written by hand: each turn of a `foreach` runs the code in them.
public sealed class Rows
{
    public RowEnumerator GetEnumerator() => new();
}

public sealed class RowEnumerator : IDisposable
{
    public string Current => File.ReadAllText("current.txt");

    public bool MoveNext() => File.Exists("next.txt");

    void IDisposable.Dispose() => File.Delete("rows.txt");
}

// No class of the code implements it, but the enumerator is known.
public interface IElsewhere
{
    RowEnumerator GetEnumerator();
}

public sealed class Sequence : IEnumerable<int>
{
    public IEnumerator<int> GetEnumerator() => new Numbers();

    System.Collections.IEnumerator System.Collections.IEnumerable.GetEnumerator() => GetEnumerator();
}

public sealed class Numbers : IEnumerator<int>
{
    public int Current => 0;

    object System.Collections.IEnumerator.Current => Current;

    public bool MoveNext() => File.Exists("numbers.txt");

    public void Reset()
    {
    }

    public void Dispose() => File.Delete("numbers.txt");
}

public sealed class Texts : IEnumerator<string>
{
    public string Current => "";

    object System.Collections.IEnumerator.Current => Current;

    public bool MoveNext() => File.Exists("texts.txt");

    public void Reset()
    {
    }

    public void Dispose()
    {
    }
}

public sealed class Iterated : IEnumerable<int>
{
    IEnumerator<int> IEnumerable<int>.GetEnumerator()
    {
        yield return File.ReadAllText("iterated.txt").Length;
    }

    System.Collections.IEnumerator System.Collections.IEnumerable.GetEnumerator() => null!;
}

// `using` runs the interface's method, even when a public one has the same name.
public sealed class Quiet : IDisposable
{
    public void Dispose() => File.Delete("not-this-one.txt");

    void IDisposable.Dispose() => File.Create("quiet.txt");
}

public sealed class Later : IAsyncDisposable
{
    ValueTask IAsyncDisposable.DisposeAsync()
    {
        File.Delete("later.txt");
        return default;
    }
}

public interface IScope : IDisposable;

public sealed class FileScope : IScope
{
    void IDisposable.Dispose() => File.Delete("scope.txt");
}
