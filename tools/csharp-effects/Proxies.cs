using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;
using Microsoft.CodeAnalysis.Operations;

namespace Keel.CSharpEffects;

/// <summary>
/// The objects that WCF makes to call another program: the channel of a client, the proxy of a
/// factory. Their class is made when the program runs, so a call on one runs no class of the code,
/// even when one implements the contract.
/// </summary>
public sealed class Proxies(Code code)
{
    [Flags]
    private enum Kinds
    {
        None, Proxy, Other,
    }

    private readonly bool _known = code.Knows("System.ServiceModel.ChannelFactory`1") || code.Knows("System.ServiceModel.ClientBase`1");
    private readonly Dictionary<ISymbol, Kinds> _held = new(SymbolEqualityComparer.Default);

    /// <summary>The call, as a request.</summary>
    public static string Request(IMethodSymbol method) => $"WCF {Names.Short(method)}";

    public static bool IsContract(INamedTypeSymbol type) =>
        type.GetAttributes().Any(a => Names.FullType(a.AttributeClass) == "System.ServiceModel.ServiceContractAttribute");

    /// <summary>Whether the object that a method is called on may be a proxy, and whether it must be.</summary>
    public (bool May, bool Must) Of(IMethodSymbol method, IOperation? on)
    {
        // Opening and closing a channel are not calls of the contract.
        if (!_known || on is null || method.ContainingType.TypeKind != TypeKind.Interface
            || Names.FullType(method.ContainingType).StartsWith("System.", StringComparison.Ordinal))
        {
            return default;
        }

        var kinds = Of(on);
        return (kinds.HasFlag(Kinds.Proxy), kinds == Kinds.Proxy);
    }

    private Kinds Of(IOperation? o) => o switch
    {
        { ConstantValue: { HasValue: true, Value: null } } => Kinds.None,
        IConversionOperation c => Of(c.Operand),
        IAwaitOperation a => Of(a.Operation),
        IConditionalOperation c => Of(c.WhenTrue) | Of(c.WhenFalse),
        ICoalesceOperation c => Of(c.Value) | Of(c.WhenNull),
        ICoalesceAssignmentOperation c => Of(c.Target) | Of(c.Value),
        ISimpleAssignmentOperation a => Of(a.Value),
        IConditionalAccessInstanceOperation => Of(Accessed(o)),
        IPropertyReferenceOperation p when Names.FullType(p.Property.ContainingType) == "System.ServiceModel.ClientBase"
            && p.Property.Name == "Channel" => Kinds.Proxy,
        IInvocationOperation { TargetMethod: { Name: "CreateChannel" } m } when Names.FullType(m.ContainingType)
            is "System.ServiceModel.ChannelFactory" or "System.ServiceModel.DuplexChannelFactory" => Kinds.Proxy,
        IInvocationOperation i => Held(i.TargetMethod),
        IPropertyReferenceOperation p => Held(p.Property),
        IFieldReferenceOperation f => Held(f.Field),
        ILocalReferenceOperation l => Held(l.Local),
        _ => Kinds.Other,
    };

    // a?.Call() reads `a` one level up.
    private static IOperation? Accessed(IOperation o)
    {
        for (var p = o.Parent; p is not null; p = p.Parent)
        {
            if (p is IConditionalAccessOperation access)
            {
                return access.Operation;
            }
        }

        return null;
    }

    // What a variable, a field, a property or a method gives: all that is put in it where it is
    // declared, or that it returns.
    private Kinds Held(ISymbol symbol)
    {
        symbol = symbol.OriginalDefinition;
        if (_held.TryGetValue(symbol, out var known))
        {
            return known;
        }

        _held[symbol] = Kinds.None;
        var values = code.InCode(symbol) && symbol is not { IsVirtual: true } and not { IsAbstract: true }
            ? Values(symbol).ToList() : [];
        // Another class may put something else in it.
        var open = symbol is IFieldSymbol { IsReadOnly: false, IsConst: false, DeclaredAccessibility: not Accessibility.Private }
            or IPropertySymbol { SetMethod.DeclaredAccessibility: not Accessibility.Private };
        return _held[symbol] = values.Aggregate(values.Count == 0 || open ? Kinds.Other : Kinds.None, (all, v) => all | Of(v));
    }

    private IEnumerable<IOperation?> Values(ISymbol symbol)
    {
        foreach (var node in symbol.DeclaringSyntaxReferences.Select(r => r.GetSyntax()))
        {
            var model = code.Model(node.SyntaxTree);
            var initial = node switch
            {
                VariableDeclaratorSyntax v => v.Initializer?.Value,
                PropertyDeclarationSyntax p => p.Initializer?.Value ?? p.ExpressionBody?.Expression,
                MethodDeclarationSyntax m => m.ExpressionBody?.Expression,
                _ => null,
            };
            if (initial is not null)
            {
                yield return model.GetOperation(initial);
            }

            var getter = (node as PropertyDeclarationSyntax)?.AccessorList?.Accessors
                .FirstOrDefault(a => a.IsKind(SyntaxKind.GetAccessorDeclaration));
            if (getter?.ExpressionBody is { } arrow)
            {
                yield return model.GetOperation(arrow.Expression);
            }

            var body = (SyntaxNode?)getter?.Body ?? (node as MethodDeclarationSyntax)?.Body;
            foreach (var r in body?.DescendantNodes(n => n is not (AnonymousFunctionExpressionSyntax or LocalFunctionStatementSyntax))
                .OfType<ReturnStatementSyntax>() ?? [])
            {
                yield return r.Expression is { } given ? model.GetOperation(given) : null;
            }
        }

        if (symbol is IMethodSymbol)
        {
            yield break;
        }

        var within = symbol is ILocalSymbol
            ? symbol.ContainingSymbol.DeclaringSyntaxReferences
            : symbol.ContainingType.DeclaringSyntaxReferences;
        foreach (var a in within.SelectMany(r => r.GetSyntax().DescendantNodes()).OfType<AssignmentExpressionSyntax>())
        {
            var named = a.Left is MemberAccessExpressionSyntax m ? m.Name : a.Left;
            if (named is IdentifierNameSyntax name && name.Identifier.ValueText == symbol.Name
                && SymbolEqualityComparer.Default.Equals(code.Model(a.SyntaxTree).GetSymbolInfo(a.Left).Symbol?.OriginalDefinition, symbol))
            {
                yield return code.Model(a.SyntaxTree).GetOperation(a.Right);
            }
        }
    }
}
