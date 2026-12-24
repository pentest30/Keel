using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.Operations;

namespace Keel.CSharpEffects;

/// <summary>What a call puts in a cache: the call that found nothing there under the same key, and
/// the query that gave the value.</summary>
public sealed record Fill(IOperation Read, IOperation From);

/// <summary>
/// The calls that keep in a cache what a query has just read, because the cache held nothing:
/// <c>x = Get(key); if (x is null) { x = query; Set(key, x); }</c>, or the same with a way out when
/// it held something. Only these two forms are recognised, and in doubt a call is not one of them:
/// a value that is changed, made here or given by the caller, an object that the context follows,
/// another key, another test. What the two calls do is not known here: the reader of the inventory
/// checks that they use a cache.
/// </summary>
public sealed class Fills(Functions functions, IOperation root)
{
    // Those whose functions only choose rows.
    private static readonly HashSet<string> Choose = [
        "Where", "First", "FirstOrDefault", "Single", "SingleOrDefault", "Last", "LastOrDefault", "Any", "All", "Count",
        "LongCount", "OrderBy", "OrderByDescending", "ThenBy", "ThenByDescending", "Include", "ThenInclude"];

    private static readonly HashSet<string> Keep = [
        "Select", "SelectMany", "Sum", "Min", "Max", "Average", "ToList", "ToArray", "ToHashSet", "ToDictionary",
        "AsNoTracking", "AsNoTrackingWithIdentityResolution", "AsSplitQuery", "AsSingleQuery", "AsQueryable",
        "IgnoreQueryFilters", "IgnoreAutoIncludes", "TagWith", "TagWithCallSite", "Skip", "Take", "Distinct"];

    private static readonly HashSet<string> Texts = [
        "System.Text.Json.JsonSerializer.Serialize", "System.Text.Json.JsonSerializer.SerializeToUtf8Bytes",
        "Newtonsoft.Json.JsonConvert.SerializeObject"];

    private readonly List<IOperation> _all = [.. root.DescendantsAndSelf()];

    /// <summary>What <paramref name="set"/> fills, when it is such a call.</summary>
    public Fill? Of(IInvocationOperation set)
    {
        var (cache, given) = Split(set);
        if (cache is null || given.Count < 2 || Kept(given[1]) is not { } value)
        {
            return null;
        }

        foreach (var (tested, from) in Misses(set))
        {
            if (Declared(tested) is { Initializer.Value: { } first } declared && Around(declared) == Around(set)
                && Result(first) is IInvocationOperation get && Split(get) is ({ } read, { Count: > 0 } key)
                && Same(read, cache) && Same(key[0], given[0])
                && Origin(value, tested, from, set) is { } origin && IsQuery(origin)
                && Untouched([value, tested], from, set))
            {
                return new Fill(get, origin);
            }
        }

        return null;
    }

    // ------------------------------------------------------------ the tests

    // The locals that are null where `set` runs, and where the code that knows it starts.
    private static IEnumerable<(ILocalSymbol Tested, int From)> Misses(IOperation set)
    {
        for (var (child, p) = (set, set.Parent); p is not (null or IAnonymousFunctionOperation or ILocalFunctionOperation);
            (child, p) = (p, p.Parent))
        {
            if (p is IConditionalOperation c && child != c.Condition && Null(c.Condition) is { } test
                && test.WhenTrue == (child == c.WhenTrue))
            {
                yield return (test.Local, child.Syntax.SpanStart);
            }

            if (p is IBlockOperation block)
            {
                foreach (var before in block.Operations.TakeWhile(o => o != child).OfType<IConditionalOperation>())
                {
                    if (before.WhenFalse is null && Leaves(before.WhenTrue) && Null(before.Condition) is { WhenTrue: false } held)
                    {
                        yield return (held.Local, before.Syntax.Span.End);
                    }
                }
            }
        }
    }

    private static bool Leaves(IOperation o) => o switch
    {
        IBlockOperation b => b.Operations.LastOrDefault() is { } last && Leaves(last),
        IReturnOperation { Kind: OperationKind.Return } or IThrowOperation or IBranchOperation => true,
        _ => false,
    };

