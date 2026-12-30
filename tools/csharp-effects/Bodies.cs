using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;
using Microsoft.CodeAnalysis.Operations;

namespace Keel.CSharpEffects;

/// <summary>What the operation behind a site does: several sites may share one piece of code.</summary>
public enum Role
{
    Call, Get, Set, Operator, Event, Query, Enumerator, MoveNext, Current, Dispose, Lock, Catch, Base,
}

/// <summary>How the sites of one operation share it: it runs, one of several runs, or it may run.</summary>
public enum How
{
    Itself, OneOf, Maybe,
}

/// <summary>
/// One thing a body does: a call that leaves the code, a call to follow (<c>Follow</c> is
/// the method's key), or a catch that can end without rethrowing. <c>Name</c> is its hop in
/// a path, before it is numbered.
/// </summary>
public sealed record Site(
    string Name,
    string Form,
    string Callee,
    IReadOnlyList<string>? Overrides,
    string? Follow,
    string? Unresolved,
    bool Loop,
    SyntaxTree Tree,
    int At,
    int Start,
    int End)
{
    /// <summary>A library's constructor that runs because a class derives from its type.</summary>
    public bool FromLibraryBase { get; init; }

    /// <summary>The call in the source.</summary>
    public SyntaxNode? Node { get; init; }

    /// <summary>The operation that the site comes from.</summary>
    public IOperation? Op { get; init; }

    public Role Role { get; init; }

    public How How { get; init; }

    /// <summary>What a mediator runs for the message it is given.</summary>
    public bool Handles { get; init; }

    /// <summary>The class of the object that the followed method runs on, when it is known.</summary>
    public INamedTypeSymbol? As { get; init; }

    /// <summary>The calls that receive the functions this one is written in.</summary>
    public IReadOnlyList<Use> HandedTo { get; init; } = [];

    /// <summary>The parameters of the followed method that receive a function of the code: one
    /// written here, or the one that a parameter of this body received.</summary>
    public IReadOnlyList<(int Parameter, int? From)> Functions { get; init; } = [];

    /// <summary>For a call that only runs functions told elsewhere: the parameters that must have
    /// received one. The others are written in this body.</summary>
    public IReadOnlyList<int>? Runs { get; init; }

    /// <summary>The request to another program that the method called is known to be.</summary>
    public string? Request { get; init; }

    /// <summary>The lock that the call takes or gives back, when its text does nothing else.</summary>
    public string? Lock { get; init; }

    /// <summary>What a mediator is given to send.</summary>
    public Message? Message { get; init; }

    /// <summary>The class that handles what a mediator is given is known, and followed.</summary>
    public bool Handled { get; init; }

    /// <summary>The arguments of the followed method that may be given to a mediator there: the type
    /// of each, or the parameter of this body that it comes from.</summary>
    public IReadOnlyList<(int Parameter, INamedTypeSymbol? Type, int? From)> Gives { get; init; } = [];

    /// <summary>Why the path that goes through here may be wrong.</summary>
    public string? Approximate { get; init; }

    /// <summary>The methods that a person declares this call to lead to.</summary>
    public IReadOnlyList<string>? LeadsTo { get; init; }

    /// <summary>For a method to follow because a call is declared to lead to it: the place of this call.</summary>
    public string? DeclaredAt { get; init; }
}

/// <summary>A function handed to a call: to a library's (<c>Method</c> is null), or to a
/// parameter of a method of the code.</summary>
public sealed record Use(SyntaxNode Call, string? Method, int Parameter);

/// <summary>An event or a request, as the code that gives it to a mediator knows it, and the
/// parameter that it comes from.</summary>
public sealed record Message(ITypeSymbol Type, bool ByReflection, Channel Channel, int? Parameter);

