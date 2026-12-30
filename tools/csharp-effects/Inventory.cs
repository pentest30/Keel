using System.Text.Encodings.Web;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace Keel.CSharpEffects;

/// <summary>What the reader found, as <c>docs/effects-format.md</c> describes it.</summary>
public sealed record Inventory(
    int Format,
    string Program,
    string Commit,
    IReadOnlyList<string> Entries,
    ReadScope Read,
    IReadOnlyList<DeclaredCall>? Declared,
    IReadOnlyList<Call> Calls,
    IReadOnlyList<Flow> Flows,
    IReadOnlyList<NotFollowed>? NotFollowed,
    IReadOnlyList<NotReached> NotReached)
{
    internal static readonly JsonSerializerOptions Options = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.SnakeCaseLower,
        DefaultIgnoreCondition = JsonIgnoreCondition.WhenWritingDefault,
        WriteIndented = true,
        NewLine = "\n",
        // The file is read by people: quotes and accents stay as they are in the code.
        Encoder = JavaScriptEncoder.UnsafeRelaxedJsonEscaping,
    };

    public string ToJson() => JsonSerializer.Serialize(this, Options) + "\n";
}

/// <summary>What was read, and what was seen and is only counted.</summary>
public sealed record ReadScope(
    [property: JsonIgnore(Condition = JsonIgnoreCondition.Never)] int Projects,
    [property: JsonIgnore(Condition = JsonIgnoreCondition.Never)] int Files,
    [property: JsonIgnore(Condition = JsonIgnoreCondition.Never)] int MethodsReached,
    [property: JsonIgnore(Condition = JsonIgnoreCondition.Never)] int Properties,
    [property: JsonIgnore(Condition = JsonIgnoreCondition.Never)] int Operators,
    [property: JsonIgnore(Condition = JsonIgnoreCondition.Never)] int CompileErrors,
    IReadOnlyList<string>? MissingReferences);

/// <summary>
/// One line of the inventory. <c>Form</c> is <c>entry</c>, <c>call</c>, <c>catch</c> or
/// <c>recursion</c>; <c>Id</c> is the path, <c>Place</c> the method that holds the call and the
/// call in it, the same for every path; <c>Callee</c> is what is called, or the exception caught;
/// <c>Overrides</c> the methods of base types that the callee overrides; <c>Request</c> the request
/// to another program that the callee is known to be; <c>Lock</c> the lock that it takes or gives back,
/// when its text does nothing else; <c>GivenTo</c> the places of the library calls that
/// receive the function this call is written in; <c>ReadElsewhere</c> says that the function it
/// runs is written where the caller hands it over; <c>Approximate</c> why the path may be wrong;
/// <c>Handled</c> says that the class that handles what a mediator is given is known and followed;
/// <c>LeadsTo</c> the methods that a person declares it to lead to; <c>Through</c> the places of
/// the declared calls that the path goes through.
/// </summary>
public sealed record Call(
    string Id,
    string Place,
    string Form,
    string? Callee,
    IReadOnlyList<string>? Overrides,
    string? Request,
    string? Lock,
    string Source,
    int Line,
    int? EndLine,
    string Quote,
    bool Loop,
    string? Unresolved,
    IReadOnlyList<string>? GivenTo,
    bool ReadElsewhere,
    string? Approximate,
    bool Handled,
    IReadOnlyList<string>? LeadsTo,
    IReadOnlyList<string>? Through);

/// <summary>Where a person declares that a call leads, on the paths that go through <c>From</c> when
/// it is given; <c>Stale</c> says why no call of the flow matches.</summary>
public sealed record DeclaredCall(string Place, string? From, IReadOnlyList<string> To, string Why, string? Stale);

/// <summary>A method that a call of the flow would run if a class existed for it, and why it is left out.</summary>
public sealed record NotFollowed(string Member, string Source, int Line, string Why);

/// <summary>A method no entry reaches, and what it calls outside.</summary>
public sealed record NotReached(string Member, string Source, int Line, IReadOnlyList<string> Callees);
