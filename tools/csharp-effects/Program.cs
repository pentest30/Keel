using Keel.CSharpEffects;
using Microsoft.CodeAnalysis;

const string Usage = """
    usage: csharp-effects <project.csproj> --entry <Namespace.Type.Method>... [--out <file>]
                          [--framework <tfm>] [--commit <revision>] [--program <name>]
                          [--declared <file>] [--max-calls <n>]

    Lists what a C# flow calls outside its code, from its entry methods, as docs/effects-format.md
    describes. Give the project that holds the implementations the flow uses (the one that starts the
    program). It runs a restore and the project's own MSBuild logic: read only code you would build.
    --declared gives a file that says where calls the reader cannot follow lead.
    --commit names the revision checked out (a tag, say); its default is the commit's full hash.
    """;

string? project = null, output = null, framework = null, commit = null, program = null, declaredFile = null;
var entries = new List<string>();
var maxCalls = 20_000;
for (var i = 0; i < args.Length; i++)
{
    string Value() => ++i < args.Length ? args[i] : throw new InputError($"{args[i - 1]} takes a value\n\n{Usage}");
    try
    {
        switch (args[i])
        {
            case "--entry": entries.Add(Value()); break;
            case "--out": output = Value(); break;
            case "--framework": framework = Value(); break;
            case "--commit": commit = Value(); break;
            case "--program": program = Value(); break;
            case "--declared": declaredFile = Value(); break;
            case "--max-calls":
                maxCalls = int.TryParse(Value(), out var n) && n > 0
                    ? n
                    : throw new InputError("--max-calls takes a positive number");
                break;
            case var a when project is null && !a.StartsWith('-'): project = a; break;
            default: throw new InputError($"unknown argument {args[i]}\n\n{Usage}");
        }
    }
    catch (InputError e)
    {
        Console.Error.WriteLine(e.Message);
        return 1;
    }
}

if (project is null || entries.Count == 0)
{
    Console.Error.WriteLine(Usage);
    return 1;
}

try
{
    var repository = new Repository(project, commit);
    var loader = new Loader();
    loader.Load(project, framework);
    var trees = loader.Compilations.SelectMany(c => c.SyntaxTrees);
    if (repository.NotCommitted(trees) is { Count: > 0 } files)
    {
        throw new InputError($"compiled, but not in the commit:\n  {string.Join("\n  ", files)}");
    }

    var code = new Code(loader.Compilations);
    var declared = declaredFile is null ? new Declared(code) : Declared.Read(declaredFile, code);
    var walker = new Walker(code, declared, repository, maxCalls);
    var inventory = walker.Walk(
        program ?? Path.GetFileNameWithoutExtension(project), entries, loader.Compilations, loader.Missing);
    if (inventory.Read.CompileErrors > 0)
    {
        Console.Error.WriteLine($"{inventory.Read.CompileErrors} compile error(s); calls that could not be resolved are listed as such. The first:");
        foreach (var d in loader.Compilations.SelectMany(c => c.GetDiagnostics())
            .Where(d => d.Severity == DiagnosticSeverity.Error).Take(5))
        {
            Console.Error.WriteLine($"  {repository.Relative(d.Location.SourceTree?.FilePath ?? project)}: {d.Id} {d.GetMessage()}");
        }
    }

    foreach (var d in inventory.Declared?.Where(d => d.Stale is not null) ?? [])
    {
        Console.Error.WriteLine($"stale: {d.Place}, declared to lead to {string.Join(", ", d.To)}: {d.Stale}");
    }

    if (output is null)
    {
        using var stdout = Console.OpenStandardOutput();
        stdout.Write(System.Text.Encoding.UTF8.GetBytes(inventory.ToJson()));
    }
    else
    {
        File.WriteAllText(output, inventory.ToJson());
    }

    return 0;
}
catch (InputError e)
{
    Console.Error.WriteLine(e.Message);
    return 1;
}
