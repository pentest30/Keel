using System.Text.RegularExpressions;
using Microsoft.CodeAnalysis.Operations;
using Microsoft.CodeAnalysis;

namespace Keel.CSharpEffects;

/// <summary>
/// The SQL texts that only take or give back a lock of the database. Such a call has the name of a
/// write and keeps nothing. In doubt, it is not one of them.
/// </summary>
public static class Locks
{
    private const RegexOptions Plain = RegexOptions.IgnoreCase | RegexOptions.CultureInvariant | RegexOptions.NonBacktracking;

    // Values, parameters and casts. No name of a function but hashtext, which makes a key of a text.
    private static readonly Regex Postgres = new(
        @"^\s*select\s+(?<lock>pg_(?:try_)?advisory_(?:xact_)?lock(?:_shared)?|pg_advisory_unlock(?:_shared|_all)?)\s*\("
        + @"(?:\s|,|\{\d+\}|[@:$]\w+|-?\d+|'[^']*'|::\s*\w+|hashtext(?:extended)?\s*\(|\))*\)\s*;?\s*$", Plain);

    private static readonly Regex SqlServer = new(
        @"^\s*exec(?:ute)?\s+(?:@\w+\s*=\s*)?(?:sys\.|dbo\.)?(?<lock>sp_getapplock|sp_releaseapplock)"
        + @"(?:\s|,|=|\{\d+\}|@\w+|N?'[^']*'|-?\d+|\boutput\b)*;?\s*$", Plain);

    /// <summary>The lock function that a call's text, its first one, runs when it is constant and runs
    /// nothing else.</summary>
    public static string? In(IInvocationOperation call, Functions functions) =>
        call.Arguments.Select(a => Text(functions.Traced(a.Value), a.Parameter)).OfType<string>().Take(1).Select(Of).FirstOrDefault();

    private static string? Of(string sql) =>
        new[] { Postgres.Match(sql), SqlServer.Match(sql) }.FirstOrDefault(m => m.Success)?.Groups["lock"].Value.ToLowerInvariant();

    // What fills the holes of a FormattableString is sent apart from the text, as parameters.
    private static string? Text(IOperation value, IParameterSymbol? given) => value switch
    {
        { ConstantValue: { HasValue: true, Value: string text } } => text,
        IInterpolatedStringOperation s when Names.FullType(given?.Type) == "System.FormattableString" =>
            string.Concat(s.Parts.Select(p => p is IInterpolatedStringTextOperation t ? t.Text.ConstantValue.Value as string : "{0}")),
        _ => null,
    };
}