/// <summary>
/// What one body holds: its sites in source order, the methods its calls would run if a class
/// existed for them, and what is only counted.
/// </summary>
public sealed record Body(IReadOnlyList<Site> Sites, IReadOnlyList<IMethodSymbol> Left, int Properties, int Operators)
{
    /// <summary>Where the function that a parameter receives is run or handed on.</summary>
    public required ILookup<int, Use> Parameters { get; init; }

    /// <summary>The events and the requests for a mediator that the body creates.</summary>
    public required IReadOnlyList<INamedTypeSymbol> Messages { get; init; }

    /// <summary>The pieces of code of the body, and the functions of each.</summary>
    public required IReadOnlyList<IOperation> Roots { get; init; }

    public required IReadOnlyList<Functions> Functions { get; init; }
}

/// <summary>Reads method bodies through the compiler's operations, implicit calls included.</summary>
public sealed class Bodies(Code code)
{
    /// <summary>Why a body is not followed.</summary>
    public const string NoClass = "abstract, and no concrete class of the loaded projects derives from it";

    /// <summary>Why a call that leads back to the method that makes it is listed all the same.</summary>
    public const string OnlyItself =
        "the only implementation read is this very method: another class runs, or it calls itself";

    private readonly Dictionary<string, Body> _read = [];
    private readonly Proxies _proxies = new(code);

    /// <summary>The body of a method; run on an object of the class <paramref name="self"/>, when
    /// it is known, its calls to itself go where that class sends them.</summary>
    public Body Of(IMethodSymbol method, INamedTypeSymbol? self = null)
    {
        var key = Key(method, self);
        if (!_read.TryGetValue(key, out var body))
        {
            _read[key] = body = Read(new Reader(code, _proxies, method, self), Roots(method), ImplicitBase(method));
        }

        return body;
    }

    public static string Key(IMethodSymbol method, INamedTypeSymbol? self) =>
        self is null ? Code.Key(method) : $"{Code.Key(method)} as {self.ToDisplayString()}";

    /// <summary>The initializers of a type's static members: no line of the code calls them.</summary>
    public Body Statics(INamedTypeSymbol type) => Read(new Reader(code, _proxies, null, null), Initializers(type, isStatic: true));

    // The base constructor that runs when none is named, and where the type or the constructor
    // that runs it is declared.
    internal static (IMethodSymbol Constructor, SyntaxToken At)? ImplicitBase(IMethodSymbol method)
    {
        if (method.MethodKind != MethodKind.Constructor
            || method.ContainingType.BaseType is not { SpecialType: SpecialType.None } type
            || method.ContainingType.TypeKind != TypeKind.Class
            || type.InstanceConstructors.FirstOrDefault(c => c.Parameters.All(p => p.IsOptional || p.IsParams)) is not { } made)
        {
            return null;
        }

        var node = method.DeclaringSyntaxReferences.Concat(method.ContainingType.DeclaringSyntaxReferences)
            .First().GetSyntax();
        return node switch
        {
            ConstructorDeclarationSyntax { Initializer: null } c => (made, c.Identifier),
            TypeDeclarationSyntax t when t.BaseList?.Types.Any(b => b is PrimaryConstructorBaseTypeSyntax) != true =>
                (made, t.Identifier),
            _ => null,
        };
    }

    internal static IEnumerable<SyntaxNode> Roots(IMethodSymbol method)
    {
        var constructor = method.MethodKind == MethodKind.Constructor;
        var chained = false;
        foreach (var node in method.DeclaringSyntaxReferences.Select(r => r.GetSyntax()))
        {
            switch (node)
            {
                case ConstructorDeclarationSyntax c:
                    chained = c.Initializer.IsKind(SyntaxKind.ThisConstructorInitializer);
                    yield return c;
                    break;
                case TypeDeclarationSyntax { BaseList: { } bases } when constructor:
                    foreach (var b in bases.Types.OfType<PrimaryConstructorBaseTypeSyntax>())
                    {
                        yield return b;
                    }

                    break;
                case BaseMethodDeclarationSyntax or AccessorDeclarationSyntax
                    or ArrowExpressionClauseSyntax or CompilationUnitSyntax:
                    yield return node;
                    break;
            }
        }

        if (constructor && !chained)
        {
            foreach (var i in Initializers(method.ContainingType, isStatic: false))
            {
                yield return i;
            }
        }
    }

