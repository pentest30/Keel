using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.Operations;

namespace Keel.CSharpEffects;

/// <summary>
/// Follows the functions that one body hands over: a lambda, a local function or a method given
/// as an argument, directly or through a local variable that is never assigned again. What is
/// kept in a field, returned or chosen by a condition is not followed.
/// </summary>
public sealed class Functions(Code code, IOperation root, string? method)
{
    private readonly List<IOperation> _all = [.. root.DescendantsAndSelf()];
    private readonly Dictionary<IOperation, IReadOnlyList<Use>> _around = [];

    /// <summary>The calls that receive a function in which <paramref name="o"/> is written, or
    /// <paramref name="o"/> itself when it names a method.</summary>
    public IReadOnlyList<Use> Around(IOperation o)
    {
        // What is written in one function is handed to the same calls.
        var function = o is IMethodReferenceOperation ? null : Holder(o);
        if (function is null)
        {
            return [.. Around(o, []).Distinct()];
        }

        return _around.TryGetValue(function, out var known) ? known : _around[function] = [.. Around(o, []).Distinct()];
    }

    private static IOperation? Holder(IOperation o)
    {
        var p = o.Parent;
        while (p is not null and not (IAnonymousFunctionOperation or ILocalFunctionOperation))
        {
            p = p.Parent;
        }

        return p;
    }

    // `seen` are the functions already read: local functions may call one another.
    private List<Use> Around(IOperation o, HashSet<IOperation> seen)
    {
        var found = new List<Use>();
        if (o is IMethodReferenceOperation)
        {
            found.AddRange(Handed(o, seen));
        }

        for (var f = Holder(o); f is not null; f = Holder(f))
        {
            if (seen.Add(f))
            {
                found.AddRange(f is ILocalFunctionOperation l ? Named(l.Symbol, seen) : Handed(f, seen));
            }
        }

        return found;
    }

    private List<Use> Named(IMethodSymbol local, HashSet<IOperation> seen) => [.. _all.SelectMany(o => o switch
    {
        IMethodReferenceOperation r when Same(r.Method, local) => Around(r, seen),
        IInvocationOperation i when Same(i.TargetMethod, local) => Around(i, seen),
        _ => [],
    })];

    /// <summary>Where the function that each parameter receives is run or handed on.</summary>
    public IEnumerable<(int Parameter, Use Use)> Parameters() =>
        from r in _all.OfType<IParameterReferenceOperation>()
        where r.Type?.TypeKind == TypeKind.Delegate
        let p = Parameter(r)
        where p is not null
        let handed = Handed(r, []).ToList()
        where handed.Count > 0 || Run(r)
        from use in handed.Concat(Around(r))
        select (p.Value, use);

    private static bool Run(IOperation r) =>
        r.Parent is IInvocationOperation i && i.Instance == r
        || r.Parent is IConditionalAccessOperation c && c.Operation == r;

    /// <summary>The parameter of the body's method that <paramref name="o"/> reads, if it still
    /// holds what the caller gave.</summary>
    public int? Parameter(IOperation? o)
    {
        // a?.Invoke() reads `a` one level up.
        if (o is IConditionalAccessInstanceOperation)
        {
            var access = o.Parent;
            while (access is not null and not IConditionalAccessOperation)
            {
                access = access.Parent;
            }

            o = (access as IConditionalAccessOperation)?.Operation;
        }

        return o is IParameterReferenceOperation { Parameter: { ContainingSymbol: IMethodSymbol of } p }
            && method is not null && Code.Key(of) == method && !Assigned(p)
                ? p.Ordinal
                : null;
    }

    /// <summary>The parameters of the method called that receive a function of the code.</summary>
    public IReadOnlyList<(int Parameter, int? From)> Given(IOperation call)
    {
        var found = new List<(int, int?)>();
        foreach (var a in Arguments(call))
        {
            if (a.Parameter is not { Type.TypeKind: TypeKind.Delegate } p)
            {
                continue;
            }

            var value = Traced(a.Value);
            if (value is IAnonymousFunctionOperation or IMethodReferenceOperation)
            {
                found.Add((p.Ordinal, null));
            }
            else if (Parameter(value) is { } from)
            {
                found.Add((p.Ordinal, from));
            }
        }

        return found;
    }

    /// <summary>What is known of the event or the request given to a mediator.</summary>
    public Message Sent(IOperation value, Channel channel)
    {
        var origin = Traced(value);
        var reflection = origin is IInvocationOperation i
            && Names.Full(i.TargetMethod) is "System.Activator.CreateInstance" or "System.Reflection.ConstructorInfo.Invoke";
        return new Message(
            TypeOf(value, origin) ?? root.SemanticModel!.Compilation.ObjectType, reflection, channel, Parameter(origin));
    }

