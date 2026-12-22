using Microsoft.CodeAnalysis;

namespace Keel.CSharpEffects;

/// <summary>
/// The repository the code is read in. Keel checks each quote at a revision, so the files
/// read must be those of that revision.
/// </summary>
public sealed class Repository
{
    private readonly string _root;
    private readonly HashSet<string> _tracked;

    public string Commit { get; }

    public Repository(string project, string? commit)
    {
        var directory = Path.GetDirectoryName(Path.GetFullPath(project))!;
        var prefix = Git(directory, "rev-parse", "--show-prefix")
            ?? throw new InputError($"{Path.GetFileName(project)} is not in a git repository");
        // Up from the project, not --show-toplevel: git may spell the same folder another way.
        var up = prefix.Trim().Split('/', StringSplitOptions.RemoveEmptyEntries).Select(_ => "..");
        _root = Path.GetFullPath(Path.Combine([directory, .. up]));

        var changed = Git(_root, "status", "--porcelain", "--untracked-files=no");
        if (changed is not { Length: 0 })
        {
            throw new InputError($"tracked files have changes that no commit holds; commit them first:\n{changed?.TrimEnd()}");
        }

        var head = Git(_root, "rev-parse", "--verify", "HEAD^{commit}")?.Trim()
            ?? throw new InputError("the repository has no commit");
        if (commit is not null && Git(_root, "rev-parse", "--verify", $"{commit}^{{commit}}")?.Trim() != head)
        {
            throw new InputError($"{commit} is not the commit checked out");
        }

        Commit = commit ?? head;
        _tracked = [.. (Git(_root, "ls-files", "-z") ?? "").Split('\0', StringSplitOptions.RemoveEmptyEntries)];
    }

    /// <summary>The path from the root of the repository; a file elsewhere keeps its name only.</summary>
    public string Relative(string path)
    {
        var relative = Path.GetRelativePath(_root, path).Replace('\\', '/');
        return relative.StartsWith("../", StringComparison.Ordinal) || Path.IsPathRooted(relative)
            ? $"(outside the repository)/{Path.GetFileName(path)}"
            : relative;
    }

    /// <summary>True for what MSBuild writes under <c>obj</c>.</summary>
    public bool IsGenerated(string path) =>
        Relative(path) is var r && !_tracked.Contains(r) && r.Split('/').Contains("obj");

    /// <summary>Sources that are compiled and that the commit does not hold.</summary>
    public IReadOnlyList<string> NotCommitted(IEnumerable<SyntaxTree> trees) =>
        [.. trees.Select(t => t.FilePath).Where(p => !IsGenerated(p)).Select(Relative).Where(r => !_tracked.Contains(r))];

    private static string? Git(string directory, params string[] args)
    {
        var (code, output, _) = Loader.Run("git", ["-c", "core.quotepath=false", .. args], directory);
        return code == 0 ? output : null;
    }
}