    private static IEnumerable<SyntaxNode> Initializers(INamedTypeSymbol type, bool isStatic) =>
        type.GetMembers()
            .Where(m => m.IsStatic == isStatic && m is IFieldSymbol or IPropertySymbol)
            .SelectMany(m => m.DeclaringSyntaxReferences)
            .Select(r => r.GetSyntax() switch
            {
                VariableDeclaratorSyntax v => v.Initializer,
                PropertyDeclarationSyntax p => p.Initializer,
                _ => null,
            })
            .OfType<EqualsValueClauseSyntax>();

    private Body Read(
        Reader reader, IEnumerable<SyntaxNode> roots, (IMethodSymbol Constructor, SyntaxToken At)? before = null)
    {
        if (before is var (constructor, at))
        {
            reader.Constructed(constructor, at);
        }

        foreach (var root in roots)
        {
            var model = code.Model(root.SyntaxTree);
            if (model.GetOperation(root) is { } operation)
            {
                reader.Read(operation, root, model);
            }
        }

        return new Body(
            [.. reader.Sites.OrderBy(s => s.Tree.FilePath.Replace('\\', '/'), StringComparer.Ordinal).ThenBy(s => s.At)],
            reader.Left,
            reader.Properties,
            reader.Operators)
        {
            Parameters = reader.Parameters.ToLookup(p => p.Parameter, p => p.Use),
            Messages = reader.Messages,
            Roots = reader.Roots,
            Functions = reader.All,
        };
    }

    private sealed class Reader(Code code, Proxies proxies, IMethodSymbol? method, INamedTypeSymbol? self)
    {
        private readonly string? _method = method is null ? null : Code.Key(method);
        private SyntaxNode _root = null!;
        private Functions _functions = null!;
        private IOperation _now = null!;
        private Role _role;

        public List<Site> Sites { get; } = [];

        public List<IMethodSymbol> Left { get; } = [];

        public List<(int Parameter, Use Use)> Parameters { get; } = [];

        public List<INamedTypeSymbol> Messages { get; } = [];

        public List<IOperation> Roots { get; } = [];

        public List<Functions> All { get; } = [];

        public int Properties { get; private set; }

        public int Operators { get; private set; }

