using System.Text;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;

namespace Keel.CSharpEffects;

/// <summary>
/// Follows the calls from the entry methods. A call that leaves the code is listed once per
/// path that leads to it, so that two uses of one wrapper stay apart.
/// </summary>
public sealed class Walker(Code code, Repository repository, int maxCalls)
{
    private const int LongestQuote = 160;

    private readonly Bodies _bodies = new(code);
    private readonly List<Call> _calls = [];
    private readonly HashSet<string> _reached = [];
    private readonly HashSet<string> _leads = [];
    private readonly HashSet<string> _onPath = [];

    public Inventory Walk(string program, IReadOnlyList<string> entries, IReadOnlyList<CSharpCompilation> compilations, IReadOnlyList<string> missing)
    {
        var starts = entries.Select(Find).ToList();
        Reach(starts);
        foreach (var start in starts)
        {
            var id = Names.Short(start);
            if (_calls.Any(c => c.Id == id))
            {
                throw new InputError($"two entries are named {id}: read them one at a time");
            }

            _calls.Add(Entry(start, id));
            Follow(start, id, loop: false);
        }

        var bodies = _reached.Select(k => _bodies.Of(code.Methods[k])).ToList();
        var files = compilations.SelectMany(c => c.SyntaxTrees).Count(t => !repository.IsGenerated(t.FilePath));
        var errors = compilations.Sum(c => c.GetDiagnostics().Count(d => d.Severity == DiagnosticSeverity.Error));
        var scope = new ReadScope(
            compilations.Count,
            files,
            _reached.Count,
            bodies.Sum(b => b.Properties),
            bodies.Sum(b => b.Operators),
            errors,
            missing.Count > 0 ? [.. missing.Distinct().Order(StringComparer.Ordinal)] : null);
        return new Inventory(1, program, repository.Commit, entries, scope, _calls, NotFollowed(bodies), NotReached());
    }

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

    private IMethodSymbol Find(string entry)
    {
        var open = entry.IndexOf('(');
        var name = open < 0 ? entry : entry[..open];
        var found = code.Methods.Values.Where(m => Names.Full(m) == name && !m.IsAbstract).ToList();
        if (open >= 0)
        {
            found = [.. found.Where(m => Signature(m) == entry.Replace(" ", ""))];
        }

        return found switch
        {
            [var only] => only,
            [] => throw new InputError($"no method {entry} with a body in the loaded projects"),
            _ => throw new InputError(
                $"several methods are named {entry}; give one of:\n  {string.Join("\n  ", found.Select(Signature))}"),
        };
    }

    private static string Signature(IMethodSymbol m) =>
        $"{Names.Full(m)}({string.Join(",", m.Parameters.Select(p => p.Type.ToDisplayString().Replace(" ", "")))})";

    // The methods the entries reach, and among them those that lead to a line of the inventory:
    // the others are not walked again for each path.
    private void Reach(IEnumerable<IMethodSymbol> starts)
    {
        var callers = new Dictionary<string, List<string>>();
        var next = new Stack<string>(starts.Select(Code.Key));
        while (next.TryPop(out var key))
        {
            if (!_reached.Add(key))
            {
                continue;
            }

            foreach (var site in _bodies.Of(code.Methods[key]).Sites)
            {
                if (site.Follow is not { } to)
                {
                    _leads.Add(key);
                    continue;
                }

                if (!callers.TryGetValue(to, out var from))
                {
                    callers[to] = from = [];
                }

                from.Add(key);
                next.Push(to);
            }
        }

        var up = new Stack<string>(_leads);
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
    }

    private void Follow(IMethodSymbol method, string path, bool loop)
    {
        var key = Code.Key(method);
        _onPath.Add(key);
        var counts = new Dictionary<string, int>();
        foreach (var site in _bodies.Of(method).Sites)
        {
            var n = counts[site.Name] = counts.GetValueOrDefault(site.Name) + 1;
            var id = $"{path} > {site.Name}#{n}";
            var again = loop || site.Loop;
            if (site.Follow is not { } to)
            {
                List(site, id, site.Form, again);
            }
            else if (_onPath.Contains(to))
            {
                List(site, id, "recursion", again);
            }
            else if (_leads.Contains(to))
            {
                Follow(code.Methods[to], id, again);
            }
        }

        _onPath.Remove(key);
    }

    private void List(Site site, string id, string form, bool loop)
    {
        if (_calls.Count >= maxCalls)
        {
            throw new InputError(
                $"more than {maxCalls} calls and paths: nothing is written, since a cut list would hide effects. Read fewer entries, or raise --max-calls.");
        }

        var (line, end, quote) = Excerpt(site.Tree, site.Start, site.End, site.At);
        _calls.Add(new Call(
            id, form, site.Callee, site.Overrides, repository.Relative(site.Tree.FilePath), line, end, quote,
            loop, site.Unresolved));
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
            id, "entry", Names.Full(method), null, repository.Relative(node.SyntaxTree.FilePath), line, last, quote,
            false, null);
    }

    // The code at a span, on one line. A long call is quoted from its name.
    private static (int Line, int? End, string Quote) Excerpt(SyntaxTree tree, int start, int end, int name)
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

        foreach (var (key, method) in code.Methods)
        {
            if (!_reached.Contains(key) && method.DeclaringSyntaxReferences.All(r => !repository.IsGenerated(r.SyntaxTree.FilePath)))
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
