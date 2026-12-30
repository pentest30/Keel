using System.Text;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;

namespace Keel.CSharpEffects;

/// <summary>
/// Follows the calls from the entry methods. A call that leaves the code is listed once per
/// path that leads to it, so that two uses of one wrapper stay apart.
/// </summary>
public sealed class Walker(Code code, Declared declared, Repository repository, int maxCalls)
{
    private const int LongestQuote = 160;

    // A method as a path reaches it, on an object of the class As when it is known. Callers are the
    // methods of the path that a declared call names: where this call leads depends on them. Given are
    // the events and the requests that its parameters receive, when it gives them to a mediator.
    private sealed record Node(
        IMethodSymbol Method, INamedTypeSymbol? As, IReadOnlyList<(int Parameter, INamedTypeSymbol Type)> Given, IReadOnlyList<string> Callers)
    {
        public string Key { get; } = string.Join(" after ", Callers.Prepend(Bodies.Key(Method, As) + GivenTo(Method, Given)));
    }

    // What a path has gone through: a loop, the calls its functions are handed to, a guess, the
    // declared calls; and the parameters that hold a function of the code.
    private sealed record Way(
        bool Loop, IReadOnlyList<string> GivenTo, string? Approximate, IReadOnlyList<string> Through, IReadOnlyList<int> Functions);

    private readonly Bodies _bodies = new(code);
    private readonly Mediator _mediator = new(code);
    private readonly List<Call> _calls = [];
    private readonly Dictionary<string, INamedTypeSymbol> _messages = [];
    private readonly Dictionary<string, Node> _reached = [];
    private readonly Dictionary<string, IReadOnlyList<(Site Site, string Hop)>> _sites = [];
    private readonly Dictionary<(string Method, int Parameter), IReadOnlyList<string>> _handed = [];
    private readonly Dictionary<(string Method, int Parameter), bool> _sent = [];
    private readonly HashSet<string> _leads = [];
    private readonly HashSet<string> _circles = [];
    private readonly HashSet<string> _onPath = [];

    public Inventory Walk(string program, IReadOnlyList<string> entries, IReadOnlyList<CSharpCompilation> compilations, IReadOnlyList<string> missing)
    {
        var starts = entries.Select(code.Find).ToList();
        Reach(starts);
        foreach (var start in starts)
        {
            var id = Names.Short(start);
            if (_calls.Any(c => c.Id == id))
            {
                throw new InputError($"two entries are named {id}: read them one at a time");
            }

            _calls.Add(Entry(start, id));
            Follow(At(start, null, [], []), id, new Way(false, [], null, [], []));
        }

        var bodies = _reached.Values.DistinctBy(n => Code.Key(n.Method)).Select(BodyOf).ToList();
        var files = compilations.SelectMany(c => c.SyntaxTrees).Count(t => !repository.IsGenerated(t.FilePath));
        var errors = compilations.Sum(c => c.GetDiagnostics().Count(d => d.Severity == DiagnosticSeverity.Error));
        var scope = new ReadScope(
            compilations.Count,
            files,
            bodies.Count,
            bodies.Sum(b => b.Properties),
            bodies.Sum(b => b.Operators),
            errors,
            missing.Count > 0 ? [.. missing.Distinct().Order(StringComparer.Ordinal)] : null);
        return new Inventory(1, program, repository.Commit, entries, scope, declared.Calls(), _calls, Flows(), NotFollowed(_reached.Values.Select(BodyOf)), NotReached());
    }

    // The flow of each method that leads to a line of the inventory.
    private List<Flow> Flows() =>
    [
        .. _reached.Values.Where(n => _leads.Contains(n.Key)).Select(FlowOf).OrderBy(f => f.Of, StringComparer.Ordinal),
    ];

    private Flow FlowOf(Node node)
    {
        var place = code.NameOf(node.Method);
        var of = OfFlow(node);
        // A constructor that nobody wrote is where its class is.
        var source = repository.Relative(
            node.Method.DeclaringSyntaxReferences.Concat(node.Method.ContainingType.DeclaringSyntaxReferences)
                .First().SyntaxTree.FilePath);
        var sites = Sites(node);
        var leads = sites.Where(s => s.Site.Follow is not null)
            .Select(s => (s.Hop, To: To(node, s.Site))).Where(s => _leads.Contains(s.To.Key))
            .ToDictionary(s => s.Hop, s => OfFlow(s.To));
        var flow = new Flow(
            of, place == of ? null : place, source,
            leads.Count > 0 ? new(leads, StringComparer.Ordinal) : null, null, null, null);
        try
        {
            var (points, unplaced) = FlowBuilder.Build(code, node.Method, BodyOf(node), sites);
            return flow with { Points = points, Unplaced = unplaced.Count > 0 ? unplaced : null };
        }
        catch (RefusedFlow e)
        {
            return flow with { Unknown = e.Message };
        }
    }

