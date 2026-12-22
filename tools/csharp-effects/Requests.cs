using Microsoft.CodeAnalysis;

namespace Keel.CSharpEffects;

/// <summary>
/// The methods of an interface that Refit turns into HTTP requests. The class that sends them is
/// generated, so the code holds none: the attribute says what the method does.
/// </summary>
public static class Requests
{
    private const string Suffix = "Attribute";

    /// <summary>The verb and the route that the attribute of the method gives; null when no
    /// attribute makes a request of it.</summary>
    public static string? Of(IMethodSymbol method)
    {
        if (method.ContainingType?.TypeKind != TypeKind.Interface)
        {
            return null;
        }

        foreach (var given in Code.Definition(method).GetAttributes())
        {
            var types = new List<INamedTypeSymbol>();
            for (var t = given.AttributeClass; t is not null; t = t.BaseType)
            {
                types.Add(t);
            }

            var root = types.FindIndex(t => Names.FullType(t) == "Refit.HttpMethodAttribute");
            if (root < 0)
            {
                continue;
            }

            // Refit's own attributes are named after their verb. Another one sets it in its code.
            var verb = types.Take(root).FirstOrDefault(t => Names.FullType(t) == $"Refit.{t.Name}") is { } own
                ? Name(own).ToUpperInvariant()
                : Name(types[0]);
            var route = given.ConstructorArguments.Where(a => a.Kind == TypedConstantKind.Primitive)
                .Select(a => a.Value).OfType<string>().FirstOrDefault();
            return $"{verb} {route}".TrimEnd();
        }

        return null;
    }

    private static string Name(INamedTypeSymbol attribute) =>
        attribute.Name.EndsWith(Suffix, StringComparison.Ordinal) ? attribute.Name[..^Suffix.Length] : attribute.Name;
}
