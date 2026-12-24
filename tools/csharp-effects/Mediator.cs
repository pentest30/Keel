using Microsoft.CodeAnalysis;

namespace Keel.CSharpEffects;

/// <summary>
/// What a mediator takes from the code that sends it to the code that handles it: the calls that
/// send, the types sent and the interfaces of the handlers.
/// </summary>
public sealed record Channel(string Noun, IReadOnlyList<string> Sends, IReadOnlyList<string> Messages, IReadOnlyList<string> Handlers)
{
    /// <summary>Every handler of an event runs, those of a type it derives from too. A request has
    /// one handler, for its own type.</summary>
    public bool ToAll => Noun == "event";
}

/// <summary>
/// The handlers that a mediator runs for what it is given: MediatR, or the library named Mediator.
/// No call of the code names them: they are the classes that handle the type sent.
/// </summary>
public sealed class Mediator
{
    // MediatR 8 and before declare the sends on IMediator itself.
    private static readonly IReadOnlyList<Channel> Channels =
    [
        .. new[] { "MediatR", "Mediator" }.SelectMany(library =>
        {
            string[] In(params string[] names) => [.. names.Select(n => $"{library}.{n}")];
            return new Channel[]
            {
                new("event", In("IPublisher.Publish", "IMediator.Publish", "Mediator.Publish"), In("INotification"), In("INotificationHandler")),
                new("request", In("ISender.Send", "IMediator.Send", "Mediator.Send"), In("IBaseRequest", "IBaseCommand", "IBaseQuery"),
                    In("IRequestHandler", "ICommandHandler", "IQueryHandler")),
                new("request", In("ISender.CreateStream", "Mediator.CreateStream"), In("IStreamRequest", "IStreamCommand", "IStreamQuery"),
                    In("IStreamRequestHandler", "IStreamCommandHandler", "IStreamQueryHandler")),
            };
        }),
    ];

    private readonly List<Handler> _handlers = [];

    private sealed record Handler(INamedTypeSymbol Class, ITypeSymbol Handles, IMethodSymbol Method, Channel Channel);

    public Mediator(Code code)
    {
        foreach (var type in code.AllTypes.Where(t => t is { TypeKind: TypeKind.Class, IsAbstract: false }))
        {
            foreach (var i in type.AllInterfaces)
            {
                if (Channels.FirstOrDefault(c => c.Handlers.Contains(Names.FullType(i))) is { } channel
                    && i.GetMembers("Handle").FirstOrDefault() is { } handle
                    && type.FindImplementationForInterfaceMember(handle) is IMethodSymbol implementation
                    && (code.InCode(implementation) ? implementation : Called(code, type, i.TypeArguments[0])) is { } found)
                {
                    _handlers.Add(new Handler(type, i.TypeArguments[0], Code.Definition(found), channel));
                }
            }
        }

        _handlers.Sort((a, b) => string.CompareOrdinal(a.Class.ToDisplayString(), b.Class.ToDisplayString()));
    }

    // A library's base class implements the interface, and calls the Handle that the code writes for it.
    private static IMethodSymbol? Called(Code code, INamedTypeSymbol type, ITypeSymbol handles)
    {
        for (var t = type; t is not null && code.InCode(t); t = t.BaseType)
        {
            if (t.GetMembers("Handle").OfType<IMethodSymbol>().FirstOrDefault(m =>
                m.IsOverride && m.Parameters.Length > 0 && Text(m.Parameters[0].Type) == Text(handles)) is { } own)
            {
                return own;
            }
        }

        return null;
    }

    /// <summary>The channel that a library's method sends on, if it is a mediator's.</summary>
    public static Channel? Sends(IMethodSymbol m)
    {
        var name = Names.Full(m);
        return Channels.FirstOrDefault(c => c.Sends.Contains(name));
    }

    public static bool IsMessage(INamedTypeSymbol t) => !t.IsAbstract && Channels.Any(c => Carries(c, t));

    private static bool Carries(Channel c, INamedTypeSymbol t) => t.AllInterfaces.Any(i => c.Messages.Contains(Names.FullType(i)));

