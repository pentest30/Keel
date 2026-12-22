using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;
using Microsoft.CodeAnalysis.Operations;

namespace Keel.CSharpEffects;

/// <summary>
/// One thing a body does: a call that leaves the code, a call to follow (<c>Follow</c> is
/// the method's key), or a catch that can end without rethrowing. <c>Name</c> is its hop in
/// a path, before it is numbered.
/// </summary>
public sealed record Site(
    string Name,
    string Form,
    string Callee,
    IReadOnlyList<string>? Overrides,
    string? Follow,
    string? Unresolved,
    bool Loop,
    SyntaxTree Tree,
    int At,
    int Start,
    int End);

/// <summary>What one body holds: its sites in source order, and what is only counted.</summary>
public sealed record Body(IReadOnlyList<Site> Sites, int PropertyReads, int Operators);

/// <summary>Reads method bodies through the compiler's operations, implicit calls included.</summary>
public sealed class Bodies(Code code)
{
    private readonly Dictionary<string, Body> _read = [];

    public Body Of(IMethodSymbol method)
    {
        var key = Code.Key(method);
        if (!_read.TryGetValue(key, out var body))
        {
            _read[key] = body = Read(Roots(method));
        }

        return body;
    }

    /// <summary>The initializers of a type's static members: no line of the code calls them.</summary>
    public Body Statics(INamedTypeSymbol type) => Read(Initializers(type, isStatic: true));

    private static IEnumerable<SyntaxNode> Roots(IMethodSymbol method)
    {
        var constructor = method.MethodKind == MethodKind.Constructor;
        var chained = false;
        foreach (var node in method.DeclaringSyntaxReferences.Select(r => r.GetSyntax()))
        {
            switch (node)
            {
                case ConstructorDeclarationSyntax c:
                    chained = c.Initializer.IsKind(SyntaxKind.ThisConstructorInitializer);
                    yield return c;
                    break;
                case TypeDeclarationSyntax { BaseList: { } bases } when constructor:
                    foreach (var b in bases.Types.OfType<PrimaryConstructorBaseTypeSyntax>())
                    {
                        yield return b;
                    }

                    break;
                case BaseMethodDeclarationSyntax or AccessorDeclarationSyntax
                    or ArrowExpressionClauseSyntax or CompilationUnitSyntax:
                    yield return node;
                    break;
            }
        }

        if (constructor && !chained)
        {
            foreach (var i in Initializers(method.ContainingType, isStatic: false))
            {
                yield return i;
            }
        }
    }

    private static IEnumerable<SyntaxNode> Initializers(INamedTypeSymbol type, bool isStatic) =>
        type.GetMembers()
            .Where(m => m.IsStatic == isStatic && m is IFieldSymbol or IPropertySymbol)
            .SelectMany(m => m.DeclaringSyntaxReferences)
            .Select(r => r.GetSyntax() switch
            {
                VariableDeclaratorSyntax v => v.Initializer,
                PropertyDeclarationSyntax p => p.Initializer,
                _ => null,
            })
            .OfType<EqualsValueClauseSyntax>();

    private Body Read(IEnumerable<SyntaxNode> roots)
    {
        var reader = new Reader(code);
        foreach (var root in roots)
        {
            var model = code.Model(root.SyntaxTree);
            if (model.GetOperation(root) is { } operation)
            {
                reader.Read(operation, root, model);
            }
        }

        return new Body(
            [.. reader.Sites.OrderBy(s => s.Tree.FilePath, StringComparer.Ordinal).ThenBy(s => s.At)],
            reader.PropertyReads,
            reader.Operators);
    }

    private sealed class Reader(Code code)
    {
        private SyntaxNode _root = null!;

        public List<Site> Sites { get; } = [];

        public int PropertyReads { get; private set; }

        public int Operators { get; private set; }