    private static string GivenTo(IMethodSymbol method, IReadOnlyList<(int Parameter, INamedTypeSymbol Type)> given) =>
        given.Count == 0 ? "" : $" given {string.Join(", ", given.Select(g => $"{method.Parameters[g.Parameter].Name}: {g.Type.ToDisplayString()}"))}";

    // The method as a path reaches it: on an object of a class, given a message, after the callers
    // that count.
    private string OfFlow(Node node) =>
        string.Join(" after ", node.Callers.Select(c => code.NameOf(code.Methods[c]))
            .Prepend(code.NameOf(node.Method) + (node.As is null ? "" : $" as {node.As.ToDisplayString()}") + GivenTo(node.Method, node.Given)));

    private List<NotFollowed>? NotFollowed(IEnumerable<Body> bodies)
    {
        var left = bodies.SelectMany(b => b.Left).DistinctBy(Code.Key).Select(m =>
        {
            var node = m.DeclaringSyntaxReferences[0].GetSyntax();
            var at = (node as MethodDeclarationSyntax)?.Identifier.SpanStart ?? node.SpanStart;
            return new NotFollowed(
                Names.Short(m),
                repository.Relative(node.SyntaxTree.FilePath),
                node.SyntaxTree.GetText().Lines.GetLineFromPosition(at).LineNumber + 1,
                Bodies.NoClass);
        });
        List<NotFollowed> all =
            [.. left.OrderBy(n => n.Source, StringComparer.Ordinal).ThenBy(n => n.Line).ThenBy(n => n.Member, StringComparer.Ordinal)];
        return all.Count > 0 ? all : null;
    }

    private Body BodyOf(Node n) => _bodies.Of(n.Method, n.As);

    private Node At(
        IMethodSymbol method, INamedTypeSymbol? self, IReadOnlyList<(int Parameter, INamedTypeSymbol Type)> given, IReadOnlyList<string> callers)
    {
        var key = Code.Key(method);
        return new(method, self, given, declared.IsCaller(key) && !callers.Contains(key)
            ? [.. callers.Append(key).Order(StringComparer.Ordinal)]
            : callers);
    }

    private Node To(Node from, Site site) => At(code.Methods[site.Follow!], site.As, Given(from, site), from.Callers);

    // The messages that a call hands to a method that gives them to a mediator: what this one received,
    // or what the call shows.
    private List<(int Parameter, INamedTypeSymbol Type)> Given(Node from, Site site)
    {
        var found = new List<(int, INamedTypeSymbol)>();
        foreach (var (parameter, shown, own) in site.Gives)
        {
            if ((Received(from, own) ?? shown) is { } type && IsSent(site.Follow!, parameter))
            {
                found.Add((parameter, type));
            }
        }

        return found;
    }

    private static INamedTypeSymbol? Received(Node node, int? parameter) =>
        node.Given.Where(g => g.Parameter == parameter).Select(g => g.Type).FirstOrDefault();

    // Whether a mediator is given what a parameter receives, in this method or in one it hands it to.
    private bool IsSent(string method, int parameter)
    {
        var start = (method, parameter);
        if (_sent.TryGetValue(start, out var known))
        {
            return known;
        }

        var seen = new HashSet<(string, int)> { start };
        var next = new Queue<(string Method, int Parameter)>(seen);
        while (next.TryDequeue(out var at))
        {
            foreach (var s in _bodies.Of(code.Methods[at.Method]).Sites)
            {
                if (s.Message?.Parameter == at.Parameter)
                {
                    return _sent[start] = true;
                }

                foreach (var g in s.Gives.Where(g => g.From == at.Parameter && seen.Add((s.Follow!, g.Parameter))))
                {
                    next.Enqueue((s.Follow!, g.Parameter));
                }
            }
        }

        return _sent[start] = false;
    }

    // The sites of a body with their hop: each name numbered, the handlers of a message added, and
    // the methods that a call is declared to lead to.
    private IReadOnlyList<(Site Site, string Hop)> Sites(Node node)
    {
        if (!_sites.TryGetValue(node.Key, out var sites))
        {
            var counts = new Dictionary<string, int>();
            var here = code.NameOf(node.Method);
            _sites[node.Key] = sites =
            [
                .. BodyOf(node).Sites
                    .Select(s => s.Message is { } m && Received(node, m.Parameter) is { } type ? s with { Message = m with { Type = type } } : s)
                    .SelectMany(s => _mediator.Expand(s, _messages.Values))
                    .Select(s => (Site: s, Hop: $" > {s.Name}#{counts[s.Name] = counts.GetValueOrDefault(s.Name) + 1}"))
                    .SelectMany(s => declared.Expand(s.Site, s.Hop, here + s.Hop, node.Callers, QuoteOf)),
            ];
        }

        return sites;
    }

