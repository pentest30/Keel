using System.Text.Json;
using System.Text.Json.Serialization;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp.Syntax;
using Microsoft.CodeAnalysis.Operations;

namespace Keel.CSharpEffects;

/// <summary>
/// The ways through one method: points and what follows each. <c>Of</c> names the method as the
/// paths reach it, <c>Place</c> the method when that differs; <c>Leads</c> gives the flow of each
/// hop that is followed. <c>Unknown</c> says why there are no points; <c>Unplaced</c> are the hops
/// that no way leads to.
/// </summary>
public sealed record Flow(
    string Of,
    string? Place,
    string Source,
    SortedDictionary<string, string>? Leads,
    IReadOnlyList<Point>? Points,
    IReadOnlyList<string>? Unplaced,
    string? Unknown);

/// <summary>A function that runs from a point on: nobody knows when, or whether.</summary>
public sealed record Fork(int To, string Why);

/// <summary>The calls that found nothing in a cache, and those that gave what is put there.</summary>
public sealed record Filled(IReadOnlyList<string> Read, IReadOnlyList<string> From);

/// <summary>
/// One point of a flow. The first three are the start, the normal end and the end by an exception.
/// docs/effects-format.md says what each field means.
/// </summary>
[JsonConverter(typeof(OnOneLine))]
public sealed class Point
{
    public int Line { get; set; }

    public List<string>? Calls { get; set; }

    public List<string>? OneOf { get; set; }

    public List<string>? Maybe { get; set; }

    public string? Quote { get; set; }

    public Filled? Fills { get; set; }

    public string? Later { get; set; }

    public List<string>? Over { get; set; }

    public List<string>? Reads { get; set; }

    public string? Waits { get; set; }

    public bool Cancel { get; set; }

    public string? Test { get; set; }

    public List<string>? Is { get; set; }

    public bool Loop { get; set; }

    public string? Catch { get; set; }

    public string? Yields { get; set; }

    public bool Again { get; set; }

    public List<Fork>? Forks { get; set; }

    public List<int>? Next { get; set; }

    public List<int>? Throws { get; set; }

    [JsonIgnore]
    public bool IsEmpty => Calls is null && OneOf is null && Maybe is null && Over is null && Reads is null
        && Waits is null && Test is null && Catch is null && Yields is null && !Again && Forks is null
        && Throws is null && Next is { Count: 1 };

    private sealed class OnOneLine : JsonConverter<Point>
    {
        private static readonly JsonSerializerOptions Fields = new(Inventory.Options) { WriteIndented = false };

        public override Point Read(ref Utf8JsonReader reader, Type type, JsonSerializerOptions options) =>
            throw new NotSupportedException();

        public override void Write(Utf8JsonWriter writer, Point value, JsonSerializerOptions options)
        {
            var fields = new Dictionary<string, object>();
            foreach (var p in typeof(Point).GetProperties())
            {
                if (p.Name != nameof(IsEmpty) && p.GetValue(value) is { } v and not (0 or false))
                {
                    fields[JsonNamingPolicy.SnakeCaseLower.ConvertName(p.Name)] = v;
                }
            }

            writer.WriteRawValue("\n        " + JsonSerializer.Serialize(fields, Fields));
        }
    }
}

/// <summary>Why a method has no flow.</summary>
public sealed class RefusedFlow(string why) : Exception(why);

/// <summary>
/// Builds the flow of one body from the compiler's operations, from the end to the start: what
/// comes after a piece of code is known when it is read. A <c>finally</c> is copied on each way
/// that crosses it, a local function where it is called.
/// </summary>
public sealed class FlowBuilder
{
    private const int Start = 0, End = 1, Thrown = 2;
    private const int MostPoints = 20_000;
    private const string WhileRead = "it runs while the sequence is read";

    private readonly Code _code;
    private readonly Body _body;
    private readonly Dictionary<(IOperation? Op, Role Role), List<(Site Site, string Hop)>> _sites = [];
    private readonly List<string> _hops;
    private readonly HashSet<IOperation> _matters = [];
    private readonly Dictionary<IOperation, List<string>> _over = [];
    private readonly Dictionary<IOperation, Fate> _fates = [];
    private readonly Dictionary<IOperation, Fills> _fills = [];
    private readonly Dictionary<ISymbol, (int To, Scope Scope)> _labels = new(SymbolEqualityComparer.Default);
    private readonly HashSet<ISymbol> _inlined = new(SymbolEqualityComparer.Default);
    private readonly List<Point> _points = [];
    private Scope _scope;
    private Frame _frame;

    // What a way out of a piece of code runs first, and where an exception of a type goes (of any
    // type when it is not known).
    private sealed record Scope(Scope? Outer, Func<int, int> Leave, Func<ITypeSymbol?, List<int>> Catch);

    // The function being read: where it returns to, and whether a task it returns is awaited there.
    private sealed record Frame(int ReturnTo, Scope Scope, bool TaskIsOver);

    // When what a call starts is over: when it returns, or at these operations; Later says why not
    // at once.
    private sealed record Fate(string? Later, IReadOnlyList<IOperation> At, IReturnOperation? Returned = null);

