using Microsoft.EntityFrameworkCore;

namespace Plots;

public sealed class Plot
{
    public Guid Id { get; set; }

    public required string Name { get; set; }

    public int Size { get; set; }

    public bool Closed { get; set; }

    public bool Held { get; set; }
}

public sealed class Garden(DbContextOptions<Garden> options) : DbContext(options)
{
    public DbSet<Plot> Plots => Set<Plot>();
}

public sealed class Journal
{
    public Task NoteAsync(string text, CancellationToken stop) => File.AppendAllTextAsync("notes.txt", text, stop);

    public Task CloseAsync(string text, CancellationToken stop) => File.WriteAllTextAsync("closed.txt", text, stop);
}

// Three classes for one call, and each writes.
public interface IUnit
{
    Task SaveAsync(CancellationToken stop);
}

public sealed class Seeds(Garden garden) : IUnit
{
    public Task SaveAsync(CancellationToken stop) => garden.SaveChangesAsync(stop);
}

public sealed class Tools(Garden garden) : IUnit
{
    public Task SaveAsync(CancellationToken stop) => garden.SaveChangesAsync(stop);
}

// This one may fail once it has written.
public sealed class Water(Garden garden, HttpClient http) : IUnit
{
    public async Task SaveAsync(CancellationToken stop)
    {
        await garden.SaveChangesAsync(stop);
        await http.GetAsync("https://water.example/level", stop);
    }
}

// Three classes for one call, and one keeps nothing.
public interface IBell
{
    Task RingAsync(string name, CancellationToken stop);
}

public sealed class Paper : IBell
{
    public Task RingAsync(string name, CancellationToken stop) => File.AppendAllTextAsync("bell.txt", name, stop);
}

public sealed class Radio(HttpClient http) : IBell
{
    public Task RingAsync(string name, CancellationToken stop) => http.PostAsync("https://radio.example/ring", null, stop);
}

public sealed class Silence : IBell
{
    public Task RingAsync(string name, CancellationToken stop) => Task.CompletedTask;
}