        public void Read(IOperation operation, SyntaxNode root, SemanticModel model)
        {
            _root = root;
            _functions = new Functions(code, operation, _method);
            Roots.Add(operation);
            All.Add(_functions);
            Parameters.AddRange(_functions.Parameters());
            foreach (var o in operation.DescendantsAndSelf())
            {
                _now = o;
                _role = Role.Call;
                switch (o)
                {
                    // A local function's body is part of the method that holds it.
                    case IInvocationOperation { TargetMethod.MethodKind: MethodKind.LocalFunction }:
                    case IMethodReferenceOperation { Method.MethodKind: MethodKind.LocalFunction }:
                        break;
                    case IInvocationOperation { TargetMethod.MethodKind: MethodKind.DelegateInvoke } i:
                        Outside(i.TargetMethod, i.Syntax, null);
                        Sites[^1] = Sites[^1] with { Runs = _functions.Parameter(i.Instance) is { } run ? [run] : null };
                        break;
                    case IInvocationOperation i:
                        var first = Sites.Count;
                        Called(i.TargetMethod, i.IsVirtual, i.Syntax);
                        if (code.InCode(i.TargetMethod))
                        {
                            break;
                        }

                        Sites[first] = Sites[first] with { Lock = Locks.In(i, _functions), Runs = Strategies.Runs(i, _functions) };
                        if (Mediator.Sends(i.TargetMethod) is { } channel)
                        {
                            var sent = i.Arguments.First(a => a.Parameter?.Ordinal == 0).Value;
                            Sites[first] = Sites[first] with { Message = _functions.Sent(sent, channel) };
                        }

                        break;
                    case IMethodReferenceOperation r:
                        Called(r.Method, r.IsVirtual, r.Syntax);
                        break;
                    case IObjectCreationOperation { Constructor: { } constructor } c:
                        if (constructor.ContainingType is var made && Mediator.IsMessage(made))
                        {
                            Messages.Add(made);
                        }

                        Called(constructor, isVirtual: false, c.Syntax);
                        break;
                    case ITypeParameterObjectCreationOperation:
                        Unbound(o.Syntax, "the type is known when the program runs");
                        break;
                    case IEventAssignmentOperation { EventReference: IEventReferenceOperation e, Adds: true }
                        when !code.InCode(e.Event):
                        _role = Role.Event;
                        Add(
                            $"{Names.Type(e.Event.ContainingType)}.{e.Event.Name}.add", "call",
                            $"{Names.FullType(e.Event.ContainingType)}.{e.Event.Name}.add",
                            null, null, null, e.Syntax);
                        break;
                    case IPropertyReferenceOperation p:
                        Property(p);
                        break;
                    case IForEachLoopOperation { Syntax: CommonForEachStatementSyntax each } f:
                        Enumerated(f, model.GetForEachStatementInfo(each), each);
                        break;
                    case IConversionOperation c:
                        Converted(c);
                        break;
                    case IUsingOperation u:
                        Disposed(u.Resources, u.IsAsynchronous);
                        break;
                    case IUsingDeclarationOperation u:
                        Disposed(u.DeclarationGroup, u.IsAsynchronous);
                        break;
                    case ILockOperation l:
                        Locked(l);
                        break;
                    case ICatchClauseOperation { Syntax: CatchClauseSyntax clause } c:
                        Caught(c, clause, model);
                        break;
                    case IBinaryOperation { OperatorMethod: { } m }:
                        Operator(m, o.Syntax);
                        break;
                    case IUnaryOperation { OperatorMethod: { } m }:
                        Operator(m, o.Syntax);
                        break;
                    case ICompoundAssignmentOperation { OperatorMethod: { } m }:
                        Operator(m, o.Syntax);
                        break;
                    case IIncrementOrDecrementOperation { OperatorMethod: { } m }:
                        Operator(m, o.Syntax);
                        break;
                    case IDynamicInvocationOperation or IDynamicObjectCreationOperation:
                        Late(model.GetSymbolInfo(o.Syntax), o.Syntax);
                        break;
                    case IInvalidOperation when o.Syntax is InvocationExpressionSyntax or BaseObjectCreationExpressionSyntax:
                        Unbound(o.Syntax, "the compiler could not resolve it");
                        break;
                }
            }
        }

        public void Constructed(IMethodSymbol constructor, SyntaxToken at)
        {
            var inCode = code.InCode(constructor);
            Sites.Add(new Site(
                Names.Short(constructor), inCode ? "follow" : "call", Names.Full(constructor), null,
                inCode ? Code.Key(constructor) : null, null, false,
                at.SyntaxTree!, at.SpanStart, at.SpanStart, at.Span.End)
            { FromLibraryBase = !inCode, Role = Role.Base });
        }

