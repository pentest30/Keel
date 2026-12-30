using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;

namespace Keel.CSharpEffects;

/// <summary>
/// The methods of the loaded projects. A method is known by its assembly and its
/// documentation id: the same method seen from another project is another symbol.
/// </summary>
public sealed class Code
{
    private readonly Dictionary<SyntaxTree, CSharpCompilation> _owner = [];
    private readonly Dictionary<string, IMethodSymbol> _methods = [];
    private readonly Dictionary<string, List<IMethodSymbol>> _overrides = [];
    private readonly Dictionary<string, List<(INamedTypeSymbol As, IMethodSymbol Method)>> _implementations = [];
    private readonly HashSet<string> _assemblies = [];
    private readonly HashSet<string> _instantiable = [];
    private readonly Dictionary<string, string> _names;

    public Code(IReadOnlyList<CSharpCompilation> compilations)
    {
        foreach (var c in compilations)
        {
            _assemblies.Add(c.Assembly.Name);
            foreach (var tree in c.SyntaxTrees)
            {
                _owner[tree] = c;
            }
        }

        AllTypes = [.. compilations.SelectMany(c => Types(c.Assembly.GlobalNamespace))];
        foreach (var type in AllTypes)
        {
            foreach (var m in type.GetMembers().OfType<IMethodSymbol>())
            {
                _methods[Key(m)] = Definition(m);
                for (var o = m.OverriddenMethod; o is not null; o = o.OverriddenMethod)
                {
                    Add(_overrides, Key(o), m);
                }
            }

            if (type.TypeKind == TypeKind.Interface)
            {
                continue;
            }

            for (var t = type.IsAbstract ? null : type; t is not null; t = t.BaseType)
            {
                _instantiable.Add(Key(t));
            }

            foreach (var i in type.AllInterfaces.Where(IsFollowed))
            {
                foreach (var member in i.GetMembers().OfType<IMethodSymbol>())
                {
                    if (type.FindImplementationForInterfaceMember(member) is IMethodSymbol found)
                    {
                        Add(_implementations, Key(member), (i, found));
                    }
                }
            }
        }

        // The full name, with its parameters where several methods share it.
        _names = _methods.GroupBy(m => Names.Full(m.Value))
            .SelectMany(same => same.Count() == 1
                ? [(same.Single().Key, Name: same.Key)]
                : same.GroupBy(m => Names.Signature(m.Value)).SelectMany(s => s.Select(m => (m.Key, Name: s.Count() == 1 ? s.Key : m.Key))))
            .ToDictionary(n => n.Key, n => n.Name);
    }

    public IReadOnlyDictionary<string, IMethodSymbol> Methods => _methods;

    public IReadOnlyList<INamedTypeSymbol> AllTypes { get; }

    /// <summary>A name that no other method of the code has.</summary>
    public string NameOf(IMethodSymbol m) => _names[Key(m)];

    /// <summary>The method of this full name, with the types of its parameters when several have it.</summary>
    public IMethodSymbol Find(string name)
    {
        var open = name.IndexOf('(');
        var bare = open < 0 ? name : name[..open];
        var found = _methods.Values.Where(m => Names.Full(m) == bare && !m.IsAbstract).ToList();
        if (open >= 0)
        {
            found = [.. found.Where(m => Names.Signature(m) == name.Replace(" ", ""))];
        }

        return found switch
        {
            [var only] => only,
            [] => throw new InputError($"no method {name} with a body in the loaded projects"),
            _ => throw new InputError(
                $"several methods are named {name}; give one of:\n  {string.Join("\n  ", found.Select(Names.Signature))}"),
        };
    }

    public static string Key(IMethodSymbol m)
    {
        m = Definition(m);
        return $"{m.ContainingAssembly?.Name}|{m.GetDocumentationCommentId()}";
    }

    private static string Key(INamedTypeSymbol t) =>
        $"{t.ContainingAssembly?.Name}|{t.OriginalDefinition.GetDocumentationCommentId()}";

    // An object of this class, or of one that derives from it, must exist for the body to run.
    private bool MayRun(IMethodSymbol m) =>
        m.IsStatic || m.ContainingType.TypeKind == TypeKind.Interface || _instantiable.Contains(Key(m.ContainingType));

    public SemanticModel Model(SyntaxTree tree) => _owner[tree].GetSemanticModel(tree);

    /// <summary>Whether a project read knows this type of a library.</summary>
    public bool Knows(string metadataName) =>
        _owner.Values.Distinct().Any(c => c.GetTypesByMetadataName(metadataName).Length > 0);

    public bool InCode(ISymbol s) => s.ContainingAssembly is { } a && _assemblies.Contains(a.Name);

    // What nearly every type has: a call through them says nothing of what runs, and following
    // it would lead everywhere. `using` and `foreach` look at the type they are given.
    private static readonly HashSet<string> Everywhere =
    [
        "System.IDisposable", "System.IAsyncDisposable", "System.IEquatable", "System.IComparable",
        "System.IFormattable", "System.ISpanFormattable", "System.IParsable", "System.ISpanParsable",
        "System.ICloneable", "System.IConvertible",
    ];

    private bool IsFollowed(INamedTypeSymbol i) =>
        InCode(i)
        || !(Everywhere.Contains(Names.FullType(i))
            || Names.FullType(i).StartsWith("System.Collections.", StringComparison.Ordinal));

