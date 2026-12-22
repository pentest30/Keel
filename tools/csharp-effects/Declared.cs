using System.Text.Json;
using System.Text.Json.Serialization;
using Microsoft.CodeAnalysis;

namespace Keel.CSharpEffects;

/// <summary>
/// Where the calls that the reader cannot follow lead, as a person declares it in a file
/// (docs/effects-format.md). It adds paths and takes nothing away: the call stays listed.
/// </summary>
public sealed class Declared
{
    private static readonly JsonSerializerOptions Options = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.SnakeCaseLower,
        UnmappedMemberHandling = JsonUnmappedMemberHandling.Disallow,
        AllowDuplicateProperties = false,
        RespectNullableAnnotations = true,
        RespectRequiredConstructorParameters = true,
    };

    private readonly Code _code;
    private readonly List<Lead> _leads = [];
    private readonly ILookup<string, Lead> _at;
    private readonly HashSet<string> _callers;

    private sealed record RawFile(int Format, IReadOnlyList<RawCall> Calls, JsonElement? Note = null);

    private sealed record RawCall(
        string Place, string Quote, IReadOnlyList<string> To, string Why, string? From = null, JsonElement? Note = null);

    // One declaration. It is stale until a call of the flow matches it.
    private sealed class Lead(RawCall raw, IMethodSymbol? from, IReadOnlyList<IMethodSymbol> to)
    {
        public RawCall Raw { get; } = raw;

        public IMethodSymbol? From { get; } = from;

        public IReadOnlyList<IMethodSymbol> To { get; } = to;

        public string? Stale { get; set; } = "no call listed from these entries has this place";
    }

    /// <summary>Nothing declared.</summary>
    public Declared(Code code)
        : this(code, [])
    {
    }

    private Declared(Code code, IEnumerable<Lead> leads)
    {
        _code = code;
        _leads.AddRange(leads);
        _at = _leads.ToLookup(l => l.Raw.Place);
        _callers = [.. _leads.Select(l => l.From).OfType<IMethodSymbol>().Select(Code.Key)];
    }

    /// <summary>The declarations of a file. What it names must be in the code.</summary>
    public static Declared Read(string file, Code code)
    {
        RawFile raw;
        try
        {
            raw = JsonSerializer.Deserialize<RawFile>(File.ReadAllText(file), Options)
                ?? throw new InputError($"{file}: null is not a file of declared calls");
        }
        catch (Exception e) when (e is JsonException or IOException or UnauthorizedAccessException)
        {
            throw new InputError($"{file}: {e.Message}");
        }

        if (raw.Format != 1)
        {
            throw new InputError($"{file}: format: {raw.Format} is not 1");
        }

        IMethodSymbol Find(string at, string name)
        {
            try
            {
                return code.Find(name);
            }
            catch (InputError e)
            {
                throw new InputError($"{file}: {at}: {e.Message}");
            }
        }

        var leads = new List<Lead>();
        foreach (var (i, call) in raw.Calls.Index())
        {
            var at = $"calls[{i}]";
            var from = call.From is { } f ? Find($"{at}.from", f) : null;
            var to = call.To.Select((name, j) => Find($"{at}.to[{j}]", name)).ToList();
            var wrong =
                to.Count == 0 ? ".to: no method given"
                : to.DistinctBy(Code.Key).Count() < to.Count ? ".to: a method is given twice"
                : string.IsNullOrWhiteSpace(call.Why) ? ".why: no reason given"
                : leads.Any(l => l.Raw.Place == call.Place && Same(l.From, from)) ? $": declared twice: {call.Place}"
                : null;
            if (wrong is not null)
            {
                throw new InputError($"{file}: {at}{wrong}");
            }

            leads.Add(new Lead(call, from, [.. to.OrderBy(code.NameOf, StringComparer.Ordinal)]));
        }

        return new Declared(code, leads);
    }

    private static bool Same(IMethodSymbol? a, IMethodSymbol? b) =>
        a is null || b is null ? a is null && b is null : Code.Key(a) == Code.Key(b);

    /// <summary>Whether a declaration holds only on the paths that go through this method.</summary>
    public bool IsCaller(string key) => _callers.Contains(key);

    /// <summary>
    /// The site, then the methods it is declared to lead to on a path that goes through
    /// <paramref name="callers"/>. Their hop comes after the call's: the hops of the body stay
    /// the same, declared or not.
    /// </summary>
    public IEnumerable<(Site Site, string Hop)> Expand(
        Site site, string hop, string place, IReadOnlyList<string> callers, Func<Site, string> quote)
    {
        if (site.Follow is not null || site.Form != "call" || !_at.Contains(place))
        {
            return [(site, hop)];
        }

        var now = quote(site);
        var to = new Dictionary<string, IMethodSymbol>();
        foreach (var lead in _at[place])
        {
            var why =
                lead.Raw.Quote != now ? $"the call reads otherwise now: {now}"
                : lead.From is { } from && !callers.Contains(Code.Key(from)) ? $"no path to this call goes through {_code.NameOf(from)}"
                : null;
            lead.Stale = lead.Stale is null ? null : why;
            foreach (var m in why is null ? lead.To : [])
            {
                to.TryAdd(_code.NameOf(m), m);
            }
        }

        if (to.Count == 0)
        {
            return [(site, hop)];
        }

        var names = to.Keys.Order(StringComparer.Ordinal).ToList();
        var counts = new Dictionary<string, int>();
        return names.Select(n => to[n]).Select(m =>
        {
            var name = Names.Short(m);
            var step = site with
            {
                Name = name,
                Form = "follow",
                Callee = Names.Full(m),
                Overrides = null,
                Follow = Code.Key(m),
                Unresolved = null,
                Request = null,
                Runs = null,
                Message = null,
                Approximate = null,
                DeclaredAt = place,
            };
            return (step, $"{hop} > {name}#{counts[name] = counts.GetValueOrDefault(name) + 1}");
        }).Prepend((site with { LeadsTo = names }, hop)).ToList();
    }

    /// <summary>The declarations as the inventory keeps them, with why one matches nothing.</summary>
    public IReadOnlyList<DeclaredCall>? Calls() =>
        _leads.Count == 0
            ? null
            : [.. _leads.Select(l => new DeclaredCall(
                l.Raw.Place, l.From is { } f ? _code.NameOf(f) : null, [.. l.To.Select(_code.NameOf)], l.Raw.Why, l.Stale))];
}