        private void Called(IMethodSymbol method, bool isVirtual, SyntaxNode syntax)
        {
            var library = !code.InCode(method);
            // A class of the code may implement a declared request too: the generated one is no less there.
            var on = Receiver(_now);
            var proxy = proxies.Of(method, on);
            var request = proxy.May ? Proxies.Request(method) : Requests.Of(method);
            if (library || request is not null)
            {
                Outside(method, syntax, null);
                Sites[^1] = Sites[^1] with { Request = request, How = proxy is { May: true, Must: false } ? How.Maybe : How.Itself };
            }

            if (proxy.Must)
            {
                return;
            }

            var itself = self is not null && !method.IsStatic && OnItself(_now) ? self : null;
            var (targets, left) = itself is null || !isVirtual
                ? code.Targets(method, isVirtual)
                : (Code.Sent(itself, method) is { IsAbstract: false } m && code.InCode(m) ? [Code.Definition(m)] : [], []);
            Left.AddRange(left);
            if (targets.Count == 0 && !library && request is null)
            {
                if (left.Count > 0)
                {
                    var types = left.Select(m => Names.Type(m.ContainingType));
                    Outside(method, syntax, $"its body is in {string.Join(", ", types)}: {NoClass}");
                }
                else if (Proxies.IsContract(method.ContainingType))
                {
                    Outside(method, syntax, null);
                    Sites[^1] = Sites[^1] with { Request = Proxies.Request(method) };
                }
                else if (!method.IsImplicitlyDeclared)
                {
                    Outside(method, syntax, "no implementation in the loaded projects");
                }

                return;
            }

            // A proxy, a decorator: what it holds is given by code that was not read.
            var alone = !library && request is null && left.Count == 0 && on is not (null or IInstanceReferenceOperation)
                && method.ContainingType.TypeKind == TypeKind.Interface && targets is [var only] && Code.Key(only) == _method;
            if (alone)
            {
                Outside(method, syntax, OnlyItself);
            }

            var first = Sites.Count;
            foreach (var t in targets)
            {
                Follow(t, itself, syntax);
            }

            // Another class may run instead: one of a project that was not read, or a proxy.
            for (var i = left.Count > 0 || proxy.May || alone ? first : Sites.Count; i < Sites.Count; i++)
            {
                Sites[i] = Sites[i] with { How = How.Maybe };
            }
        }

        // Calls the member of an interface on an object given as `type`: the classes of the code
        // that it may be. False when there is none.
        private bool CalledOn(ITypeSymbol type, IMethodSymbol member, SyntaxNode syntax)
        {
            var (targets, left) = code.TargetsOn(type, member);
            Left.AddRange(left);
            foreach (var t in targets)
            {
                Follow(t, null, syntax);
            }

            return targets.Count > 0;
        }

        private void Follow(IMethodSymbol t, INamedTypeSymbol? itself, SyntaxNode syntax)
        {
            if (t.IsExtern)
            {
                Outside(t, syntax, "a native function");
            }
            else if (t is { IsPartialDefinition: true, PartialImplementationPart: null })
            {
                if (NotCompiled(t))
                {
                    return;
                }

                Outside(t, syntax, "no body in the sources: generated code is not read");
            }
            else
            {
                Add(Names.Short(t), "follow", Names.Full(t), null, Code.Key(t), null, syntax);
                Sites[^1] = Sites[^1] with { As = itself, Functions = _functions.Given(_now), Gives = _functions.Messages(_now) };
            }
        }

        // The compiler removes the calls to an optional partial method that nobody wrote. A generator
        // could write it, since none is run here: it would be told what to do by an attribute.
        private static bool NotCompiled(IMethodSymbol t) =>
            t.ReturnsVoid && t.Parameters.All(p => p.RefKind != RefKind.Out) && t.GetAttributes().IsEmpty
            && t.DeclaringSyntaxReferences.All(r => r.GetSyntax() is MethodDeclarationSyntax m
                && !m.Modifiers.Any(k => k.IsKind(SyntaxKind.PrivateKeyword) || k.IsKind(SyntaxKind.PublicKeyword)
                    || k.IsKind(SyntaxKind.InternalKeyword) || k.IsKind(SyntaxKind.ProtectedKeyword)))
            && t.ContainingType.GetAttributes().All(a => a.AttributeClass is { } c && Names.FullType(c).StartsWith("System.", StringComparison.Ordinal));