    private FlowBuilder(Code code, Body body, IReadOnlyList<(Site Site, string Hop)> sites)
    {
        (_code, _body) = (code, body);
        _hops = [.. sites.Select(s => s.Hop)];
        foreach (var s in sites)
        {
            var key = (s.Site.Op, s.Site.Role);
            if (!_sites.TryGetValue(key, out var group))
            {
                _sites[key] = group = [];
            }

            group.Add(s);
        }

        _scope = new Scope(null, n => n, _ => [Thrown]);
        _frame = null!;
    }

    /// <summary>The points of a body, and the hops that none holds.</summary>
    public static (IReadOnlyList<Point> Points, IReadOnlyList<string> Unplaced) Build(
        Code code, IMethodSymbol method, Body body, IReadOnlyList<(Site Site, string Hop)> sites)
    {
        var b = new FlowBuilder(code, body, sites);
        b.Prepare();
        for (var i = 0; i < 3; i++)
        {
            b.New(new Point());
        }

        b._frame = new Frame(End, b._scope, !method.IsAsync && IsAwaitable(method.ReturnType));
        // The initializers run before the base constructor, and it before the body.
        var first = body.Roots.Where(r => r.Syntax is EqualsValueClauseSyntax).ToList();
        var then = body.Roots.Except(first).ToList();
        var next = b.All(then, End);
        next = b.At(null, Role.Base, next);
        next = b.All(first, next);
        b._points[Start].Next = [next];
        return b.Numbered();
    }

    private int All(IReadOnlyList<IOperation> operations, int next)
    {
        for (var i = operations.Count - 1; i >= 0; i--)
        {
            next = Read(operations[i], next);
        }

        return next;
    }

    // What holds nothing to place is skipped, its tests too.
    private void Prepare()
    {
        void Matters(IOperation? o)
        {
            for (; o is not null && _matters.Add(o); o = o.Parent)
            {
            }
        }

        foreach (var (key, _) in _sites)
        {
            Matters(key.Op);
        }

        foreach (var o in _body.Roots.SelectMany(r => r.DescendantsAndSelf()))
        {
            switch (o)
            {
                case IReturnOperation { IsImplicit: true, ReturnedValue: null }:
                    break;
                case IReturnOperation or IThrowOperation or IBranchOperation or IAwaitOperation:
                case IInvocationOperation { TargetMethod.MethodKind: MethodKind.LocalFunction }:
                case IMethodReferenceOperation { Method.MethodKind: MethodKind.LocalFunction }:
                    Matters(o);
                    break;
            }
        }

        foreach (var ((op, role), group) in _sites)
        {
            if (op is null || role is not (Role.Call or Role.Get or Role.Enumerator))
            {
                continue;
            }

            var fate = FateOf(op, group);
            _fates[op] = fate;
            foreach (var at in fate.At)
            {
                if (!_over.TryGetValue(at, out var over))
                {
                    _over[at] = over = [];
                }

                over.AddRange(group.Where(s => s.Site.DeclaredAt is null).Select(s => s.Hop));
            }
        }
    }

    // ------------------------------------------------------------ when a call is over

    private static readonly Fate Now = new(null, []);

    private Fate FateOf(IOperation op, List<(Site Site, string Hop)> group)
    {
        var targets = group.Where(s => s.Site is { Follow: not null, DeclaredAt: null })
            .Select(s => _code.Methods[s.Site.Follow!]).ToList();
        if (targets.Any(t => t.IsIterator))
        {
            // The loop asks for the enumerator, or goes through what this call gives.
            var each = op as IForEachLoopOperation ?? Up(op, out _) as IForEachLoopOperation;
            return new Fate(WhileRead, each is not null && (op == each || Under(op, each.Collection)) ? [each] : []);
        }

        if (targets.Any(t => t is { IsAsync: true, ReturnsVoid: true }))
        {
            return new Fate("async void: nobody can await it", []);
        }

        return op is IMethodReferenceOperation or ILoopOperation or IInvocationOperation { TargetMethod.Name: "ConfigureAwait" } || !IsAwaitable(op.Type)
            ? Now
            : Awaited(op, []);
    }

    private static bool Under(IOperation o, IOperation top)
    {
        for (var p = o; p is not null; p = p.Parent)
        {
            if (p == top)
            {
                return true;
            }
        }

        return false;
    }

    // Where the task that `o` gives is awaited. `seen` are the locals already looked at.
    private Fate Awaited(IOperation o, HashSet<ISymbol> seen)
    {
        var user = Up(o, out var direct);
        switch (user)
        {
            case IAwaitOperation:
            case IInvocationOperation or IPropertyReferenceOperation when Blocks(user, o):
                return direct ? new Fate(null, [user]) : new Fate("awaited later", [user]);
            case IReturnOperation { Kind: OperationKind.Return } r:
                return new Fate("over when the method ends: its task is returned", [], r);
            case IInvocationOperation i when IsWhenAll(i.TargetMethod):
                var all = Awaited(i, seen);
                return new Fate("given to Task.WhenAll", all is { Later: null } ? [i] : all.At);
            case IVariableDeclaratorOperation d when !_body.Functions.Any(f => f.Assigned(d.Symbol)) && seen.Add(d.Symbol):
                var uses = _body.Roots.SelectMany(r => r.DescendantsAndSelf()).OfType<ILocalReferenceOperation>()
                    .Where(l => SymbolEqualityComparer.Default.Equals(l.Local, d.Symbol))
                    .Select(l => Awaited(l, seen)).Where(f => f.At.Count > 0).ToList();
                return uses.Count == 0
                    ? new Fate("not awaited here", [])
                    : new Fate(uses.Select(f => f.Later).FirstOrDefault(l => l is not null) ?? "awaited later",
                        [.. uses.SelectMany(f => f.At).Distinct()]);
            default:
                return new Fate("not awaited here", []);
        }
    }

