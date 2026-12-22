# Inventory of a C# flow's effects: design

Status: approved and built, with the three recommended choices. The format as built is in
`docs/effects-format.md`; the last section lists what changed from this design.

**Goal.** List what a C# flow does to the outside (HTTP, database, messages, cache, timers, swallowed
errors), each with its file, lines and quote. Then link each effect to steps of a sketch, or set it
aside with a reason. An effect with neither must show.

**Why.** `src/sourcing.rs` goes from the model to the code: a step cites lines that exist. Nothing
goes the other way, so an effect the model forgot is invisible today.

## 1. Who reads the C#

| | Sees | Misses | Cost |
|---|---|---|---|
| **A. A small .NET tool on Roslyn** (recommended) | every call the compiler resolves, through wrappers, extension methods and interfaces | what no call shows (§4) | .NET SDK for its users, a CI job, the package `Microsoft.CodeAnalysis.CSharp` (others if loading projects needs them) |
| B. An assistant, its citations checked by Keel | intent, SQL text, configuration | whatever it does not think of: Keel checks what is cited, never what is not | none to build; paid at each reading |
| C. A text search | the names it is given | wrappers, aliases, which calls belong to the flow | small, no dependency |

The inventory exists to find omissions, so its list must not come from whoever may have made them.
That rules out B as the reader. B stays useful for the next job, proposing the links.

**The contract is the inventory file, not the tool.** Keel reads JSON; its three Cargo dependencies
do not change. The tool lives in `tools/csharp-effects/` and cargo never builds it.

**How it loads a project.** It asks MSBuild for each project's sources and references, and compiles
in memory. Tried on throwaway projects: after a restore, MSBuild gives both without building, the
package's library included; a project with several target frameworks needs one named (`--framework`).
Not tried: following calls from one project into another. MSBuild then names a library that nobody
built, so the tool must put the compilation of the referenced project's sources in its place, in
dependency order. A large solution was not tried either. MSBuild runs the project's own build logic,
so the tool is only for code you would build.

## 2. What is read

**A flow** is one or more entry methods (`--entry Accounts.AccountHandler.CreateAsync`) and what they
call in the loaded projects. A call through an interface follows every implementation found, and a
lambda counts as part of the method that holds it.

**An effect is a call that leaves the code, with the path that leads to it.** Two calls to the same
wrapper are two effects. Otherwise a forgotten call would hide behind a wrapper that is already
linked. A call back into a method already on the path is listed once, marked recursive, and not
followed. Past a limit on the number of paths, the tool stops with an error: it never truncates.

The tool also lists, with no call to show for them:
- each entry: the request or message received, and its result;
- each `catch` that can end without rethrowing.

A call inside a loop is marked so: a hand-written retry is not recognized as one.

**Keel classifies, the tool only reports what is called.** A catalogue in Keel, seeded from the .NET
rows of `code-signs.md`, gives a call one of these:

- **a kind**: `http`, `db.read`, `db.write`, `db.transaction`, `message.publish`,
  `message.consume`, `cache`, `file`, `timer`, `background`, `retry`;
- **`none`**, only for listed parts of the base library (collections, text, `Enumerable`...), never
  for a package: a `none` that is too wide is the one mistake that hides an effect;
- **`unknown`** for the rest, unresolved calls included. It must be decided like an effect.

## 3. Two files

**The inventory** (`*.effects.json`), written by the tool, never by hand:

```json
{ "format": 1, "program": "accounts", "commit": "<revision>",
  "entries": ["Accounts.AccountHandler.CreateAsync"],
  "read": { "projects": 1, "files": 4, "methods_reached": 6 },
  "calls": [
    { "id": "AccountHandler.CreateAsync > AccountApi.FindAsync#1 > HttpClient.GetAsync#1",
      "callee": "System.Net.Http.HttpClient.GetAsync",
      "source": "src/AccountApi.cs", "line": 14, "quote": "await http.GetAsync(...)" }
  ],
  "not_reached": [ { "member": "TraceHandler.SendAsync", "calls": 1 } ] }
```