        private static IOperation? Instance(IOperation o) => o switch
        {
            IInvocationOperation i => i.Instance,
            IMemberReferenceOperation m => m.Instance,
            _ => null,
        };

        private static bool OnItself(IOperation o) =>
            Instance(o) is IInstanceReferenceOperation { ReferenceKind: InstanceReferenceKind.ContainingTypeInstance };

        // The object that a method is called on, before what it is taken for.
        private static IOperation? Receiver(IOperation call)
        {
            var o = Instance(call);
            while (o is IConversionOperation c)
            {
                o = c.Operand;
            }

            return o;
        }

        // An argument is dynamic: what the receiver's type offers is known all the same.
        private void Late(SymbolInfo found, SyntaxNode syntax)
        {
            // One method fits: the compiler gives it as the symbol. Several: as candidates.
            if (found is { CandidateReason: CandidateReason.LateBound, Symbol: IMethodSymbol only })
            {
                Called(only, only.IsVirtual || only.IsAbstract || only.IsOverride, syntax);
            }
            else
            {
                var fit = found.CandidateSymbols.Length;
                Unbound(syntax, fit > 1
                    ? $"dynamic: bound when the program runs, to one of {fit} methods"
                    : "dynamic: bound when the program runs");
            }
        }

        private void Outside(IMethodSymbol method, SyntaxNode syntax, string? unresolved)
        {
            var called = Code.Definition(method);
            var overrides = new List<string>();
            for (var o = called.OverriddenMethod; o is not null; o = o.OverriddenMethod)
            {
                overrides.Add(Names.Full(o));
            }

            Add(Names.Short(called), "call", Names.Full(called), overrides, null, unresolved, syntax);
        }

        private void Property(IPropertyReferenceOperation p)
        {
            // An indexer takes a key and may do anything a call does.
            if (!code.InCode(p.Property) && !p.Property.IsIndexer)
            {
                Properties++;
                return;
            }

            var isVirtual = p.Property.IsVirtual || p.Property.IsAbstract || p.Property.IsOverride;
            var written = p.Parent is IAssignmentOperation a && a.Target == p;
            var alsoRead = p.Parent is ICompoundAssignmentOperation or ICoalesceAssignmentOperation
                or IIncrementOrDecrementOperation;
            if (p.Property.GetMethod is { } get && (!written || alsoRead))
            {
                _role = Role.Get;
                Called(get, isVirtual, p.Syntax);
            }

            if (p.Property.SetMethod is { } set && (written || alsoRead))
            {
                _role = Role.Set;
                Called(set, isVirtual, p.Syntax);
            }
        }

        // The type of the collection says more than the enumerator's: a query is read here,
        // a page of a client library is fetched here.
        private void Enumerated(
            IForEachLoopOperation loop, ForEachStatementInfo info, CommonForEachStatementSyntax each)
        {
            var type = Source(loop.Collection);
            if (type is null or IArrayTypeSymbol or { SpecialType: SpecialType.System_String }
                || info.GetEnumeratorMethod is not { } method)
            {
                return;
            }

            _role = Role.Enumerator;
            if (IsQuery(type))
            {
                Query(each.Expression);
                return;
            }

            IReadOnlyList<IMethodSymbol> started = [];
            if (code.InCode(method))
            {
                started = code.Targets(method, isVirtual: true).Followed;
                Called(method, isVirtual: true, each.Expression);
            }
            else if (code.InCode(type) && CalledOn(type, method, each.Expression))
            {
                started = code.TargetsOn(type, method).Followed;
            }
            else
            {
                Implicit(type, method.Name, each.Expression);
                return;
            }

            // The body of an iterator is all its enumerator does. Another one has its own code.
            if (started.Count > 0 && started.All(m => m.IsIterator))
            {
                return;
            }

            var turn = Sites.Count;
            Step(info.MoveNextMethod, Role.MoveNext);
            Step(info.CurrentProperty?.GetMethod, Role.Current);
            for (var i = turn; i < Sites.Count; i++)
            {
                Sites[i] = Sites[i] with { Loop = true };
            }

            Step(info.DisposeMethod, Role.Dispose);

            // A library's enumerator adds nothing to the line that says where it comes from.
            void Step(IMethodSymbol? m, Role role)
            {
                _role = role;
                if (m is not null && code.InCode(m))
                {
                    Called(m, isVirtual: true, each.Expression);
                }
                else if (m is { ContainingType.TypeKind: TypeKind.Interface })
                {
                    CalledOn(method.ReturnType, m, each.Expression);
                }
            }
        }