    // A test that says whether a local is null and nothing else, and the side where it is.
    private static (ILocalSymbol Local, bool WhenTrue)? Null(IOperation test)
    {
        (ILocalSymbol, bool)? On(IOperation? o, bool whenTrue) =>
            o is not null && Bare(o) is ILocalReferenceOperation l ? (l.Local, whenTrue) : null;
        switch (Bare(test))
        {
            case IUnaryOperation { OperatorKind: UnaryOperatorKind.Not } not:
                return Null(not.Operand) is { } other ? (other.Local, !other.WhenTrue) : null;
            case IIsPatternOperation { Pattern: IConstantPatternOperation { Value: var v } } i when IsNull(v):
                return On(i.Value, true);
            case IIsPatternOperation { Pattern: INegatedPatternOperation { Pattern: IConstantPatternOperation { Value: var v } } } i when IsNull(v):
                return On(i.Value, false);
            case IIsPatternOperation
            {
                Pattern: IRecursivePatternOperation { DeclaredSymbol: null, DeconstructionSubpatterns.IsEmpty: true, PropertySubpatterns.IsEmpty: true }
            } i:
                return On(i.Value, false);
            case IBinaryOperation { OperatorKind: BinaryOperatorKind.Equals or BinaryOperatorKind.NotEquals } b
                when IsNull(b.LeftOperand) || IsNull(b.RightOperand):
                return On(IsNull(b.LeftOperand) ? b.RightOperand : b.LeftOperand, b.OperatorKind == BinaryOperatorKind.Equals);
            case IPropertyReferenceOperation { Property.Name: "HasValue" } p when IsHeld(p.Instance?.Type):
                return On(p.Instance, false);
            case IPropertyReferenceOperation { Property.Name: "IsNull" or "IsNullOrEmpty" } p when IsHeld(p.Instance?.Type):
                return On(p.Instance, true);
            case IInvocationOperation { TargetMethod: { Name: "IsNullOrEmpty" or "IsNullOrWhiteSpace", ContainingType.SpecialType: SpecialType.System_String } } i:
                return On(i.Arguments[0].Value, true);
            default:
                return null;
        }
    }

    private static bool IsHeld(ITypeSymbol? t) =>
        t?.OriginalDefinition.SpecialType == SpecialType.System_Nullable_T || Names.FullType(t) == "StackExchange.Redis.RedisValue";

    private static bool IsNull(IOperation o) => Bare(o) is { ConstantValue: { HasValue: true, Value: null } };

    // ------------------------------------------------------------ the value

    // The local that holds what is kept, as it is or turned into text.
    private ILocalSymbol? Kept(IOperation o)
    {
        for (var i = 0; i < 4; i++)
        {
            switch (Bare(o))
            {
                case ILocalReferenceOperation l when !functions.Assigned(l.Local)
                    && Declared(l.Local) is { Initializer.Value: var made } && Bare(made) is IInvocationOperation text && IsText(text):
                    o = text;
                    break;
                case ILocalReferenceOperation l:
                    return l.Local;
                case IInvocationOperation text when IsText(text):
                    o = text.Arguments.First(a => a.Parameter?.Ordinal == 0).Value;
                    break;
                default:
                    return null;
            }
        }

        return null;
    }

    private static bool IsText(IInvocationOperation i) => Texts.Contains(Names.Full(Code.Definition(i.TargetMethod)));

    // What gives the value on every way to `set`: the only assignment of the local that was tested,
    // or where another one is declared.
    private IOperation? Origin(ILocalSymbol value, ILocalSymbol tested, int from, IOperation set)
    {
        bool First(IOperation statement) =>
            statement.Syntax.SpanStart >= from && statement.Syntax.Span.End <= set.Syntax.SpanStart
            && statement.Parent is IBlockOperation block && Within(set, block);
        if (!Same(value, tested))
        {
            return !functions.Assigned(value) && !functions.Assigned(tested)
                && Declared(value) is { Initializer.Value: { } given } d && Statement(d) is { } s && First(s)
                    ? Result(given) : null;
        }

        var changes = _all.OfType<IAssignmentOperation>().Where(a => a.Target.DescendantsAndSelf().Any(t => Is(t, value))).ToList();
        return changes is [ISimpleAssignmentOperation { Parent: IExpressionStatementOperation only } change]
            && change.Target is ILocalReferenceOperation && First(only) ? Result(change.Value) : null;
    }

    private static IOperation? Statement(IOperation? o)
    {
        while (o is not (null or IVariableDeclarationGroupOperation))
        {
            o = o.Parent;
        }

        return o;
    }

    // Between the test and `set`, the locals are only tested, or read as plain values.
    private bool Untouched(ILocalSymbol[] locals, int from, IOperation set)
    {
        foreach (var l in _all.OfType<ILocalReferenceOperation>().Where(l => locals.Any(v => Is(l, v))))
        {
            var at = l.Syntax.SpanStart;
            if (at < from || at >= set.Syntax.Span.End || Within(l, set)
                || l.Parent is ISimpleAssignmentOperation a && a.Target == l)
            {
                continue;
            }

            IOperation o = l;
            while (o.Parent is IConversionOperation)
            {
                o = o.Parent;
            }

            var read = o.Parent is IPropertyReferenceOperation p && p.Instance == o ? p : o;
            var changed = read.Parent is IAssignmentOperation c && c.Target == read || read.Parent is IIncrementOrDecrementOperation
                || read.Parent is IArgumentOperation { Parameter.RefKind: not RefKind.None };
            var tested = o.Parent is IIsPatternOperation || o.Parent is IBinaryOperation b && (IsNull(b.LeftOperand) || IsNull(b.RightOperand));
            if (changed || !(tested || IsPlain(read.Type) && !(read.Parent is IInvocationOperation i && i.Instance == read)))
            {
                return false;
            }
        }

        return true;
    }