    /// <summary>What a call gives that a mediator may be given further on: an event or a request whose
    /// type is known here and not there, or what a parameter of this body received.</summary>
    public IReadOnlyList<(int Parameter, INamedTypeSymbol? Type, int? From)> Messages(IOperation call)
    {
        var found = new List<(int, INamedTypeSymbol?, int?)>();
        foreach (var a in Arguments(call))
        {
            // As the method declares it: SendAsync<T>(T command) does not know what T is.
            if (a.Parameter?.OriginalDefinition is not { } p
                || !(p.Type is ITypeParameterSymbol or { IsAbstract: true } or { SpecialType: SpecialType.System_Object }))
            {
                continue;
            }

            var origin = Traced(a.Value);
            var type = TypeOf(a.Value, origin) is INamedTypeSymbol t && Mediator.IsMessage(t) ? t : null;
            var from = Parameter(origin);
            if (type is not null || from is not null)
            {
                found.Add((p.Ordinal, type, from));
            }
        }

        return found;
    }

    private static ITypeSymbol? TypeOf(IOperation value, IOperation origin)
    {
        while (value is IConversionOperation { IsImplicit: true } c)
        {
            value = c.Operand;
        }

        return origin is IObjectCreationOperation ? origin.Type : value.Type;
    }

    private static IEnumerable<IArgumentOperation> Arguments(IOperation call) => call switch
    {
        IInvocationOperation i => i.Arguments,
        IObjectCreationOperation c => c.Arguments,
        _ => [],
    };

    /// <summary>The value itself: without conversions, and where a local variable got it.</summary>
    public IOperation Traced(IOperation o)
    {
        for (; ; )
        {
            switch (o)
            {
                case IConversionOperation c:
                    o = c.Operand;
                    break;
                case IDelegateCreationOperation d:
                    o = d.Target;
                    break;
                case ILocalReferenceOperation l when !Assigned(l.Local)
                    && _all.OfType<IVariableDeclaratorOperation>().FirstOrDefault(d => Same(d.Symbol, l.Local))
                        is { Initializer: { } given }:
                    o = given.Value;
                    break;
                default:
                    return o;
            }
        }
    }

    // The calls that a function, as a value, is given to.
    private IEnumerable<Use> Handed(IOperation function, HashSet<IOperation> seen)
    {
        var o = function;
        while (o.Parent is IConversionOperation or IDelegateCreationOperation)
        {
            o = o.Parent;
        }

        return o.Parent switch
        {
            IArgumentOperation { Parameter: { } p, Parent: IInvocationOperation i } =>
                To(i.TargetMethod, i.IsVirtual, i.Syntax, p.Ordinal),
            IArgumentOperation { Parameter: { } p, Parent: IObjectCreationOperation { Constructor: { } made } c } =>
                To(made, false, c.Syntax, p.Ordinal),
            IVariableInitializerOperation { Parent: IVariableDeclaratorOperation d } when !Assigned(d.Symbol) =>
                _all.OfType<ILocalReferenceOperation>().Where(l => Same(l.Local, d.Symbol))
                    .SelectMany(l => Run(l) ? Around(l, seen)
                        : Handed(l, seen).ToList() is { Count: > 0 } to ? to.Concat(Around(l, seen)) : []),
            _ => [],
        };
    }

    private IEnumerable<Use> To(IMethodSymbol called, bool isVirtual, SyntaxNode syntax, int parameter)
    {
        if (!code.InCode(called))
        {
            yield return new Use(syntax, null, parameter);
        }

        foreach (var t in code.Targets(called, isVirtual).Followed)
        {
            yield return new Use(syntax, Code.Key(t), parameter);
        }
    }

    /// <summary>Whether a variable or a parameter is given another value than its first.</summary>
    public bool Assigned(ISymbol s) => _all.Any(o => o switch
    {
        IAssignmentOperation a => Reads(a.Target, s),
        IArgumentOperation { Parameter.RefKind: RefKind.Ref or RefKind.Out } a => Reads(a.Value, s),
        _ => false,
    });

    private static bool Reads(IOperation o, ISymbol s) => o switch
    {
        ILocalReferenceOperation l => Same(l.Local, s),
        IParameterReferenceOperation p => Same(p.Parameter, s),
        ITupleOperation t => t.Elements.Any(e => Reads(e, s)),
        _ => false,
    };

    private static bool Same(ISymbol a, ISymbol b) =>
        SymbolEqualityComparer.Default.Equals(a.OriginalDefinition, b.OriginalDefinition);
}
