namespace Parcels;

// Calls whose code the reader cannot find by itself. Read, never run.
public sealed class Flow
{
    public async Task Calls(IParcelsApi parcels, ILabelsApi labels, IRatesApi rates)
    {
        await parcels.FindAsync("1");
        await parcels.RemoveAsync("1");
        await parcels.SearchAsync("late");
        await parcels.CountAsync();
        await parcels.PingAsync();
        await labels.PrintAsync();
        await rates.TodayAsync();
    }

    public async Task Arrives(Machines machines, Board board, Mail mail)
    {
        machines.Start(typeof(Sorter));
        await board.AnnounceAsync(new Arrived("1"));
        machines.Stop(typeof(Sorter));
        await mail.HearAsync(new Arrived("2"));
    }
}