    // The operation that uses the value `o` gives; direct when it does so at once.
    private static IOperation? Up(IOperation o, out bool direct)
    {
        direct = true;
        for (var (child, p) = (o, o.Parent); ; (child, p) = (p, p.Parent))
        {
            switch (p)
            {
                case IConversionOperation or IParenthesizedOperation:
                case IInvocationOperation { TargetMethod.Name: "ConfigureAwait" or "AsTask" or "GetAwaiter" } i when i.Instance == child:
                case IArgumentOperation { Parent: IInvocationOperation { TargetMethod: { Name: "ConfigureAwait", IsExtensionMethod: true } } }:
                case IInvocationOperation { TargetMethod: { Name: "ConfigureAwait", IsExtensionMethod: true } }:
                case IVariableInitializerOperation:
                    break;
                case IConditionalAccessOperation c when c.WhenNotNull == child:
                case ICoalesceOperation:
                case IConditionalOperation t when t.Condition != child:
                case ISwitchExpressionArmOperation or ISwitchExpressionOperation:
                case IArgumentOperation { Parent: IInvocationOperation w } when IsWhenAll(w.TargetMethod):
                case IArrayInitializerOperation or IArrayCreationOperation or ICollectionExpressionOperation:
                    direct = false;
                    break;
                default:
                    return p;
            }
        }
    }

    private static bool IsWhenAll(IMethodSymbol m) => Names.Full(m) == "System.Threading.Tasks.Task.WhenAll";

    // task.Wait(), task.Result and task.GetAwaiter().GetResult() end with the task.
    private static bool Blocks(IOperation user, IOperation task) => user switch
    {
        IInvocationOperation { TargetMethod: { Name: "Wait" or "GetResult" } } i => i.Instance is { } held && Under(task, held),
        IPropertyReferenceOperation { Property.Name: "Result" } p => p.Instance is { } held && Under(task, held),
        _ => false,
    };

    private static bool IsAwaitable(ITypeSymbol? t)
    {
        for (; t is not null; t = t.BaseType)
        {
            if (t.GetMembers("GetAwaiter").Length > 0)
            {
                return true;
            }
        }

        return false;
    }

    // ------------------------------------------------------------ points

    private int New(Point p)
    {
        if (_points.Count >= MostPoints)
        {
            throw new RefusedFlow($"more than {MostPoints} points");
        }

        _points.Add(p);
        return _points.Count - 1;
    }

    private T In<T>(Scope scope, Func<T> read)
    {
        var before = _scope;
        _scope = scope;
        try
        {
            return read();
        }
        finally
        {
            _scope = before;
        }
    }

    // From here to a point of an outer scope: the inner `finally` runs first.
    private int Leave(int to, Scope until)
    {
        var crossed = new Stack<Scope>();
        for (var s = _scope; s != until; s = s.Outer!)
        {
            crossed.Push(s);
        }

        return crossed.Aggregate(to, (n, s) => s.Leave(n));
    }

    private int Raise(List<int> to) => New(new Point { Throws = to });

    // The scope of a try with this `finally`.
    private Scope Finally(Func<int, int> read)
    {
        var outer = _scope;
        var copies = new Dictionary<int, int>();
        var raised = new Dictionary<string, List<int>>();
        int Copy(int next) => copies.TryGetValue(next, out var known) ? known : copies[next] = In(outer, () => read(next));
        return new Scope(outer, Copy, type =>
        {
            var to = outer.Catch(type);
            var key = string.Join(',', to);
            return raised.TryGetValue(key, out var known) ? known : raised[key] = [Copy(Raise(to))];
        });
    }

    private int Test(IOperation at, string quote, int next, params (string Is, int To)[] sides) =>
        sides.All(s => s.To == next)
            ? next
            : New(new Point
            {
                Line = LineOf(at.Syntax),
                Test = quote,
                Is = [.. sides.Select(s => s.Is)],
                Next = [.. sides.Select(s => s.To)],
            });

    private static int LineOf(SyntaxNode n) => n.GetLocation().GetLineSpan().StartLinePosition.Line + 1;

    private static string Quoted(SyntaxNode n) => Walker.Excerpt(n.SyntaxTree, n.SpanStart, n.Span.End, n.SpanStart).Quote;

    private static string Quoted(SyntaxTree tree, int start, int end) => Walker.Excerpt(tree, start, end, start).Quote;

    // The sites of an operation, then what follows.
    private int At(IOperation? op, Role role, int next)
    {
        if (!_sites.TryGetValue((op, role), out var group))
        {
            return next;
        }

        // `using var a = .., b = ..` disposes each, the last first.
        return role == Role.Dispose
            ? group.GroupBy(s => s.Site.Node).Aggregate(next, (n, one) => Called(op, [.. one], n))
            : Called(op, group, next);
    }