        public void Read(IOperation operation, SyntaxNode root, SemanticModel model)
        {
            _root = root;
            foreach (var o in operation.DescendantsAndSelf())
            {
                switch (o)
                {
                    // A local function's body is part of the method that holds it.
                    case IInvocationOperation { TargetMethod.MethodKind: MethodKind.LocalFunction }:
                    case IMethodReferenceOperation { Method.MethodKind: MethodKind.LocalFunction }:
                        break;
                    case IInvocationOperation i:
                        Called(i.TargetMethod, i.IsVirtual, i.Syntax);
                        break;
                    case IMethodReferenceOperation r:
                        Called(r.Method, r.IsVirtual, r.Syntax);
                        break;
                    case IObjectCreationOperation { Constructor: { } constructor } c:
                        Called(constructor, isVirtual: false, c.Syntax);
                        break;
                    case IPropertyReferenceOperation p:
                        Property(p);
                        break;
                    case IForEachLoopOperation { Syntax: CommonForEachStatementSyntax each } f:
                        Enumerated(f, model.GetForEachStatementInfo(each), each);
                        break;
                    case IConversionOperation c:
                        Converted(c);
                        break;
                    case IUsingOperation u:
                        Disposed(u.Resources, u.IsAsynchronous);
                        break;
                    case IUsingDeclarationOperation u:
                        Disposed(u.DeclarationGroup, u.IsAsynchronous);
                        break;
                    case ILockOperation l:
                        Locked(l);
                        break;
                    case ICatchClauseOperation { Syntax: CatchClauseSyntax clause } c:
                        Caught(c, clause, model);
                        break;
                    case IBinaryOperation { OperatorMethod: { } m }:
                        Operator(m, o.Syntax);
                        break;
                    case IUnaryOperation { OperatorMethod: { } m }:
                        Operator(m, o.Syntax);
                        break;
                    case ICompoundAssignmentOperation { OperatorMethod: { } m }:
                        Operator(m, o.Syntax);
                        break;
                    case IIncrementOrDecrementOperation { OperatorMethod: { } m }:
                        Operator(m, o.Syntax);
                        break;
                    case IDynamicInvocationOperation or IDynamicObjectCreationOperation:
                        Unbound(o.Syntax, "dynamic: bound when the program runs");
                        break;
                    case IInvalidOperation when o.Syntax is InvocationExpressionSyntax or BaseObjectCreationExpressionSyntax:
                        Unbound(o.Syntax, "the compiler could not resolve it");
                        break;
                }
            }
        }

        private void Called(IMethodSymbol method, bool isVirtual, SyntaxNode syntax)
        {
            if (!code.InCode(method))
            {
                Outside(method, syntax, null);
                return;
            }

            var targets = code.Targets(method, isVirtual).Where(t => !t.IsAbstract).ToList();
            if (targets.Count == 0)
            {
                if (!method.IsImplicitlyDeclared)
                {
                    Outside(method, syntax, "no implementation in the loaded projects");
                }

                return;
            }

            foreach (var t in targets)
            {
                if (t.IsExtern)
                {
                    Outside(t, syntax, "a native function");
                }
                else if (t is { IsPartialDefinition: true, PartialImplementationPart: null })
                {
                    Outside(t, syntax, "no body in the sources: generated code is not read");
                }
                else
                {
                    Add(Names.Short(t), "follow", Names.Full(t), null, Code.Key(t), null, syntax);
                }
            }
        }

        private void Outside(IMethodSymbol method, SyntaxNode syntax, string? unresolved)
        {
            var called = Code.Definition(method);
            var overrides = new List<string>();
            for (var o = called.OverriddenMethod; o is not null; o = o.OverriddenMethod)
            {
                overrides.Add(Names.Full(o));
            }

            Add(Names.Short(called), "call", Names.Full(called), overrides, null, unresolved, syntax);
        }

        private void Property(IPropertyReferenceOperation p)
        {
            if (!code.InCode(p.Property))
            {
                PropertyReads++;
                return;
            }

            var isVirtual = p.Property.IsVirtual || p.Property.IsAbstract || p.Property.IsOverride;
            var written = p.Parent is IAssignmentOperation a && a.Target == p;
            var alsoRead = p.Parent is ICompoundAssignmentOperation or ICoalesceAssignmentOperation
                or IIncrementOrDecrementOperation;
            if (p.Property.GetMethod is { } get && (!written || alsoRead))
            {
                Called(get, isVirtual, p.Syntax);
            }

            if (p.Property.SetMethod is { } set && (written || alsoRead))
            {
                Called(set, isVirtual, p.Syntax);
            }
        }

        // The type of the collection says more than the enumerator's: a query is read here,
        // a page of a client library is fetched here.
        private void Enumerated(
            IForEachLoopOperation loop, ForEachStatementInfo info, CommonForEachStatementSyntax each)
        {
            var type = Source(loop.Collection);
            if (type is null or IArrayTypeSymbol or { SpecialType: SpecialType.System_String }
                || info.GetEnumeratorMethod is not { } method)
            {
                return;
            }

            if (IsQuery(type))
            {
                Query(each.Expression);
            }
            else if (code.InCode(method))
            {
                Called(method, isVirtual: true, each.Expression);
            }
            else
            {
                Implicit(type, method.Name, each.Expression);
            }
        }

        // A query handed over as a plain sequence runs wherever the sequence is read.
        private void Converted(IConversionOperation c)
        {
            if (c.OperatorMethod is { } m)
            {
                Operator(m, c.Syntax);
            }
            else if (c.Parent is not IForEachLoopOperation
                && c.Operand.Type is { } from && IsQuery(from)
                && c.Type is INamedTypeSymbol { TypeKind: TypeKind.Interface } to && !IsQuery(to)
                && to.Name is "IEnumerable" or "IAsyncEnumerable")
            {
                Query(c.Operand.Syntax);
            }
        }

        private void Query(SyntaxNode syntax) =>
            Add("IQueryable.GetEnumerator", "call", "System.Linq.IQueryable.GetEnumerator", null, null, null, syntax);