An id is the path: `Type.Method` for the entry, then one hop per call, `Type.Method#n`, where `n`
counts the calls to that same method in the body of the hop before, in source order, from 1. It holds
no line number, so it survives moved lines.

`source`, `line`, `end_line` and `quote` are those of `Evidence`, so `check_citation` applies
unchanged. The tool refuses a tree whose tracked files have changes (a restore only adds untracked
ones), and Keel re-reads each quote at `commit`.

**The links** (`*.links.json`), written by a person or an assistant:

```json
{ "format": 1, "sketch": "account",
  "links": [ { "effect": "<id>", "quote": "...", "steps": ["handler.find", "remote.absent", "remote.found"] } ],
  "outside": [ { "effect": "<id>", "quote": "...", "why": "metrics only, nobody reads them back" },
               { "callee": "Acme.Metrics.*", "why": "..." } ] }
```

- Each effect is in `links` or in `outside`, once. In neither, it is **undecided**.
- One effect may have several steps (a call and its replies). Several effects may share a step.
- `callee` sets aside unknown calls only, never one the catalogue gives a kind.
- A link whose effect is gone, or whose quote changed, is reported and must be looked at again. Two
  identical calls that swap places cannot be told apart.
- A step with no effect is listed, not refused: a crash or a lapse has no code.

On the account sketch the rule holds: the entry gives `handler.end`, the first read `handler.find`
and its two replies, the second `handler.find_again` and its two, the creation and the save theirs.
All 13 steps are covered.

## 4. What it does not see

| Blind spot | What the report does |
|---|---|
| Reflection, `dynamic`, delegates from elsewhere | the call is listed as unknown, not what it runs |
| Injection picks one implementation | all are followed: too many effects rather than too few |
| A mediator that dispatches to a handler (changed since: see the end) | the dispatch is unknown, the handler is in `not_reached` |
| Middleware, interceptors, hosted services, consumers | those that call outside are in `not_reached`, until named as entries |
| Behaviour configured at startup (a retry policy from a package) | not seen, unless the startup method is an entry |
| Inside libraries: retries of a driver, several statements in one save | one call, one effect |
| Stored procedures, triggers | the call is seen, not what it runs |
| Source generators | not run: a call to generated code is unresolved, so unknown |
| Property reads on outside types | counted, not listed |
| Order, conditions, values | not in the inventory: replay checks them |

Every report ends with what it read, what it did not reach, and this sentence: *nothing undecided
does not prove that the model is complete*. A link is a claim: nothing checks that the step models
the effect well. `not_reached` is information and does not change the exit code. The inventory
changes no verdict.

## 5. The command

```
dotnet run --project tools/csharp-effects -- <project> --entry <method>... [--framework <tfm>] > flow.effects.json
keel sketch effects <sketch> <links> <effects> [<repository>] [--map <map>] [--json]
```

Exit code: 0 when every effect is decided, no link is stale and every citation read is found, 2
otherwise, 1 on an input error. The repository is a positional argument, as in `keel sources check`;
without it the report says that no citation was checked.
`--json` gives the undecided effects in the form of the links file, ready to complete.

**With replay.** `--map` joins effect → steps → events: for each effect, the lines where to record
and the events to record there (`FIND` before the call, `FIND.reply` after). It also lists the map's
events that no effect gives.

## 6. Known-answer test

A new C# program of about 120 lines, written for this test on the base library alone: the account
flow, with its traps. **Frozen with SHA-256 in a commit before any tool code:** the program, its
effects written by hand, the links, the sketch, the map and the expected state of each effect. The
inventory cannot name the commit that adds it: it says `v1`, and the tests copy the program into a
temporary repository tagged `v1`, as `tests/dossier_api.rs` does.

