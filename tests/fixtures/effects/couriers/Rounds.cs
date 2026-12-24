namespace Couriers;

public sealed class Rounds
{
    // Two methods that only call each other: nothing says that they leave the code, nor hides them.
    public int Down(int n) => n == 0 ? 0 : Up(n - 1);

    // Nothing to tell, here and in what it calls.
    public int Plain() => Half(6);

    private int Up(int n) => Down(n);

    private static int Half(int n) => n / 2;
}

public interface IPost
{
    Task SendAsync(string text);
}

// The next one is given by the program that starts it: the only class read is this one.
public sealed class Noted(IPost next) : IPost
{
    public Task SendAsync(string text) => next.SendAsync(text);
}