    // What cannot change through another name.
    private static bool IsPlain(ITypeSymbol? t)
    {
        if (t is INamedTypeSymbol { OriginalDefinition.SpecialType: SpecialType.System_Nullable_T } n)
        {
            t = n.TypeArguments[0];
        }

        return t is { TypeKind: TypeKind.Enum }
            || t?.SpecialType is >= SpecialType.System_Boolean and <= SpecialType.System_String or SpecialType.System_DateTime
            || Names.FullType(t) is "System.Guid" or "System.DateTimeOffset" or "System.DateOnly" or "System.TimeSpan";
    }

    // ------------------------------------------------------------ the query

    // A query of Entity Framework on a table, that gives what the database holds: copies of the
    // rows, columns or a count. An object that the context follows may have been changed here and
    // not saved, and the query gives this object back. `Find` does not even ask the database.
    private bool IsQuery(IOperation? o)
    {
        var copies = false;
        while (o is IInvocationOperation i)
        {
            var name = i.TargetMethod.Name;
            name = name.EndsWith("Async", StringComparison.Ordinal) ? name[..^"Async".Length] : name;
            switch (Names.FullType(i.TargetMethod.ContainingType))
            {
                case "Microsoft.EntityFrameworkCore.DbContext" when name == "Set":
                    return copies;
                case "Microsoft.EntityFrameworkCore.DbSet" when name == "AsQueryable":
                case "Microsoft.EntityFrameworkCore.EntityFrameworkQueryableExtensions" or "Microsoft.EntityFrameworkCore.RelationalQueryableExtensions"
                    or "System.Linq.Queryable" when Choose.Contains(name) || Keep.Contains(name):
                    break;
                default:
                    return false;
            }

            var (table, given) = Split(i);
            if (i.Arguments.Any(a => a.Parameter?.Name == "defaultValue")
                || !Choose.Contains(name) && !given.All(IsProjection))
            {
                return false;
            }

            copies |= name is "AsNoTracking" or "AsNoTrackingWithIdentityResolution" or "Any" or "All" or "Count" or "LongCount"
                || name is "Select" or "Sum" or "Min" or "Max" or "Average" && given.Count > 0 && IsFlat(given[0]);
            o = table is null ? null : functions.Traced(table);
        }

        return copies && o is IPropertyReferenceOperation or IFieldReferenceOperation && Names.FullType(o.Type) == "Microsoft.EntityFrameworkCore.DbSet";
    }

    // A function that only picks columns. What it takes from around it is not in the database.
    private static bool IsProjection(IOperation given)
    {
        var function = Function(given);
        return function is not IAnonymousFunctionOperation f
            ? function is not IMethodReferenceOperation && !IsFunction(function.Type)
            : f.Body.DescendantsAndSelf().All(o => o switch
            {
                IBlockOperation or IReturnOperation or IConversionOperation or IDelegateCreationOperation or IAnonymousFunctionOperation
                    or IAnonymousObjectCreationOperation or IObjectOrCollectionInitializerOperation or IMemberInitializerOperation
                    or ISimpleAssignmentOperation or IArgumentOperation or ITupleOperation => true,
                IParameterReferenceOperation p => p.Parameter.ContainingSymbol is IMethodSymbol { MethodKind: MethodKind.AnonymousFunction },
                IPropertyReferenceOperation p => p.Instance is not null,
                IInstanceReferenceOperation t => t.ReferenceKind == InstanceReferenceKind.ImplicitReceiver,
                // What a constructor of the code does with it is not read here.
                IObjectCreationOperation c => c.Arguments.IsEmpty || c.Constructor?.ContainingType.IsRecord == true,
                IInvocationOperation i => Names.Full(Code.Definition(i.TargetMethod)) is "System.Linq.Enumerable.Select"
                    or "System.Linq.Enumerable.ToList" or "System.Linq.Enumerable.ToArray",
                _ => false,
            });
    }

    private static IOperation Function(IOperation given) => given is IDelegateCreationOperation d ? d.Target : given;