| Trap | Expected |
|---|---|
| an audit call sent through the same wrapper as the reads, absent from the links | undecided, on its own path |
| a call the catalogue does not know | undecided, `unknown` |
| a `catch` that swallows the timeout | listed, linked to `remote.timeout` |
| the wrapper called for the first read and for the read after a timeout | two effects |
| a call from the handler into a second project, by an interface | followed to its outside call |
| an HTTP handler that only the startup code registers | in `not_reached` |
| **known blind spot:** the save runs a stored procedure that also writes a history table | one effect; the second write appears nowhere |

Then: lines moved (same ids), one link removed (undecided), one call removed from the code (stale
link). These are known answers, not predictions. A difference is explained; the expected answer stays.

## 7. Size and order of work

One PR, five commits: the frozen test; the reader (about 800 lines of C#); the classification, links
and report (about 500 lines of Rust, plus the catalogue); the command and `--map`; the docs
(`docs/effects-format.md`, README). Rust tests run on the committed inventory, without .NET. A new CI
job installs the SDK, runs the reader on the program and compares.

The first thing to build is the read across two projects: if it needs more than planned, the design
comes back here before the rest.

This test does not cover the catalogue's rules for packages (EF Core, Dapper, brokers, Redis, Polly).
A misspelt rule gives `unknown`, which shows.

**Main risk: noise.** If a real flow gives too many unknown calls, nobody will decide them. This is
not measured; the first real flow will tell.

## Decisions to take

1. **The reader:** A, a Roslyn tool in this repository (recommended), or B or C.
2. **Unknown calls:** each must be decided, with grouping by `callee` (recommended), or they are only
   counted. Counting is quieter and lets an omission through.
3. **CI:** a .NET job (recommended), or the reader is only tested by hand.

Out of scope: extracting a model, Java, instrumenting a program, any change to existing verdicts.

## What changed when it was built

- **`none` may name a method of a package, one at a time.** Section 2 said never for a package. EF Core
  puts `AsNoTracking`, `Include` or `Add` in every flow, and an unknown call for each is noise. A
  pattern with `*` stays limited to the base library, and a test enforces it.
- **A kind was added, `memory`**: concurrent collections, channels and locks. Requests of one process
  share them, which matters to a sketch.
- **`--out`** writes the inventory to a file: a redirection in Windows PowerShell changes its encoding.
- **Reading across two projects** needed nothing more than planned: one package, no build.
- **The reader lists more implicit calls than planned**: `lock`, indexers, base constructors,
  subscriptions to events, and the code's implementations of a library's virtual methods. A review
  found the last ones missing.
- **A second program**, `tests/fixtures/effects/constructs/`, holds what a reader can miss (a query
  read by a `foreach`, a recursion, `dynamic`, `lock`...). It is not part of the frozen answers: its
  list was written before each run, then corrected twice after one: the order of the `not reached`
  lines, and a library's base constructor, now listed only where the class is created.

## What a first real flow changed

The reader was tried on a private code base. Four things changed. Each has a case written for it in
`tests/fixtures/effects/layers/`. The expected list of its first four entries was committed before the
reader knew these shapes; the fifth, `Flow.Doubts`, came with the code.

- **A body that no class can run is left out**, and named in `not_followed`.
- **A decision may cover a place in the code** instead of one path. Section 1 keeps the paths apart so
  that a forgotten call shows; a decision on a place gives that up, so it holds the number of paths it
  was taken for, and another number shows as changed.
- **A call says when a retry may repeat it.** The reader only records which calls receive the function
  it is written in; the catalogue knows which of them retry.
- **A `dynamic` argument and MediatR's events are followed.** For an event known only as an interface
  the handlers are a guess, and marked so.

Two more things were found on the way. A call to a delegate type declared in the code was not listed
at all: it is now. The expected list of the layered program missed one line, the constructor of
`object`, which the reader already listed: its header says so.