    /// <summary>
    /// The site that sends a message, and one to follow for each handler. When the type of the
    /// message is not known there, its handlers are those of the messages the flow builds.
    /// </summary>
    public IEnumerable<Site> Expand(Site site, IEnumerable<INamedTypeSymbol> built)
    {
        if (site.Message is not { } sent)
        {
            return [site];
        }

        var channel = sent.Channel;
        if (sent.ByReflection)
        {
            var handlers = channel.ToAll ? "its handlers are" : "its handler is";
            return [site with { Approximate = $"the {channel.Noun} is built by reflection: {handlers} not followed" }];
        }

        var known = sent.Type is INamedTypeSymbol { TypeKind: TypeKind.Class or TypeKind.Struct, IsAbstract: false, SpecialType: SpecialType.None };
        var certain = known ? Of((INamedTypeSymbol)sent.Type, channel).ToList() : [];
        // Each handler once, with the messages that lead to it.
        var maybe = built.Where(m => Carries(channel, m) && MayBe(m, sent.Type)).ToList();
        var guessed = maybe
            .SelectMany(m => Of(m, channel).Select(h => (Handler: h, Message: Names.Type(m))))
            .Where(g => !certain.Contains(g.Handler))
            .GroupBy(g => g.Handler, g => g.Message)
            .OrderBy(g => _handlers.IndexOf(g.Key))
            .ToList();
        var type = Names.Type(sent.Type);
        string Sent(IEnumerable<string> messages) =>
            $"sent as {type}; the flow builds {string.Join(", ", messages.Distinct().Order(StringComparer.Ordinal))}";
        var several = !channel.ToAll && certain.Count > 1 ? $"{certain.Count} classes handle {type}, and only one of them runs" : null;
        var note = guessed.Count > 0
            ? $"{Sent(guessed.SelectMany(g => g))}: the handlers of these are followed"
            : known ? several ?? (certain.Count > 0 ? null : $"sent as {type}, and no project read handles it")
            : maybe.Count > 0 ? $"{Sent(maybe.Select(Names.Type))}, and no project read handles it"
            : $"sent as {type}, and the flow builds no such {channel.Noun}";
        return
        [
            site with { Approximate = note, Handled = certain.Count > 0 && guessed.Count == 0 },
            .. certain.Select(h => Follow(site, h, several, several is null ? How.Itself : How.OneOf)),
            .. guessed.Select(g => Follow(site, g.Key, Sent(g), How.Maybe)),
        ];
    }

    private static Site Follow(Site site, Handler handler, string? approximate, How how) =>
        site with
        {
            Name = $"{Names.Type(handler.Class)}.Handle",
            Form = "follow",
            Callee = Names.Full(handler.Method),
            Overrides = null,
            Follow = Code.Key(handler.Method),
            As = handler.Class,
            Message = null,
            Approximate = approximate,
            How = how,
            Handles = true,
        };

    private IEnumerable<Handler> Of(INamedTypeSymbol m, Channel channel)
    {
        var handlers = _handlers.Where(h => h.Channel == channel);
        if (channel.ToAll)
        {
            var types = Types(m);
            // A handler of an open type is one for every event.
            return handlers.Where(h => h.Handles is ITypeParameterSymbol || types.Contains(Text(h.Handles)));
        }

        // The handler of this very type; else one written for all the types of its shape.
        var own = handlers.Where(h => Text(h.Handles) == Text(m)).ToList();
        return own.Count > 0 ? own
            : handlers.Where(h => h.Class.IsGenericType
                && (h.Handles is ITypeParameterSymbol || Text(h.Handles.OriginalDefinition) == Text(m.OriginalDefinition)));
    }

    private static bool MayBe(INamedTypeSymbol m, ITypeSymbol sent) => sent switch
    {
        ITypeParameterSymbol p => p.ConstraintTypes.All(c => MayBe(m, c)),
        { TypeKind: TypeKind.Dynamic } or { SpecialType: SpecialType.System_Object } => true,
        // ICommand<T>, in a method that is generic itself, is any ICommand.
        INamedTypeSymbol open when Code.IsOpen(open) => Bases(m).Any(t => Text(t.OriginalDefinition) == Text(open.OriginalDefinition)),
        _ => Types(m).Contains(Text(sent)),
    };

    private static HashSet<string> Types(INamedTypeSymbol m) => [.. Bases(m).Select(Text)];

    // The type, those it derives from and its interfaces.
    private static IEnumerable<INamedTypeSymbol> Bases(INamedTypeSymbol m)
    {
        for (var t = m; t is not null; t = t.BaseType)
        {
            yield return t;
        }

        foreach (var i in m.AllInterfaces)
        {
            yield return i;
        }
    }

    private static string Text(ITypeSymbol t) => t.ToDisplayString(SymbolDisplayFormat.FullyQualifiedFormat);
}
