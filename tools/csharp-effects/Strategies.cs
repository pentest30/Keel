using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.Operations;

namespace Keel.CSharpEffects;

/// <summary>
/// The execution strategies of Entity Framework: they run the functions they are given, again when
/// one fails, and do nothing else that lasts. What such a call does is told where these functions
/// are written.
/// </summary>
public static class Strategies
{
    /// <summary>Whether a method is one that runs what it is given.</summary>
    public static bool Is(IMethodSymbol method) =>
        Names.Full(Code.Definition(method)) is var name
        && (name.StartsWith("Microsoft.EntityFrameworkCore.ExecutionStrategyExtensions.Execute", StringComparison.Ordinal)
            || name.StartsWith("Microsoft.EntityFrameworkCore.Storage.IExecutionStrategy.Execute", StringComparison.Ordinal));

    /// <summary>The parameters of this body whose functions the call runs, besides those written
    /// here. Null when one of its functions comes from elsewhere: nobody knows what it does.</summary>
    public static IReadOnlyList<int>? Runs(IInvocationOperation call, Functions functions)
    {
        if (!Is(call.TargetMethod))
        {
            return null;
        }

        var from = new List<int>();
        foreach (var a in call.Arguments.Where(a => a.Parameter?.Type.TypeKind == TypeKind.Delegate))
        {
            var value = functions.Traced(a.Value);
            if (functions.Parameter(value) is { } p)
            {
                from.Add(p);
            }
            else if (value is not (IAnonymousFunctionOperation or IMethodReferenceOperation)
                && value is not { ConstantValue: { HasValue: true, Value: null } })
            {
                return null;
            }
        }

        return from;
    }
}