    // The hops of the two calls that make this one the filling of a cache.
    private Filled? Filling(IInvocationOperation set)
    {
        IOperation root = set;
        while (root.Parent is { } p)
        {
            root = p;
        }

        var i = _body.Roots.ToList().IndexOf(root);
        if (i < 0)
        {
            return null;
        }

        if (!_fills.TryGetValue(root, out var fills))
        {
            _fills[root] = fills = new Fills(_body.Functions[i], root);
        }

        List<string> Hops(IOperation o) => [.. _sites.GetValueOrDefault((o, Role.Call))?.Select(s => s.Hop) ?? []];
        return fills.Of(set) is { } fill && Hops(fill.Read) is { Count: > 0 } read && Hops(fill.From) is { Count: > 0 } from
            ? new Filled(read, from) : null;
    }

    private int Called(IOperation? op, List<(Site Site, string Hop)> group, int next)
    {
        var first = group[0].Site;
        var (line, _, quote) = Walker.Excerpt(first.Tree, first.Start, first.End, first.At);
        var point = new Point { Line = line, Next = [next] };
        var own = group.Where(s => s.Site.DeclaredAt is null).ToList();
        List<string>? Hops(How how) =>
            own.Where(s => s.Site.How == how).Select(s => s.Hop).ToList() is { Count: > 0 } hops ? hops : null;
        (point.Calls, point.OneOf, point.Maybe) = (Hops(How.Itself), Hops(How.OneOf), Hops(How.Maybe));
        if (point.Calls is { Count: > 1 } several && own.Where(s => s.Site.How == How.Itself).All(s => s.Site.Handles is false))
        {
            // The object decides which one runs.
            (point.Calls, point.OneOf) = (null, [.. several, .. point.OneOf ?? []]);
        }

        point.Quote = point.OneOf is null ? null : quote;
        point.Fills = first.Role == Role.Call && op is IInvocationOperation set ? Filling(set) : null;
        if (first.Role is Role.Catch)
        {
            return New(point);
        }

        if (op is not null && first.Role is Role.Call or Role.Get && _over.TryGetValue(op!, out var over))
        {
            point.Over = over;
        }

        if (op is not null && first.Role is Role.Call or Role.Get or Role.Enumerator && _fates.GetValueOrDefault(op!) is { } fate)
        {
            point.Later = fate.Later;
            if (fate.Returned is not null && _frame.TaskIsOver)
            {
                // Over where the function returns: at once, unless a `finally` comes before.
                if (Leave(_frame.ReturnTo, _frame.Scope) == _frame.ReturnTo)
                {
                    point.Later = null;
                }
            }
            else if (fate.Returned is not null)
            {
                point.Later = "not awaited here";
            }
        }

        point.Cancel = op is IInvocationOperation i
            && i.Arguments.Any(a => a.ArgumentKind != ArgumentKind.DefaultValue
                && Names.FullType(a.Parameter?.Type) == "System.Threading.CancellationToken");
        point.Throws = first.Callee.EndsWith(".ConfigureAwait", StringComparison.Ordinal) || RunsNoCode(op, first.Role)
            ? null
            : _scope.Catch(null);
        foreach (var (_, hop) in group.Where(s => s.Site.DeclaredAt is not null))
        {
            var to = New(new Point { Line = line, Calls = [hop], Throws = [Thrown] });
            (point.Forks ??= []).Add(new Fork(to, "declared by hand"));
        }

        return New(point);
    }

    // `{ get; set; }`: the compiler reads or writes a field.
    private static bool RunsNoCode(IOperation? op, Role role)
    {
        if (role is not (Role.Get or Role.Set)
            || op is not IPropertyReferenceOperation { Property: { IsVirtual: false, IsAbstract: false, IsOverride: false } p })
        {
            return false;
        }

        var accessor = (role == Role.Get ? p.GetMethod : p.SetMethod)?.DeclaringSyntaxReferences ?? [];
        return accessor.All(r => r.GetSyntax() is ParameterSyntax or AccessorDeclarationSyntax { Body: null, ExpressionBody: null })
            && p.ContainingType.GetMembers().OfType<IFieldSymbol>()
                .Any(f => SymbolEqualityComparer.Default.Equals(f.AssociatedSymbol, p));
    }

    // ------------------------------------------------------------ the code