    // The methods the entries reach, and among them those that lead to a line of the inventory:
    // the others are not walked again for each path. A handler may build a message that leads to
    // another handler: again until no message is new.
    private void Reach(IReadOnlyList<IMethodSymbol> starts)
    {
        var callers = new Dictionary<string, List<string>>();
        int messages;
        do
        {
            messages = _messages.Count;
            callers.Clear();
            _reached.Clear();
            _sites.Clear();
            var next = new Stack<Node>(starts.Select(s => At(s, null, [], [])));
            while (next.TryPop(out var node))
            {
                if (!_reached.TryAdd(node.Key, node))
                {
                    continue;
                }

                foreach (var m in BodyOf(node).Messages)
                {
                    _messages.TryAdd(m.ToDisplayString(), m);
                }

                foreach (var (site, _) in Sites(node).Where(s => s.Site.Follow is not null))
                {
                    var to = To(node, site);
                    if (!callers.TryGetValue(to.Key, out var from))
                    {
                        callers[to.Key] = from = [];
                    }

                    from.Add(node.Key);
                    next.Push(to);
                }
            }
        }
        while (_messages.Count > messages);

        var up = new Stack<string>(_reached.Values.Where(n => Sites(n).Any(s => s.Site.Follow is null)).Select(n => n.Key));
        _leads.UnionWith(up);
        while (up.TryPop(out var key))
        {
            foreach (var c in callers.GetValueOrDefault(key) ?? [])
            {
                if (_leads.Add(c))
                {
                    up.Push(c);
                }
            }
        }

        // What ends without leaving the code has nothing to tell. What is left only leads round in a
        // circle: one line says so, since nothing else would.
        var open = _reached.Values.ToDictionary(n => n.Key, n => Sites(n).Count(s => s.Site.Follow is not null));
        var ends = new Stack<string>(open.Where(o => o.Value == 0).Select(o => o.Key));
        _circles.UnionWith(open.Keys.Except(_leads));
        while (ends.TryPop(out var key))
        {
            _circles.Remove(key);
            foreach (var c in callers.GetValueOrDefault(key) ?? [])
            {
                if (--open[c] == 0)
                {
                    ends.Push(c);
                }
            }
        }
    }

    private void Follow(Node node, string path, Way way)
    {
        _onPath.Add(node.Key);
        var here = code.NameOf(node.Method);
        foreach (var (site, hop) in Sites(node))
        {
            var id = path + hop;
            var next = new Way(
                way.Loop || site.Loop,
                [.. way.GivenTo.Concat(site.HandedTo.SelectMany(u => Places(node, u))).Distinct()],
                site.Approximate ?? way.Approximate,
                site.DeclaredAt is { } at ? [.. way.Through.Append(at).Distinct()] : way.Through,
                [.. site.Functions.Where(f => f.From is not { } p || way.Functions.Contains(p)).Select(f => f.Parameter)]);
            if (site.Follow is null)
            {
                List(site, id, here + hop, site.Form, next, site.Runs is { } runs && runs.All(way.Functions.Contains));
            }
            else if (To(node, site) is var to && (_onPath.Contains(to.Key) || _circles.Contains(to.Key)))
            {
                List(site, id, here + hop, "recursion", next, false);
            }
            else if (_leads.Contains(to.Key))
            {
                Follow(to, id, next);
            }
        }

        _onPath.Remove(node.Key);
    }

    // The library calls that a function handed over ends in, by their places.
    private IEnumerable<string> Places(Node node, Use use)
    {
        if (use.Method is null)
        {
            return Sites(node)
                .Where(s => s.Site.Follow is null && s.Site.Node == use.Call)
                .Select(s => code.NameOf(node.Method) + s.Hop)
                .Take(1);
        }

        var start = (use.Method, use.Parameter);
        if (_handed.TryGetValue(start, out var known))
        {
            return known;
        }

        // Two methods may hand a function to each other: every parameter it reaches is read once.
        var places = new List<string>();
        var seen = new HashSet<(string, int)> { start };
        var next = new Queue<(string Method, int Parameter)>(seen);
        while (next.TryDequeue(out var at))
        {
            var to = At(code.Methods[at.Method], null, [], []);
            foreach (var u in BodyOf(to).Parameters[at.Parameter])
            {
                if (u.Method is null)
                {
                    places.AddRange(Places(to, u));
                }
                else if (seen.Add((u.Method, u.Parameter)))
                {
                    next.Enqueue((u.Method, u.Parameter));
                }
            }
        }

        return _handed[start] = [.. places.Distinct()];
    }