    /// <summary>
    /// The methods of the code a call may run: the method itself, its overrides when the call
    /// is virtual, every implementation when it goes through an interface. A library's method
    /// may run the code's too, except those every object has. When the object decides, a body
    /// that no concrete class of the loaded projects can run is <c>Left</c> out: a class of
    /// another project may run it.
    /// </summary>
    public (IReadOnlyList<IMethodSymbol> Followed, IReadOnlyList<IMethodSymbol> Left) Targets(
        IMethodSymbol called, bool isVirtual)
    {
        var key = Key(called);
        var found = new Dictionary<string, IMethodSymbol>();
        void Take(IMethodSymbol m)
        {
            var k = Key(m);
            if (_methods.TryGetValue(k, out var own))
            {
                found.TryAdd(k, own);
            }

            var overridden = isVirtual && m.ContainingType.SpecialType != SpecialType.System_Object;
            foreach (var o in overridden ? _overrides.GetValueOrDefault(k) ?? [] : [])
            {
                found.TryAdd(Key(o), o);
            }
        }

        Take(Definition(called));
        if (called.ContainingType?.TypeKind == TypeKind.Interface)
        {
            foreach (var (type, method) in _implementations.GetValueOrDefault(key) ?? [])
            {
                if (MayBe(type, called.ContainingType))
                {
                    Take(method);
                }
            }
        }

        // An abstract method has no body to follow or to leave out.
        var bodies = found.Values.Where(m => !m.IsAbstract).ToList();
        return isVirtual || called.ContainingType?.TypeKind == TypeKind.Interface
            ? ([.. bodies.Where(MayRun)], [.. bodies.Where(m => !MayRun(m))])
            : (bodies, []);
    }

    /// <summary>
    /// The methods that run when a member of an interface nearly every type has, which
    /// <see cref="Targets"/> does not follow, is called on an object given as
    /// <paramref name="given"/>: those of the classes of the code that this object may be.
    /// </summary>
    public (IReadOnlyList<IMethodSymbol> Followed, IReadOnlyList<IMethodSymbol> Left) TargetsOn(
        ITypeSymbol given, IMethodSymbol member)
    {
        var found = new Dictionary<string, IMethodSymbol>();
        foreach (var type in AllTypes.Where(t => t.TypeKind != TypeKind.Interface && MayBeA(t, given)))
        {
            foreach (var i in type.AllInterfaces.Where(i => Same(i, member.ContainingType)))
            {
                var called = i.GetMembers().OfType<IMethodSymbol>().First(m => Key(m) == Key(member));
                if (type.FindImplementationForInterfaceMember(called) is IMethodSymbol own
                    && (Sent(type, own) ?? own) is { IsAbstract: false } m && InCode(m))
                {
                    found.TryAdd(Key(m), Definition(m));
                }
            }
        }

        return ([.. found.Values.Where(MayRun)], [.. found.Values.Where(m => !MayRun(m))]);
    }

    private static bool MayBeA(INamedTypeSymbol type, ITypeSymbol given)
    {
        if (given is not INamedTypeSymbol to)
        {
            return false;
        }

        if (to.TypeKind == TypeKind.Interface)
        {
            return type.AllInterfaces.Any(i => Same(i, to));
        }

        var t = type;
        while (t is not null && !Same(t, to))
        {
            t = t.BaseType;
        }

        return t is not null;
    }

    private static bool Same(INamedTypeSymbol a, INamedTypeSymbol b) =>
        a.Name == b.Name && Key(a) == Key(b) && MayBe(a, b);

    /// <summary>The method that an object of this class runs when <paramref name="called"/> is
    /// called on it: the last override.</summary>
    public static IMethodSymbol? Sent(INamedTypeSymbol type, IMethodSymbol called)
    {
        var key = Key(called);
        for (var t = type; t is not null; t = t.BaseType)
        {
            foreach (var m in t.GetMembers().OfType<IMethodSymbol>())
            {
                for (var o = m; o is not null; o = o.OverriddenMethod)
                {
                    if (Key(o) == key)
                    {
                        return m;
                    }
                }
            }
        }

        return null;
    }

    /// <summary>The method as declared: no type arguments, not reduced, with its body.</summary>
    public static IMethodSymbol Definition(IMethodSymbol m)
    {
        m = (m.ReducedFrom ?? m).OriginalDefinition;
        return m.PartialImplementationPart ?? m;
    }

    // IHandler<Order> cannot be IHandler<Invoice>; IHandler<T> may be either.
    private static bool MayBe(INamedTypeSymbol a, INamedTypeSymbol b) =>
        IsOpen(a) || IsOpen(b)
        || a.ToDisplayString(SymbolDisplayFormat.FullyQualifiedFormat)
            == b.ToDisplayString(SymbolDisplayFormat.FullyQualifiedFormat);

    internal static bool IsOpen(ITypeSymbol t) => t switch
    {
        ITypeParameterSymbol => true,
        IArrayTypeSymbol a => IsOpen(a.ElementType),
        INamedTypeSymbol n => n.TypeArguments.Any(IsOpen) || (n.ContainingType is { } c && IsOpen(c)),
        _ => false,
    };

    private static void Add<T>(Dictionary<string, List<T>> map, string key, T value)
    {
        if (!map.TryGetValue(key, out var list))
        {
            map[key] = list = [];
        }

        list.Add(value);
    }

    private static IEnumerable<INamedTypeSymbol> Types(INamespaceOrTypeSymbol at)
    {
        foreach (var member in at.GetMembers().OfType<INamespaceOrTypeSymbol>())
        {
            if (member is INamedTypeSymbol type)
            {
                yield return type;
            }

            foreach (var inner in Types(member))
            {
                yield return inner;
            }
        }
    }
}