    private int Read(IOperation? o, int next)
    {
        if (o is null || !_matters.Contains(o))
        {
            return next;
        }

        switch (o)
        {
            case IBlockOperation b:
                return Block(b.Operations, 0, next);
            case ILocalFunctionOperation:
                return next;
            case IConditionalOperation c:
                return Either(c.Condition, Read(c.WhenTrue, next), Read(c.WhenFalse, next), next);
            case IBinaryOperation { OperatorKind: BinaryOperatorKind.ConditionalAnd or BinaryOperatorKind.ConditionalOr } b:
                var right = Read(b.RightOperand, next);
                return b.OperatorKind == BinaryOperatorKind.ConditionalAnd
                    ? Either(b.LeftOperand, right, next, next)
                    : Either(b.LeftOperand, next, right, next);
            case ICoalesceOperation c:
                return Read(c.Value, Test(c, $"{Quoted(c.Value.Syntax)} ??", next,
                    ("not null", next), ("null", Read(c.WhenNull, next))));
            case ICoalesceAssignmentOperation c:
                var missing = Read(c.Value, At(c.Target, Role.Set, next));
                return Target(c.Target, At(c.Target, Role.Get, Test(c, $"{Quoted(c.Target.Syntax)} ??=", next,
                    ("not null", next), ("null", missing))));
            case IConditionalAccessOperation c:
                return Read(c.Operation, Test(c, $"{Quoted(c.Operation.Syntax)}?.", next,
                    ("not null", Read(c.WhenNotNull, next)), ("null", next)));
            case ISwitchOperation s:
                return Switch(s, next);
            case ISwitchExpressionOperation s:
                return Switch(s, next);
            case ILoopOperation l:
                return Loop(l, next);
            case ITryOperation t:
                return Try(t, next);
            case IUsingOperation u:
                return Read(u.Resources, Held(u, n => Read(u.Body, n), next));
            case ILockOperation l:
                return Read(l.LockedValue, At(l, Role.Lock, Read(l.Body, next)));
            case IReturnOperation { Kind: OperationKind.YieldReturn } y:
                return Read(y.ReturnedValue, New(new Point { Line = LineOf(y.Syntax), Yields = Quoted(y.Syntax), Next = [next] }));
            case IReturnOperation r:
                return Return(r);
            case IThrowOperation t:
                // An object made here has this very type; another one may be of a type that derives.
                var made = Made(t.Exception);
                return Read(t.Exception, Raise(_scope.Catch(made)));
            case IBranchOperation b:
                return b.BranchKind != BranchKind.GoTo && _labels.TryGetValue(b.Target, out var label)
                    ? Leave(label.To, label.Scope)
                    : throw new RefusedFlow("goto");
            case IAwaitOperation a:
                return Wait(a, next);
            case IAnonymousFunctionOperation or IMethodReferenceOperation:
                return Function(o, next, Given(o));
            case ISimpleAssignmentOperation { Target: IPropertyReferenceOperation p } a:
                return Target(p, Read(a.Value, At(p, Role.Set, next)));
            case ICompoundAssignmentOperation a:
                return Target(a.Target, At(a.Target, Role.Get, Read(a.Value, At(a, Role.Operator, At(a.Target, Role.Set, next)))));
            case IIncrementOrDecrementOperation i:
                return Target(i.Target, At(i.Target, Role.Get, At(i, Role.Operator, At(i.Target, Role.Set, next))));
            case IObjectCreationOperation c:
                return All(c.Arguments, At(c, Role.Call, Read(c.Initializer, next)));
            case IInvocationOperation { TargetMethod.MethodKind: MethodKind.LocalFunction } i:
                return All([.. i.ChildOperations], Local(i, next));
            case IInvocationOperation i when Runs(i) is { } library && Only(i) is { } function:
                return Run(i, function, library, next);
            case IInterpolatedStringHandlerCreationOperation { HandlerCreationHasSuccessParameter: true } h:
                // The handler may ask for no text: what the text calls does not run then.
                return Read(h.HandlerCreation, New(new Point { Next = [Read(h.Content, next), next] }));
            default:
                next = Roles.Aggregate(next, (n, r) => At(o, r, n));
                return All([.. o.ChildOperations], next);
        }
    }

    // What an operation does once its parts are read. The other roles are placed where they run.
    private static readonly Role[] Roles = [Role.Call, Role.Get, Role.Operator, Role.Event, Role.Query];

    private int Block(IReadOnlyList<IOperation> all, int from, int next)
    {
        for (var i = from; i < all.Count; i++)
        {
            if (all[i] is IUsingDeclarationOperation u)
            {
                next = Read(u.DeclarationGroup, Held(u, n => Block(all, i + 1, n), next));
                return All([.. all.Skip(from).Take(i - from)], next);
            }
        }

        return All([.. all.Skip(from)], next);
    }

    // The parts of a property or an array element that is written, not its own accessors.
    private int Target(IOperation target, int next) =>
        target is IPropertyReferenceOperation ? All([.. target.ChildOperations], next) : Read(target, next);

    private int Either(IOperation condition, int yes, int no, int next) =>
        condition.ConstantValue is { HasValue: true, Value: bool known }
            ? known ? yes : no
            : Read(condition, yes == no ? yes : Test(condition, Quoted(condition.Syntax), next, ("true", yes), ("false", no)));

    // The condition of a loop: its test is one of a turn, what comes before the test is not.
    private int While(IOperation condition, int yes, int no)
    {
        var before = _points.Count;
        var entry = Either(condition, yes, no, no);
        foreach (var p in _points.Skip(before).Where(p => p.Test == Quoted(condition.Syntax)))
        {
            p.Loop = true;
        }

        return entry;
    }

    private int Switch(ISwitchOperation s, int next)
    {
        _labels[s.ExitLabel] = (next, _scope);
        var sides = new List<(string, int)>();
        var hasDefault = false;
        foreach (var c in s.Cases)
        {
            hasDefault |= c.Clauses.Any(l => l is IDefaultCaseClauseOperation);
            sides.Add((string.Join(", ", c.Clauses.Select(l => Quoted(l.Syntax).TrimEnd(':').TrimEnd())), Block(c.Body, 0, next)));
        }

        if (!hasDefault)
        {
            sides.Add(("no case", next));
        }

        var quote = s.Syntax is SwitchStatementSyntax w ? Quoted(w.SyntaxTree, w.SpanStart, w.OpenBraceToken.SpanStart) : "switch";
        next = Test(s, quote, next, [.. sides]);
        // A guard runs before the choice is made, if the cases before it do not match.
        foreach (var guard in s.Cases.SelectMany(c => c.Clauses).Reverse())
        {
            next = Perhaps(guard, next);
        }

        return Read(s.Value, next);
    }

