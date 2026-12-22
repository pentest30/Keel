using Refit;

namespace Parcels;

public static class Routes
{
    public const string Parcel = "/parcels/{id}";
}

// Refit generates the class that sends these requests: no code here does.
public interface IParcelsApi
{
    [Get("/parcels/{id}")]
    Task<string> FindAsync(string id);

    [Delete(Routes.Parcel)]
    Task RemoveAsync(string id);

    [Search("/parcels")]
    Task<string> SearchAsync(string text);

    [Head("")]
    Task CountAsync();

    // No attribute: nothing says that it is a request.
    Task PingAsync();
}

// An attribute of the code that Refit takes for a request.
public sealed class SearchAttribute(string path) : HttpMethodAttribute(path)
{
    public override HttpMethod Method => new("SEARCH");
}

// Named like a client, with an attribute that has the name of Refit's and is not one.
public interface ILabelsApi
{
    [Notes.Get("/labels")]
    Task PrintAsync();
}

// A client that a class of the code implements too: which one runs is not known here.
public interface IRatesApi
{
    [Get("/rates")]
    Task<string> TodayAsync();
}

public sealed class StoredRates : IRatesApi
{
    public Task<string> TodayAsync() => File.ReadAllTextAsync("rates.txt");
}

public sealed class Forgotten(IParcelsApi parcels)
{
    public Task ClearAsync() => parcels.RemoveAsync("1");
}