        // A query handed over as a plain sequence runs wherever the sequence is read.
        private void Converted(IConversionOperation c)
        {
            if (c.OperatorMethod is { } m)
            {
                Operator(m, c.Syntax);
            }
            else if (c.Parent is not IForEachLoopOperation
                && c.Operand.Type is { } from && IsQuery(from)
                && c.Type is INamedTypeSymbol { TypeKind: TypeKind.Interface } to && !IsQuery(to)
                && to.Name is "IEnumerable" or "IAsyncEnumerable")
            {
                _role = Role.Query;
                Query(c.Operand.Syntax);
            }
        }

        private void Query(SyntaxNode syntax) =>
            Add("IQueryable.GetEnumerator", "call", "System.Linq.IQueryable.GetEnumerator", null, null, null, syntax);

        private void Disposed(IOperation resources, bool isAsynchronous)
        {
            _role = Role.Dispose;
            var name = isAsynchronous ? "DisposeAsync" : "Dispose";
            var disposable = isAsynchronous ? "System.IAsyncDisposable" : "System.IDisposable";
            var held = resources is IVariableDeclarationGroupOperation group
                ? group.Declarations.SelectMany(d => d.Declarators)
                    .Select(d => (Type: (ITypeSymbol?)d.Symbol.Type, d.Syntax))
                : [(Source(resources), resources.Syntax)];
            foreach (var (type, syntax) in held)
            {
                if (type is null)
                {
                    continue;
                }

                // The interface's method runs, even when a public one has the same name.
                var member = type.AllInterfaces.FirstOrDefault(i => Names.FullType(i) == disposable)?.GetMembers(name)[0];
                if (code.InCode(type) && member is IMethodSymbol m && CalledOn(type, m, syntax))
                {
                    continue;
                }

                var method = Declared(type, name);
                if (method is not null && code.InCode(type))
                {
                    Called(method, isVirtual: true, syntax);
                }
                else
                {
                    Implicit(type, name, syntax, method);
                }
            }
        }

        // A lock on an object enters its monitor; System.Threading.Lock has its own scope.
        private void Locked(ILockOperation l)
        {
            _role = Role.Lock;
            var own = Names.FullType(l.LockedValue.Type) == "System.Threading.Lock";
            Add(
                own ? "Lock.EnterScope" : "Monitor.Enter", "call",
                own ? "System.Threading.Lock.EnterScope" : "System.Threading.Monitor.Enter",
                null, null, null, l.LockedValue.Syntax);
        }

        private static IMethodSymbol? Declared(ITypeSymbol type, string name)
        {
            for (var t = type; t is not null; t = t.BaseType)
            {
                if (t.GetMembers(name).OfType<IMethodSymbol>().FirstOrDefault(m => m.Parameters.Length == 0) is { } m)
                {
                    return m;
                }
            }

            return null;
        }

        private void Implicit(ITypeSymbol type, string name, SyntaxNode syntax, IMethodSymbol? method = null)
        {
            var callee = $"{Names.FullType(type)}.{name}";
            var overrides = new List<string>();
            for (var o = method; o is not null; o = o.OverriddenMethod)
            {
                if (Names.Full(o) != callee)
                {
                    overrides.Add(Names.Full(o));
                }
            }

            Add($"{Names.Type(type)}.{name}", "call", callee, overrides, null, null, syntax);
        }