    // Whether all that a projection takes from a row is plain values: no row is in what it gives.
    private static bool IsFlat(IOperation given)
    {
        static bool Inside(IOperation o)
        {
            while (o.Parent is IConversionOperation)
            {
                o = o.Parent;
            }

            return o.Parent switch
            {
                IPropertyReferenceOperation p => p.Instance == o,
                ISimpleAssignmentOperation a => a.Target == o,
                IMemberInitializerOperation m => m.InitializedMember == o,
                IArgumentOperation { Parameter.Ordinal: 0, Parent: IInvocationOperation i } =>
                    Names.Full(Code.Definition(i.TargetMethod)) == "System.Linq.Enumerable.Select",
                _ => false,
            };
        }

        return Function(given) is IAnonymousFunctionOperation f && f.Body.DescendantsAndSelf().All(o =>
            o is not (IParameterReferenceOperation or IPropertyReferenceOperation) || IsPlain(o.Type) || Inside(o));
    }

    private static bool IsFunction(ITypeSymbol? t) =>
        t?.TypeKind == TypeKind.Delegate || Names.FullType(t) == "System.Linq.Expressions.Expression";

    // ------------------------------------------------------------ small things

    // The object a call is on, and what it is given besides.
    private static (IOperation? On, List<IOperation> Given) Split(IInvocationOperation i)
    {
        List<IOperation> given = [.. i.Arguments.OrderBy(a => a.Parameter?.Ordinal).Select(a => Bare(a.Value))];
        return i.Instance is { } on ? (Bare(on), given)
            : i.TargetMethod.IsExtensionMethod && given.Count > 0 ? (given[0], given[1..]) : (null, given);
    }

    private static IOperation Bare(IOperation o)
    {
        while (o is IConversionOperation or IParenthesizedOperation)
        {
            o = o is IConversionOperation c ? c.Operand : ((IParenthesizedOperation)o).Operand;
        }

        return o;
    }

    // What an `await` gives, or a call that is not awaited.
    private static IOperation Result(IOperation o)
    {
        for (o = Bare(o); ; o = Bare(o))
        {
            switch (o)
            {
                case IAwaitOperation a:
                    o = a.Operation;
                    break;
                case IInvocationOperation { TargetMethod.Name: "ConfigureAwait", Instance: { } task }:
                    o = task;
                    break;
                default:
                    return o;
            }
        }
    }

    // The function or the loop that holds an operation: it runs once for each time these do.
    private static IOperation? Around(IOperation o)
    {
        var p = o.Parent;
        while (p is not (null or ILoopOperation or IAnonymousFunctionOperation or ILocalFunctionOperation))
        {
            p = p.Parent;
        }

        return p;
    }

    private static bool Within(IOperation o, IOperation top)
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

    private IVariableDeclaratorOperation? Declared(ILocalSymbol local) =>
        _all.OfType<IVariableDeclaratorOperation>().FirstOrDefault(d => Same(d.Symbol, local));

    private static bool Is(IOperation o, ILocalSymbol local) => o is ILocalReferenceOperation l && Same(l.Local, local);

    private static bool Same(ISymbol a, ISymbol b) => SymbolEqualityComparer.Default.Equals(a, b);

    // Whether two expressions have the same value wherever they are in the body.
    private bool Same(IOperation a, IOperation b) => (Bare(a), Bare(b)) switch
    {
        ({ ConstantValue: { HasValue: true } x }, { ConstantValue: { HasValue: true } y }) => Equals(x.Value, y.Value),
        (ILocalReferenceOperation x, ILocalReferenceOperation y) => Same(x.Local, y.Local) && !functions.Assigned(x.Local),
        (IParameterReferenceOperation x, IParameterReferenceOperation y) =>
            Same(x.Parameter, y.Parameter) && !functions.Assigned(x.Parameter),
        (IFieldReferenceOperation x, IFieldReferenceOperation y) => Same(x.Field, y.Field) && x.Field.IsReadOnly
            && x.Instance is null or IInstanceReferenceOperation && y.Instance is null or IInstanceReferenceOperation,
        (IBinaryOperation { OperatorKind: BinaryOperatorKind.Add } x, IBinaryOperation { OperatorKind: BinaryOperatorKind.Add } y) =>
            x.Type?.SpecialType == SpecialType.System_String && Same(x.LeftOperand, y.LeftOperand) && Same(x.RightOperand, y.RightOperand),
        (IInterpolatedStringOperation x, IInterpolatedStringOperation y) =>
            x.Parts.Length == y.Parts.Length && x.Parts.Zip(y.Parts).All(p => p switch
            {
                (IInterpolatedStringTextOperation s, IInterpolatedStringTextOperation t) => Same(s.Text, t.Text),
                (IInterpolationOperation { Alignment: null, FormatString: null } s, IInterpolationOperation { Alignment: null, FormatString: null } t) =>
                    Same(s.Expression, t.Expression),
                _ => false,
            }),
        _ => false,
    };
}
