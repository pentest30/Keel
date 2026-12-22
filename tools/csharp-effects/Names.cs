using Microsoft.CodeAnalysis;

namespace Keel.CSharpEffects;

/// <summary>Names as the inventory writes them, without type arguments.</summary>
public static class Names
{
    /// <summary><c>Type.Method</c>, a hop of a path.</summary>
    public static string Short(IMethodSymbol m) => $"{Type(m.ContainingType)}.{Member(m)}";

    /// <summary><c>Namespace.Type.Method</c>.</summary>
    public static string Full(IMethodSymbol m) => $"{FullType(m.ContainingType)}.{Member(m)}";

    /// <summary>The full name and the types of its parameters.</summary>
    public static string Signature(IMethodSymbol m) =>
        $"{Full(m)}({string.Join(",", m.Parameters.Select(p => p.Type.ToDisplayString().Replace(" ", "")))})";

    public static string Type(ITypeSymbol? t) => t switch
    {
        null => "?",
        { ContainingType: { } outer } when t is not ITypeParameterSymbol => $"{Type(outer)}.{t.Name}",
        { Name: "" } => t.ToDisplayString(),
        _ => t.Name,
    };

    public static string FullType(ITypeSymbol? t) =>
        t?.ContainingNamespace is { IsGlobalNamespace: false } n && t is not ITypeParameterSymbol
            ? $"{n.ToDisplayString()}.{Type(t)}"
            : Type(t);

    private static string Member(IMethodSymbol m) => m.MethodKind switch
    {
        MethodKind.Constructor => "new",
        // An indexer's metadata name is Item, or the one its author gave.
        MethodKind.PropertyGet => $"{Last(m.AssociatedSymbol!.MetadataName)}.get",
        MethodKind.PropertySet => $"{Last(m.AssociatedSymbol!.MetadataName)}.set",
        // An explicit implementation carries its interface's name.
        _ => Last(m.Name),
    };

    private static string Last(string name) => name[(name.LastIndexOf('.') + 1)..];
}
