namespace Detours;

// Each of these writes once.
public static class Ink
{
    public static void A() => File.WriteAllText("a.txt", "");

    public static void B() => File.WriteAllText("b.txt", "");

    public static void C() => File.WriteAllText("c.txt", "");

    public static void D() => File.WriteAllText("d.txt", "");

    public static Task AAsync() => File.WriteAllTextAsync("a.txt", "");

    public static Task BAsync() => File.WriteAllTextAsync("b.txt", "");
}

// Reading `Title` runs no code. Reading `Size` runs this one, which may throw.
public sealed record Slip(string Title)
{
    public string Owner { get; init; } = "";

    public int Size => int.Parse(Title);
}

public sealed class Note : IDisposable
{
    public void Dispose() => File.WriteAllText("note.txt", "");
}