    private int Switch(ISwitchExpressionOperation s, int next)
    {
        var sides = s.Arms.Select(a => (Quoted(a.Pattern.Syntax), Read(a.Value, next))).ToList();
        if (!s.IsExhaustive)
        {
            sides.Add(("no arm", Raise(_scope.Catch(null))));
        }

        var quote = s.Syntax is SwitchExpressionSyntax w ? $"{Quoted(w.GoverningExpression)} switch" : "switch";
        next = Test(s, quote, next, [.. sides]);
        foreach (var arm in s.Arms.Reverse())
        {
            next = Perhaps(arm.Guard, Perhaps(arm.Pattern, next));
        }

        return Read(s.Value, next);
    }

    private int Perhaps(IOperation? o, int next) =>
        Read(o, next) is var read && read != next ? New(new Point { Next = [read, next] }) : next;

    private int Loop(ILoopOperation l, int next)
    {
        var head = New(new Point());
        var bottom = New(new Point { Again = true, Next = [head] });
        _labels[l.ExitLabel] = (next, _scope);
        _labels[l.ContinueLabel] = (bottom, _scope);
        switch (l)
        {
            case IWhileLoopOperation { ConditionIsTop: true } w:
                _points[head].Next = [While(w.Condition!, Read(w.Body, bottom), next)];
                return head;
            case IWhileLoopOperation w:
                var condition = While(w.Condition!, bottom, next);
                _labels[l.ContinueLabel] = (condition, _scope);
                _points[head].Next = [Read(w.Body, condition)];
                return head;
            case IForLoopOperation f:
                var step = All(f.AtLoopBottom, bottom);
                _labels[l.ContinueLabel] = (step, _scope);
                var body = Read(f.Body, step);
                _points[head].Next = [f.Condition is null ? body : While(f.Condition, body, next)];
                return All(f.Before, head);
            case IForEachLoopOperation f:
                return Read(f.Collection, At(f, Role.Enumerator, Held(f, n => Each(f, head, bottom, n), next)));
            default:
                throw new RefusedFlow("a loop of a kind the reader does not know");
        }
    }

    private int Each(IForEachLoopOperation f, int head, int bottom, int next)
    {
        // The labels lead out of the scope that disposes the enumerator.
        _labels[f.ContinueLabel] = (bottom, _scope);
        var each = (CommonForEachStatementSyntax)f.Syntax;
        var body = At(f, Role.Current, Read(f.Body, bottom));
        // The sequence of an iterator of the code is over when it gives no more.
        var done = _over.GetValueOrDefault(f);
        var ended = done is null ? next : New(new Point { Over = done, Next = [next] });
        var test = New(new Point
        {
            Line = LineOf(each),
            Test = Quoted(each.SyntaxTree, each.SpanStart, each.CloseParenToken.Span.End),
            Is = ["an item", "no more"],
            Loop = true,
            Next = [body, ended],
        });
        if (!InMemory(f.Collection))
        {
            _points[test].Reads = done ?? _sites.GetValueOrDefault((f, Role.Enumerator))?.Select(s => s.Hop).ToList();
            _points[test].Throws = _points[test].Reads is null ? null : _scope.Catch(null);
        }

        _points[head].Next = [At(f, Role.MoveNext, test)];
        return head;
    }

    // An array, a string or a collection that knows its count: moving on calls nothing outside.
    private static bool InMemory(IOperation collection)
    {
        while (collection is IConversionOperation { IsImplicit: true } c)
        {
            collection = c.Operand;
        }

        return collection.Type is null or IArrayTypeSymbol or { SpecialType: SpecialType.System_String }
            || collection.Type.AllInterfaces.Append(collection.Type).Any(i =>
                Names.FullType(i) is "System.Collections.ICollection" or "System.Collections.Generic.ICollection"
                    or "System.Collections.Generic.IReadOnlyCollection");
    }

    // Code that ends with the disposal of what `owner` holds, whatever the way out.
    private int Held(IOperation owner, Func<int, int> read, int next)
    {
        if (!_sites.ContainsKey((owner, Role.Dispose)))
        {
            return read(next);
        }

        var scope = Finally(n => At(owner, Role.Dispose, n));
        return In(scope, () => read(scope.Leave(next)));
    }

    private int Try(ITryOperation t, int next)
    {
        var outer = t.Finally is { } last ? Finally(n => Read(last, n)) : _scope;
        var after = t.Finally is null ? next : outer.Leave(next);
        var clauses = new List<(ITypeSymbol? Type, bool Always, int Entry)>();
        In(outer, () =>
        {
            foreach (var c in t.Catches.Reverse())
            {
                var syntax = (CatchClauseSyntax)c.Syntax;
                var handler = Read(c.Handler, after);
                if (c.Filter is { } filter && Read(filter, handler) != handler)
                {
                    // What the filter throws counts as a refusal.
                    List<int> others = [.. clauses.Select(k => k.Entry), .. outer.Catch(null)];
                    var test = Test(filter, Quoted(filter.Syntax), handler, ("true", handler), ("false", Raise(others)));
                    handler = In(new Scope(outer, n => n, _ => others), () => Read(filter, test));
                }

                var entry = New(new Point
                {
                    Line = LineOf(syntax),
                    Catch = Quoted(syntax.SyntaxTree, syntax.SpanStart, syntax.Block.SpanStart),
                    Next = [At(c, Role.Catch, handler)],
                });
                clauses.Insert(0, (c.ExceptionType, c.Filter is null, entry));
            }

            return 0;
        });
        var inner = clauses.Count == 0 ? outer : new Scope(outer, n => n, type =>
        {
            var to = new List<int>();
            foreach (var (caught, always, entry) in clauses)
            {
                var all = caught is null || Names.FullType(caught) is "System.Exception" or "System.Object";
                if (all || type is null || Derives(type, caught!))
                {
                    to.Add(entry);
                    if (always && (all || type is not null))
                    {
                        return to;
                    }
                }
            }

            to.AddRange(outer.Catch(type));
            return to;
        });
        return In(inner, () => Read(t.Body, after));
    }