    private void List(Site site, string id, string place, string form, Way way, bool readElsewhere)
    {
        if (_calls.Count >= maxCalls)
        {
            throw new InputError(
                $"more than {maxCalls} calls and paths: nothing is written, since a cut list would hide effects. Read fewer entries, or raise --max-calls.");
        }

        var (line, end, quote) = Excerpt(site.Tree, site.Start, site.End, site.At);
        _calls.Add(new Call(
            id, place, form, site.Callee, site.Overrides, site.Request, site.Lock, repository.Relative(site.Tree.FilePath), line, end, quote,
            way.Loop, site.Unresolved, way.GivenTo.Count > 0 ? way.GivenTo : null, readElsewhere, way.Approximate,
            site.Handled, site.LeadsTo, way.Through.Count > 0 ? way.Through : null));
    }

    private Call Entry(IMethodSymbol method, string id)
    {
        var node = method.DeclaringSyntaxReferences[0].GetSyntax();
        var (start, end) = node switch
        {
            BaseMethodDeclarationSyntax m => (
                m.AttributeLists.LastOrDefault()?.Span.End ?? m.SpanStart,
                m.Body?.SpanStart ?? m.ExpressionBody?.SpanStart ?? m.Span.End),
            _ => (node.SpanStart, node.Span.End),
        };
        var (line, last, quote) = Excerpt(node.SyntaxTree, start, end, start);
        return new Call(
            id, code.NameOf(method), "entry", Names.Full(method), null, null, null, repository.Relative(node.SyntaxTree.FilePath), line, last, quote,
            false, null, null, false, null, false, null, null);
    }

    private static string QuoteOf(Site site) => Excerpt(site.Tree, site.Start, site.End, site.At).Quote;

    // The code at a span, on one line. A long call is quoted from its name.
    internal static (int Line, int? End, string Quote) Excerpt(SyntaxTree tree, int start, int end, int name)
    {
        var text = tree.GetText();
        string Squeezed() => string.Join(' ', text.ToString(new(start, end - start))
            .Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries));
        if (Squeezed() is { Length: > LongestQuote })
        {
            start = name;
        }

        while (start < end && char.IsWhiteSpace(text[start]))
        {
            start++;
        }

        while (end > start && char.IsWhiteSpace(text[end - 1]))
        {
            end--;
        }

        var quote = Squeezed();
        if (quote.Length > LongestQuote)
        {
            var cut = char.IsHighSurrogate(quote[LongestQuote - 1]) ? LongestQuote - 1 : LongestQuote;
            quote = quote[..cut].TrimEnd();
        }

        var line = text.Lines.GetLineFromPosition(start).LineNumber + 1;
        var last = text.Lines.GetLineFromPosition(Math.Max(start, end - 1)).LineNumber + 1;
        return (line, last == line ? null : last, quote);
    }

    private List<NotReached> NotReached()
    {
        var found = new List<NotReached>();
        void Take(string member, Body body)
        {
            // Every class that derives from a library's would be here for that alone.
            var outside = body.Sites.Where(s => s.Form == "call" && !s.FromLibraryBase).ToList();
            if (outside.Count == 0)
            {
                return;
            }

            var first = outside[0];
            found.Add(new NotReached(
                member,
                repository.Relative(first.Tree.FilePath),
                first.Tree.GetText().Lines.GetLineFromPosition(first.At).LineNumber + 1,
                [.. outside.Select(s => s.Callee).Distinct().Order(StringComparer.Ordinal)]));
        }

        var reached = _reached.Values.Select(n => Code.Key(n.Method)).ToHashSet();
        foreach (var (key, method) in code.Methods)
        {
            if (!reached.Contains(key) && method.DeclaringSyntaxReferences.All(r => !repository.IsGenerated(r.SyntaxTree.FilePath)))
            {
                Take(Names.Short(method), _bodies.Of(method));
            }
        }

        foreach (var type in code.AllTypes)
        {
            Take($"{Names.Type(type)}.static", _bodies.Statics(type));
        }

        return [.. found.OrderBy(n => n.Source, StringComparer.Ordinal).ThenBy(n => n.Line).ThenBy(n => n.Member, StringComparer.Ordinal)];
    }
}
