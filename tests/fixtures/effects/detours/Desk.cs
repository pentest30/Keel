namespace Detours;

// The ways through a method that are less straight than those of the trips program. The expected
// answers are in detours.expected.json, written by hand.
public sealed class Desk
{
    public void Breaks(int n)
    {
        while (true)
        {
            try
            {
                Ink.A();
                if (n > 3)
                {
                    break;
                }

                Ink.B();
            }
            finally
            {
                Ink.C();
            }
        }

        Ink.D();
    }

    public void Closes(bool early)
    {
        using var note = new Note();
        Ink.A();
        if (early)
        {
            return;
        }

        Ink.B();
    }

    public Task Returns()
    {
        try
        {
            return Ink.AAsync();
        }
        finally
        {
            Ink.B();
        }
    }

    // Refused.
    public void Jumps(int n)
    {
        again:
        Ink.A();
        if (n-- > 0)
        {
            goto again;
        }

        Ink.B();
    }

    // Refused.
    public void Falls(int n)
    {
        Down(n);

        void Down(int left)
        {
            Ink.A();
            if (left > 0)
            {
                Down(left - 1);
            }

            Ink.B();
        }
    }

    public void Rings()
    {
        Ring();
        Ink.B();
    }

    private async void Ring() => await Ink.AAsync();

    public async Task Gathers()
    {
        var first = Ink.AAsync();
        var second = Ink.BAsync();
        Ink.C();
        await Task.WhenAll(first, second);
        Ink.D();
    }

    // The loop may leave before the sequence is over.
    public void Peeks()
    {
        foreach (var n in Numbers())
        {
            if (n > 1)
            {
                break;
            }

            Ink.B();
        }

        Ink.C();
    }

    private static IEnumerable<int> Numbers()
    {
        Ink.A();
        yield return 1;
        yield return 2;
    }

    public async Task Picks(string kind)
    {
        await (kind switch { "a" => Ink.AAsync(), "b" => Ink.BAsync(), _ => Task.CompletedTask });
        Ink.C();
    }

    public void Retries(int left)
    {
        do
        {
            try
            {
                Ink.A();
                return;
            }
            catch (IOException) when (left > 0)
            {
                Ink.B();
            }
        }
        while (left-- > 0);

        Ink.C();
    }

    public void Nests()
    {
        try
        {
            try
            {
                Ink.A();
            }
            finally
            {
                Ink.B();
            }
        }
        catch (Exception)
        {
            Ink.C();
        }

        Ink.D();
    }

    public void Names(Slip slip)
    {
        Ink.A();
        var title = slip.Title + slip.Owner;
        Ink.B();
        var size = slip.Size;
        Ink.C();
    }
}