    private static ITypeSymbol? Made(IOperation? o)
    {
        while (o is IConversionOperation c)
        {
            o = c.Operand;
        }

        return o is IObjectCreationOperation made ? made.Type : null;
    }

    private static bool Derives(ITypeSymbol type, ITypeSymbol from)
    {
        for (var t = type; t is not null; t = t.BaseType)
        {
            if (SymbolEqualityComparer.Default.Equals(t, from))
            {
                return true;
            }
        }

        return false;
    }

    private int Return(IReturnOperation r)
    {
        var to = _frame.ReturnTo;
        var left = Leave(to, _frame.Scope);
        if (left != to && _frame.TaskIsOver)
        {
            // The task returned is over after the `finally`.
            var over = _fates.Where(f => f.Value.Returned == r && _sites.ContainsKey((f.Key, Role.Call)))
                .SelectMany(f => _sites[(f.Key, Role.Call)]).Select(s => s.Hop).ToList();
            if (over.Count > 0)
            {
                left = Leave(New(new Point { Over = over, Next = [to] }), _frame.Scope);
            }
        }

        return Read(r.ReturnedValue, left);
    }

    private int Wait(IAwaitOperation a, int next)
    {
        var over = _over.GetValueOrDefault(a);
        // The call awaited where it is made is over there.
        if (Peeled(a.Operation) is IInvocationOperation call
            && (call.TargetMethod.MethodKind == MethodKind.LocalFunction || _fates.GetValueOrDefault(call) is { Later: null }))
        {
            return Read(a.Operation, next);
        }

        return Read(a.Operation, New(new Point
        {
            Line = LineOf(a.Syntax),
            Over = over,
            Waits = Quoted(a.Syntax),
            Next = [next],
            Throws = _scope.Catch(null),
        }));
    }

    private static IOperation Peeled(IOperation o)
    {
        while (true)
        {
            switch (o)
            {
                case IConversionOperation c:
                    o = c.Operand;
                    break;
                case IInvocationOperation { TargetMethod.Name: "ConfigureAwait", Instance: { } held }:
                    o = held;
                    break;
                default:
                    return o;
            }
        }
    }

    // ------------------------------------------------------------ functions

    // The call that a function is given to.
    private string Given(IOperation function)
    {
        var p = function.Parent;
        while (p is IConversionOperation or IDelegateCreationOperation or IArgumentOperation)
        {
            p = p.Parent;
        }

        return p switch
        {
            IInvocationOperation i => $"in a function given to {Names.Short(Code.Definition(i.TargetMethod))}",
            IObjectCreationOperation { Constructor: { } made } => $"in a function given to {Names.Short(Code.Definition(made))}",
            _ => "in a function kept for later",
        };
    }

    // A function that runs from here on, nobody knows when.
    private int Function(IOperation function, int next, string why)
    {
        var again = New(new Point { Again = true, Next = [] });
        var root = _scope;
        while (root.Outer is not null)
        {
            root = root.Outer;
        }

        var entry = In(root, () => Inside(function, again, awaited: false));
        if (entry == again)
        {
            return next;
        }

        // The turns of an asynchronous function may overlap: the next one is not told.
        if (Symbol(function) is { } s && !s.IsAsync && !IsAwaitable(s.ReturnType))
        {
            _points[again].Next = [entry];
        }

        return New(new Point { Line = LineOf(function.Syntax), Forks = [new Fork(entry, why)], Next = [next] });
    }

    private static IMethodSymbol? Symbol(IOperation function) => function switch
    {
        IAnonymousFunctionOperation a => a.Symbol,
        IMethodReferenceOperation r => r.Method,
        IInvocationOperation i => i.TargetMethod,
        _ => null,
    };

    // The body of a function, read where it runs.
    private int Inside(IOperation function, int next, bool awaited)
    {
        var symbol = Symbol(function)!;
        var body = function switch
        {
            IAnonymousFunctionOperation a => a.Body,
            _ when symbol.MethodKind == MethodKind.LocalFunction => _body.Roots
                .SelectMany(r => r.DescendantsAndSelf()).OfType<ILocalFunctionOperation>()
                .FirstOrDefault(l => SymbolEqualityComparer.Default.Equals(l.Symbol, symbol.OriginalDefinition))?.Body,
            _ => null,
        };
        if (body is null)
        {
            return function is IMethodReferenceOperation ? At(function, Role.Call, next) : next;
        }

        if (!_inlined.Add(symbol.OriginalDefinition))
        {
            throw new RefusedFlow($"{symbol.Name}, a local function, calls itself");
        }

        var before = _frame;
        _frame = new Frame(next, _scope, awaited && !symbol.IsAsync && IsAwaitable(symbol.ReturnType));
        try
        {
            return Read(body, next);
        }
        finally
        {
            _frame = before;
            _inlined.Remove(symbol.OriginalDefinition);
        }
    }

