using Microsoft.CodeAnalysis;

namespace Keel.CSharpEffects;

/// <summary>
/// The handlers that MediatR runs for an event. No call of the code names them: they are the
/// classes that handle the event's type, or a type it derives from.
/// </summary>
public sealed class Mediator
{
    private readonly List<(INamedTypeSymbol Class, ITypeSymbol Handles, IMethodSymbol Method)> _handlers = [];

    public Mediator(Code code)
    {
        foreach (var type in code.AllTypes.Where(t => t is { TypeKind: TypeKind.Class, IsAbstract: false }))
        {
            foreach (var i in type.AllInterfaces.Where(i => Names.FullType(i) == "MediatR.INotificationHandler"))
            {
                if (i.GetMembers("Handle").FirstOrDefault() is { } handle
                    && type.FindImplementationForInterfaceMember(handle) is IMethodSymbol found && code.InCode(found))
                {
                    _handlers.Add((type, i.TypeArguments[0], Code.Definition(found)));
                }
            }
        }

        _handlers.Sort((a, b) => string.CompareOrdinal(a.Class.ToDisplayString(), b.Class.ToDisplayString()));
    }

    public static bool Sends(IMethodSymbol m) => Names.Full(m) is "MediatR.IPublisher.Publish" or "MediatR.Mediator.Publish";

    public static bool IsEvent(INamedTypeSymbol t) =>
        !t.IsAbstract && t.AllInterfaces.Any(i => Names.FullType(i) == "MediatR.INotification");

    /// <summary>
    /// The site that sends an event, and one to follow for each handler. When the type of the
    /// event is not known there, its handlers are those of the events the flow builds.
    /// </summary>
    public IEnumerable<Site> Expand(Site site, IEnumerable<INamedTypeSymbol> built)
    {
        if (site.Event is not { } sent)
        {
            return [site];
        }

        if (sent.ByReflection)
        {
            return [site with { Approximate = "the event is built by reflection: its handlers are not followed" }];
        }

        var known = sent.Type is INamedTypeSymbol { TypeKind: TypeKind.Class or TypeKind.Struct, IsAbstract: false, SpecialType: SpecialType.None };
        var certain = known ? Of((INamedTypeSymbol)sent.Type).ToList() : [];
        // Each handler once, with the events that lead to it.
        var maybe = built.Where(e => MayBe(e, sent.Type)).ToList();
        var guessed = maybe
            .SelectMany(e => Of(e).Select(h => (Handler: h, Event: Names.Type(e))))
            .Where(g => !certain.Contains(g.Handler))
            .GroupBy(g => g.Handler, g => g.Event)
            .OrderBy(g => _handlers.IndexOf(g.Key))
            .ToList();
        var type = Names.Type(sent.Type);
        string Sent(IEnumerable<string> events) =>
            $"sent as {type}; the flow builds {string.Join(", ", events.Distinct().Order(StringComparer.Ordinal))}";
        var note = guessed.Count > 0
            ? $"{Sent(guessed.SelectMany(g => g))}: the handlers of these are followed"
            : known ? null
            : maybe.Count > 0 ? $"{Sent(maybe.Select(Names.Type))}, and no project read handles it"
            : $"sent as {type}, and the flow builds no such event";
        return
        [
            site with { Approximate = note },
            .. certain.Select(h => Follow(site, h, null)),
            .. guessed.Select(g => Follow(site, g.Key, Sent(g))),
        ];
    }

    private static Site Follow(Site site, (INamedTypeSymbol Class, ITypeSymbol, IMethodSymbol Method) handler, string? approximate) =>
        site with
        {
            Name = $"{Names.Type(handler.Class)}.Handle",
            Form = "follow",
            Callee = Names.Full(handler.Method),
            Overrides = null,
            Follow = Code.Key(handler.Method),
            As = handler.Class,
            Event = null,
            Approximate = approximate,
        };

    private IEnumerable<(INamedTypeSymbol Class, ITypeSymbol Handles, IMethodSymbol Method)> Of(INamedTypeSymbol e)
    {
        var types = Types(e);
        // A handler of an open type is one for every event.
        return _handlers.Where(h => h.Handles is ITypeParameterSymbol || types.Contains(Text(h.Handles)));
    }

    private static bool MayBe(INamedTypeSymbol e, ITypeSymbol sent) => sent switch
    {
        ITypeParameterSymbol p => p.ConstraintTypes.All(c => MayBe(e, c)),
        { TypeKind: TypeKind.Dynamic } or { SpecialType: SpecialType.System_Object } => true,
        _ => Types(e).Contains(Text(sent)),
    };

    private static HashSet<string> Types(INamedTypeSymbol e)
    {
        var types = e.AllInterfaces.Select(Text).ToHashSet();
        for (var t = e; t is not null; t = t.BaseType)
        {
            types.Add(Text(t));
        }

        return types;
    }

    private static string Text(ITypeSymbol t) => t.ToDisplayString(SymbolDisplayFormat.FullyQualifiedFormat);
}