        private void Disposed(IOperation resources, bool isAsynchronous)
        {
            var name = isAsynchronous ? "DisposeAsync" : "Dispose";
            var held = resources is IVariableDeclarationGroupOperation group
                ? group.Declarations.SelectMany(d => d.Declarators)
                    .Select(d => (Type: (ITypeSymbol?)d.Symbol.Type, d.Syntax))
                : [(Source(resources), resources.Syntax)];
            foreach (var (type, syntax) in held)
            {
                if (type is null)
                {
                    continue;
                }

                if (code.InCode(type) && Declared(type, name) is { } own)
                {
                    Called(own, isVirtual: true, syntax);
                }
                else
                {
                    Implicit(type, name, syntax);
                }
            }
        }

        // A lock on an object enters its monitor; System.Threading.Lock has its own scope.
        private void Locked(ILockOperation l)
        {
            var own = Names.FullType(l.LockedValue.Type) == "System.Threading.Lock";
            Add(
                own ? "Lock.EnterScope" : "Monitor.Enter", "call",
                own ? "System.Threading.Lock.EnterScope" : "System.Threading.Monitor.Enter",
                null, null, null, l.LockedValue.Syntax);
        }

        private static IMethodSymbol? Declared(ITypeSymbol type, string name)
        {
            for (var t = type; t is not null; t = t.BaseType)
            {
                if (t.GetMembers(name).OfType<IMethodSymbol>().FirstOrDefault(m => m.Parameters.Length == 0) is { } m)
                {
                    return m;
                }
            }

            return null;
        }

        private void Implicit(ITypeSymbol type, string name, SyntaxNode syntax) =>
            Add($"{Names.Type(type)}.{name}", "call", $"{Names.FullType(type)}.{name}", null, null, null, syntax);

        private void Operator(IMethodSymbol method, SyntaxNode syntax)
        {
            if (code.InCode(method))
            {
                Called(method, isVirtual: false, syntax);
            }
            else
            {
                Operators++;
            }
        }

        private void Caught(ICatchClauseOperation c, CatchClauseSyntax clause, SemanticModel model)
        {
            var flow = model.AnalyzeControlFlow(clause.Block);
            var ends = flow is not { Succeeded: true }
                || flow.EndPointIsReachable || flow.ExitPoints.Length > 0 || flow.ReturnStatements.Length > 0;
            if (ends)
            {
                var bare = clause.Declaration is null;
                Sites.Add(new Site(
                    $"catch {(bare ? "Exception" : Names.Type(c.ExceptionType))}",
                    "catch",
                    bare ? "System.Exception" : Names.FullType(c.ExceptionType),
                    null,
                    null,
                    null,
                    InLoop(clause),
                    clause.SyntaxTree,
                    clause.SpanStart,
                    clause.SpanStart,
                    clause.Block.SpanStart));
            }
        }

        private void Unbound(SyntaxNode syntax, string why)
        {
            var name = syntax switch
            {
                InvocationExpressionSyntax i => NameOf(i.Expression)?.ToString() ?? i.Expression.ToString(),
                ObjectCreationExpressionSyntax c => c.Type + ".new",
                _ => "new",
            };
            Add($"?{name}", "call", $"?{name}", null, null, why, syntax);
        }

        private void Add(
            string name,
            string form,
            string callee,
            IReadOnlyList<string>? overrides,
            string? follow,
            string? unresolved,
            SyntaxNode syntax)
        {
            // A chain a.B().C() starts at `a` for both calls: the name tells them apart.
            var at = (syntax switch
            {
                InvocationExpressionSyntax i => NameOf(i.Expression) ?? i.Expression,
                MemberAccessExpressionSyntax m => m.Name,
                _ => syntax,
            }).SpanStart;
            Sites.Add(new Site(
                name, form, callee, overrides is { Count: > 0 } ? overrides : null, follow, unresolved,
                InLoop(syntax), syntax.SyntaxTree, at, syntax.SpanStart, syntax.Span.End));
        }

        private static SyntaxNode? NameOf(ExpressionSyntax e) => e switch
        {
            MemberAccessExpressionSyntax m => m.Name,
            MemberBindingExpressionSyntax b => b.Name,
            SimpleNameSyntax n => n,
            _ => null,
        };

        private bool InLoop(SyntaxNode node)
        {
            for (var n = node; n != _root && n.Parent is { } parent; n = parent)
            {
                var repeated = parent switch
                {
                    WhileStatementSyntax or DoStatementSyntax => true,
                    CommonForEachStatementSyntax f => n == f.Statement,
                    ForStatementSyntax f => n != f.Declaration && !f.Initializers.Contains(n),
                    _ => false,
                };
                if (repeated)
                {
                    return true;
                }
            }

            return false;
        }

        // The type before the conversions the compiler adds.
        private static ITypeSymbol? Source(IOperation o)
        {
            while (o is IConversionOperation { IsImplicit: true } c)
            {
                o = c.Operand;
            }

            return o.Type;
        }

        private static bool IsQuery(ITypeSymbol t) =>
            t.AllInterfaces.Prepend(t).Any(i => i.Name == "IQueryable"
                && i.ContainingNamespace?.ToDisplayString() == "System.Linq");
    }
}