        private void Operator(IMethodSymbol method, SyntaxNode syntax)
        {
            _role = Role.Operator;
            if (code.InCode(method))
            {
                Called(method, isVirtual: false, syntax);
            }
            else
            {
                Operators++;
            }
        }

        private void Caught(ICatchClauseOperation c, CatchClauseSyntax clause, SemanticModel model)
        {
            var flow = model.AnalyzeControlFlow(clause.Block);
            var ends = flow is not { Succeeded: true }
                || flow.EndPointIsReachable || flow.ExitPoints.Length > 0 || flow.ReturnStatements.Length > 0;
            if (ends)
            {
                var bare = clause.Declaration is null;
                Sites.Add(new Site(
                    $"catch {(bare ? "Exception" : Names.Type(c.ExceptionType))}",
                    "catch",
                    bare ? "System.Exception" : Names.FullType(c.ExceptionType),
                    null,
                    null,
                    null,
                    InLoop(clause),
                    clause.SyntaxTree,
                    clause.SpanStart,
                    clause.SpanStart,
                    clause.Block.SpanStart)
                { Node = clause, Op = _now, Role = Role.Catch, HandedTo = _functions.Around(_now) });
            }
        }

        private void Unbound(SyntaxNode syntax, string why)
        {
            var name = syntax switch
            {
                InvocationExpressionSyntax i => NameOf(i.Expression)?.ToString() ?? i.Expression.ToString(),
                ObjectCreationExpressionSyntax c => c.Type + ".new",
                _ => "new",
            };
            Add($"?{name}", "call", $"?{name}", null, null, why, syntax);
        }

        private void Add(
            string name,
            string form,
            string callee,
            IReadOnlyList<string>? overrides,
            string? follow,
            string? unresolved,
            SyntaxNode syntax)
        {
            // A chain a.B().C() starts at `a` for both calls: the name tells them apart.
            var at = (syntax switch
            {
                InvocationExpressionSyntax i => NameOf(i.Expression) ?? i.Expression,
                MemberAccessExpressionSyntax m => m.Name,
                _ => syntax,
            }).SpanStart;
            Sites.Add(new Site(
                name, form, callee, overrides is { Count: > 0 } ? overrides : null, follow, unresolved,
                InLoop(syntax), syntax.SyntaxTree, at, syntax.SpanStart, syntax.Span.End)
            {
                Node = syntax,
                Op = _now,
                Role = _role,
                HandedTo = _functions.Around(_now),
            });
        }

        private static SyntaxNode? NameOf(ExpressionSyntax e) => e switch
        {
            MemberAccessExpressionSyntax m => m.Name,
            MemberBindingExpressionSyntax b => b.Name,
            SimpleNameSyntax n => n,
            _ => null,
        };

        private bool InLoop(SyntaxNode node)
        {
            for (var n = node; n != _root && n.Parent is { } parent; n = parent)
            {
                var repeated = parent switch
                {
                    WhileStatementSyntax or DoStatementSyntax => true,
                    CommonForEachStatementSyntax f => n == f.Statement,
                    ForStatementSyntax f => n != f.Declaration && !f.Initializers.Contains(n),
                    _ => false,
                };
                if (repeated)
                {
                    return true;
                }
            }

            return false;
        }

        // The type before the conversions the compiler adds.
        private static ITypeSymbol? Source(IOperation o)
        {
            while (o is IConversionOperation { IsImplicit: true } c)
            {
                o = c.Operand;
            }

            return o.Type;
        }

        private static bool IsQuery(ITypeSymbol t) =>
            t.AllInterfaces.Prepend(t).Any(i => i.Name == "IQueryable"
                && i.ContainingNamespace?.ToDisplayString() == "System.Linq");
    }
}