    // A local function runs where it is called, if it is over there.
    private int Local(IInvocationOperation call, int next)
    {
        var symbol = call.TargetMethod;
        var fate = symbol.IsIterator ? new Fate(WhileRead, []) : IsAwaitable(symbol.ReturnType) ? Awaited(call, []) : Now;
        var over = fate.Later is null || (fate.Returned is not null && _frame.TaskIsOver
            && Leave(_frame.ReturnTo, _frame.Scope) == _frame.ReturnTo);
        return over && !(symbol.IsAsync && symbol.ReturnsVoid)
            ? Inside(call, next, awaited: true)
            : Function(call, next, $"in {symbol.Name}: {(fate.Returned is null ? fate.Later : null) ?? "not awaited here"}");
    }

    private sealed record Library(bool MayRunAgain, bool MayEndWithout);

    // The libraries known to run the function they are given before they are over.
    private Library? Runs(IInvocationOperation i)
    {
        if (_fates.GetValueOrDefault(i) is { Later: not null })
        {
            return null;
        }

        var name = Names.Full(Code.Definition(i.TargetMethod));
        return name switch
        {
            "System.Threading.Tasks.Task.Run" => new(false, false),
            _ when Strategies.Is(i.TargetMethod) => new(true, false),
            _ when name.StartsWith("Polly.", StringComparison.Ordinal)
                && i.TargetMethod.Name.StartsWith("Execute", StringComparison.Ordinal) => new(true, true),
            _ => null,
        };
    }

    // The one function that a call is given, written there.
    private static IArgumentOperation? Only(IInvocationOperation i)
    {
        var functions = i.Arguments.Where(a => FunctionOf(a) is not null).ToList();
        return functions.Count == 1 ? functions[0] : null;
    }

    private static IOperation? FunctionOf(IArgumentOperation a)
    {
        var o = a.Value;
        while (o is IConversionOperation or IDelegateCreationOperation)
        {
            o = o is IConversionOperation c ? c.Operand : ((IDelegateCreationOperation)o).Target;
        }

        return o is IAnonymousFunctionOperation or IMethodReferenceOperation ? o : null;
    }

    private int Run(IInvocationOperation i, IArgumentOperation given, Library library, int next)
    {
        var hops = _sites.GetValueOrDefault((i, Role.Call))?.Select(s => s.Hop).ToList();
        if (hops is null)
        {
            throw new RefusedFlow($"{i.TargetMethod.Name} runs a function, and is not listed");
        }

        var over = New(new Point { Line = LineOf(i.Syntax), Over = hops, Next = [next], Throws = _scope.Catch(null) });
        var end = over;
        var scope = _scope;
        var again = -1;
        if (library.MayRunAgain)
        {
            again = New(new Point { Again = true, Next = [] });
            end = New(new Point { Next = [over, again] });
            var outer = _scope;
            scope = new Scope(outer, n => n, type => [again, .. outer.Catch(type)]);
        }

        var entry = In(scope, () => Inside(FunctionOf(given)!, end, awaited: true));
        if (again >= 0)
        {
            _points[again].Next = [entry];
        }

        var start = library.MayEndWithout ? New(new Point { Next = [entry, over] }) : entry;
        var call = At(i, Role.Call, start);
        _points[call].Later = "it runs the function it is given";
        return All([.. i.ChildOperations.Where(c => c != given)], call);
    }

    // ------------------------------------------------------------ the result

    // The points that a way leads to, in reading order, without those that say nothing.
    private (IReadOnlyList<Point> Points, IReadOnlyList<string> Unplaced) Numbered()
    {
        int Real(int p)
        {
            for (var n = 0; p > Thrown && _points[p].IsEmpty && n < _points.Count; n++)
            {
                p = _points[p].Next![0];
            }

            return p;
        }

        var order = new List<int> { Start, End, Thrown };
        var number = new Dictionary<int, int> { [Start] = 0, [End] = 1, [Thrown] = 2 };
        var next = new Stack<int>([Start]);
        var done = new HashSet<int>();
        while (next.TryPop(out var p))
        {
            if (!done.Add(p))
            {
                continue;
            }

            if (number.TryAdd(p, order.Count))
            {
                order.Add(p);
            }

            var point = _points[p];
            IEnumerable<int> to = [.. point.Next ?? [], .. point.Forks?.Select(f => f.To) ?? [], .. point.Throws ?? []];
            foreach (var t in to.Select(Real).Reverse())
            {
                next.Push(t);
            }
        }

        List<int>? Map(List<int>? to) => to is null or { Count: 0 } ? null : [.. to.Select(t => number[Real(t)])];
        var points = order.Select(p =>
        {
            var point = _points[p];
            point.Next = point.Test is null ? Map(point.Next)?.Distinct().ToList() : Map(point.Next);
            point.Throws = Map(point.Throws)?.Distinct().ToList();
            point.Forks = point.Forks?.Select(f => f with { To = number[Real(f.To)] }).ToList();
            return point;
        }).ToList();
        var placed = points.SelectMany(p => (IEnumerable<string>)[.. p.Calls ?? [], .. p.OneOf ?? [], .. p.Maybe ?? []]).ToHashSet();
        return (points, [.. _hops.Where(h => !placed.Contains(h))]);
    }
}
