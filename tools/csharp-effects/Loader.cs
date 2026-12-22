using System.Diagnostics;
using System.Text;
using System.Text.Json;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.Text;

namespace Keel.CSharpEffects;

/// <summary>An error of the input, shown without a stack trace.</summary>
public sealed class InputError(string message) : Exception(message);

/// <summary>
/// Compiles a project and the projects it references, in memory. MSBuild says which sources
/// and libraries each one has; nothing is built. A project reference names a library nobody
/// built, so the compilation of that project's sources takes its place.
/// </summary>
public sealed class Loader
{
    // The generated sources matter: global usings, and the attributes that open internals.
    private const string Targets = "ResolveReferences;GenerateGlobalUsings;GenerateAssemblyInfo";
    private const string Items = "Compile,ReferencePath";
    private const string Properties =
        "AssemblyName,DefineConstants,LangVersion,Nullable,AllowUnsafeBlocks,OutputType,TargetFramework";

    private readonly Dictionary<string, CSharpCompilation> _done = [];

    /// <summary>Every project loaded, a referenced one before those that use it.</summary>
    public List<CSharpCompilation> Compilations { get; } = [];

    /// <summary>References that have no C# sources to read and no built library.</summary>
    public List<string> Missing { get; } = [];

    public CSharpCompilation Load(string project, string? framework, bool restore = true)
    {
        project = Path.GetFullPath(project);
        if (_done.TryGetValue(Key(project, framework), out var known))
        {
            return known;
        }

        var answer = Ask(project, framework, restore);
        var properties = answer.GetProperty("Properties");
        string Property(string name) => properties.GetProperty(name).GetString() ?? "";
        var items = answer.GetProperty("Items");

        // Two compilations of one project would give each of its types two identities.
        var key = Key(project, Property("TargetFramework"));
        if (_done.TryGetValue(key, out known))
        {
            return known;
        }

        var references = new List<MetadataReference>();
        foreach (var r in items.GetProperty("ReferencePath").EnumerateArray())
        {
            var path = Text(r, "FullPath");
            var source = Text(r, "MSBuildSourceProjectFile");
            var aliases = Text(r, "Aliases").Split([',', ' '], StringSplitOptions.RemoveEmptyEntries);
            if (Text(r, "ReferenceSourceTarget") == "ProjectReference"
                && source.EndsWith(".csproj", StringComparison.OrdinalIgnoreCase))
            {
                var nearest = Text(r, "NearestTargetFramework");
                var used = Load(source, nearest == "" ? null : nearest, restore: false);
                references.Add(used.ToMetadataReference([.. aliases]));
            }
            else if (File.Exists(path))
            {
                references.Add(MetadataReference.CreateFromFile(
                    path, new MetadataReferenceProperties(aliases: [.. aliases])));
            }
            else
            {
                Missing.Add(Path.GetFileName(path));
            }
        }

        _ = LanguageVersionFacts.TryParse(Property("LangVersion"), out var version);
        var parse = new CSharpParseOptions(
            version,
            DocumentationMode.None,
            preprocessorSymbols: Property("DefineConstants").Split(';', StringSplitOptions.RemoveEmptyEntries));
        var trees = items.GetProperty("Compile").EnumerateArray()
            .Select(c => Text(c, "FullPath"))
            .Distinct(StringComparer.OrdinalIgnoreCase)
            // MSBuild gives the order of the file system, which changes from one system to the
            // next, and with it the order of the implementations of one interface.
            .OrderBy(f => f.Replace('\\', '/'), StringComparer.Ordinal)
            .Select(path =>
            {
                using var file = File.OpenRead(path);
                return CSharpSyntaxTree.ParseText(SourceText.From(file), parse, path);
            });
        var options = new CSharpCompilationOptions(
            Property("OutputType") is "Exe" or "WinExe"
                ? OutputKind.ConsoleApplication
                : OutputKind.DynamicallyLinkedLibrary,
            allowUnsafe: Property("AllowUnsafeBlocks") is "true" or "True",
            nullableContextOptions: Property("Nullable") == "enable"
                ? NullableContextOptions.Enable
                : NullableContextOptions.Disable);
        var compilation = CSharpCompilation.Create(Property("AssemblyName"), trees, references, options);
        _done[key] = compilation;
        Compilations.Add(compilation);
        return compilation;
    }

    private static string Key(string project, string? framework) =>
        $"{project.ToUpperInvariant()}|{framework}";

    private static string Text(JsonElement item, string name) =>
        item.TryGetProperty(name, out var v) ? v.GetString() ?? "" : "";

    private static JsonElement Ask(string project, string? framework, bool restore)
    {
        if (!File.Exists(project))
        {
            throw new InputError($"{project}: no such project");
        }

        List<string> args =
        [
            "msbuild", project, "-nologo", $"-t:{Targets}", "-p:BuildProjectReferences=false",
            $"-getItem:{Items}", $"-getProperty:{Properties}",
        ];
        if (restore)
        {
            args.Add("-restore");
        }

        if (framework is not null)
        {
            args.Add($"-p:TargetFramework={framework}");
        }

        var (code, output, error) = Run("dotnet", args, Path.GetDirectoryName(project)!);
        if (code != 0)
        {
            // The outer build of a project with several target frameworks has no such target.
            var name = Path.GetFileName(project);
            throw new InputError(
                framework is null && error.Contains("\"ResolveReferences\" does not exist", StringComparison.Ordinal)
                    ? $"{name} has several target frameworks: name one with --framework"
                    : $"{name}: MSBuild cannot read it\n{error.Trim()}\n{output.Trim()}".TrimEnd());
        }

        using var json = JsonDocument.Parse(output.TrimStart('\uFEFF'));
        return json.RootElement.Clone();
    }

    /// <summary>Runs a program and reads both of its outputs.</summary>
    public static (int Code, string Output, string Error) Run(
        string program, IEnumerable<string> args, string directory)
    {
        var start = new ProcessStartInfo(program, args)
        {
            WorkingDirectory = directory,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            StandardOutputEncoding = Encoding.UTF8,
            StandardErrorEncoding = Encoding.UTF8,
        };
        start.Environment["DOTNET_CLI_UI_LANGUAGE"] = "en";
        using var process = Process.Start(start)!;
        var error = process.StandardError.ReadToEndAsync();
        var output = process.StandardOutput.ReadToEnd();
        process.WaitForExit();
        return (process.ExitCode, output, error.Result);
    }
}
