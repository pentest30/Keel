# Inventory of effects: the inventory and the links

A sketch cites the code it models, and `keel sources check` checks that the citations are there.
Nothing in that says what the sketch forgot. The inventory goes the other way: it lists what the code
does outside, and shows each effect the sketch does not account for.

```
dotnet run --project tools/csharp-effects -- <project.csproj> --entry <Namespace.Type.Method>...
           [--declared <file>] [--out <file>] [--framework <tfm>] [--commit <revision>]
           [--program <name>] [--max-calls <n>]
keel sketch effects <sketch> <links> <effects> [<repository>] [--map <map>] [--json]
keel sketch order <effects> [--method <name>] [--all] [--pairs] [--json]
```

- **The reader** (`tools/csharp-effects`, .NET 10 SDK) reads the C# and writes the inventory. Keel
  never reads C#: the inventory file is the contract, and another reader could write it.
- **Keel** says what each call does, and compares with the links.

An example: the program in `tests/fixtures/effects/accounts/`, its inventory and its links beside it,
and [`sketches/account.sketch.json`](sketches/account.sketch.json). `layers/`, beside it, holds the
shapes of a layered program that section 1 names: shared bodies, retries, `dynamic`, a mediator.
`parcels/` holds calls whose code the reader cannot find, and `parcels.declared.json` where they lead.
`books/` holds requests that a mediator takes to their handlers. `trips/`, `detours/` and `retakes/` hold
writes whose order is to be told (section 7), and `plots/` what would make that report long.

## 1. Reading a flow

A flow is one or more entry methods and what they call. Give the project that holds the
implementations the flow uses, usually the one that starts the program: the projects it references
are read too. The handler's own project may only know interfaces.

- **An effect is a call that leaves the code, with the path that leads to it.** Two uses of one
  wrapper are two effects: a forgotten request does not hide behind a wrapper already linked.
- **A call through an interface or a virtual method** follows every implementation found. Without
  one, the call is listed as not resolved. A body in an abstract class is left out when no concrete
  class of the loaded projects derives from it: `not_followed` names it, since a class of another
  project may run it. A library's own method is listed, and the implementations
  the code gives it are followed too, except through what nearly every type has (`IDisposable`,
  `IEquatable`, collections, the methods of `object`).
- **A request that Refit sends** is `http`, though the code holds no body for it. It is known by the
  attribute of the interface's method, `[Get("/parcels/{id}")]` for example: one of Refit's, or one
  that derives from `Refit.HttpMethodAttribute`. The name of the interface says nothing: without the
  attribute, the call is not resolved. When a class of the code implements the interface too, both are
  listed, the request and what this class does.
- **A call on a WCF proxy** is `http` too: `WCF IOrders.CreateAsync`. The object is the `Channel` of a
  `ClientBase<T>` or what `ChannelFactory<T>.CreateChannel` gives, directly or through a variable, a
  field, a property or a method of the code. A class of the code that implements the contract is not
  followed there, since the proxy's own class is made when the program runs; it is when only some of the
  values are proxies. Without an implementation in the code, `[ServiceContract]` on the interface is enough.
- **Calls that no parenthesis shows** are read: `foreach` over a query, a query handed over as a plain
  sequence, `using`, `lock`, indexers, property bodies, subscriptions to a library's event, the
  initializers and base constructors of what is created.
- **`foreach` runs the enumerator's code, and `using` the code of `IDisposable`'s method**, even when
  the class does not show it as its own. Both look at the declared type, and follow the classes of the
  code that it allows. An enumerator returned as `IEnumerator<T>` may be any that the code writes for
  this `T`, so there may be one too many.
- **A lambda or a local function** belongs to the method that holds it, whether it runs or not. What
  it calls says which library calls receive it (`given_to`), directly or through the methods it is
  handed to: this is how a request is known to be retried.
- **A function received as a parameter** runs code written where the caller hands it over, and listed
  there. When the caller hands over something else (a field, its own caller's function), the call of
  the parameter stays unknown.
- **A `dynamic` argument** does not hide the call when one method fits: it is followed. When several
  fit, or when the receiver is `dynamic`, the call is not resolved.
- **What is given to a mediator** leads to its handlers, each one as its own class: a base class shared
  by all does not lead to the others. Two libraries are known, MediatR and the one named Mediator: their
  events (`IPublisher.Publish`), their requests, commands and queries (`ISender.Send`) and their streams
  (`ISender.CreateStream`). In MediatR 8 and before, `IMediator` declares the first two itself, and a
  handler may derive from a class of the library (`AsyncRequestHandler`): both are known. An event leads to every handler of its type and of the types it derives
  from; a request, to the handler of its own type. When several classes handle one request, all are
  followed, marked `approximate`, though only one runs.
- **A bus written around the mediator** leads each command to its own handler: the type given to
  `SendAsync<T>(ICommand<T> command)` is kept from the caller down to the send, through several methods,
  as long as it goes from argument to parameter.
- **If the type is known there only as an interface**, the handlers followed are those of the events or
  requests that the flow builds with `new`. **This is an approximation**, marked `approximate`: such a
  message may never be sent there, and one that comes from elsewhere is missed. "The flow" is every
  entry of the run. When no project read handles what is sent, the line says so. The call that sends is
  listed and stays to decide.
- **A `catch`** is listed when it can end without throwing.
- **A call back into a method of the same path** is listed once and not followed. So is a call that only
  leads round in a circle. When the only implementation read of an interface is the very method that
  calls it on another object (a decorator, a proxy), the call is also listed as not resolved.

The reader stops with an error, and writes nothing, when:

- a tracked file has changes, or a compiled file is not in the commit: Keel reads the quotes again at
  that commit;
- there are more calls and paths than `--max-calls` (20,000): a cut list would hide effects;
- a file of declared calls is not valid, or names a method that is not in the code.

It restores the packages and runs the project's own MSBuild logic: **read only code you would build.**
Projects in the SDK style only. A project with several target frameworks needs `--framework`. In
Windows PowerShell, use `--out` rather than `>`, which changes the encoding.

### Saying where a call leads

Some calls lead to code that only the running program knows: a method called by reflection, a
`dynamic` receiver, a dispatcher written in the code base. A file given with `--declared` says where
they lead. It is written by a person or an assistant, like the links:

```json
{
  "format": 1,
  "calls": [
    { "place": "Parcels.Board.AnnounceAsync > ?HearAsync#1",
      "quote": "listener.HearAsync(news)",
      "to": ["Parcels.Mail.HearAsync", "Parcels.Ledger.HearAsync(Parcels.Arrived)"],
      "why": "the listeners that the program is started with" },
    { "place": "Parcels.Machines.Run > MethodBase.Invoke#1", "from": "Parcels.Machines.Start",
      "quote": "machine.GetMethod(step)!.Invoke(Activator.CreateInstance(machine), null)",
      "to": ["Parcels.Sorter.Start"], "why": "the only machine there is" }
  ]
}
```

- **`place` and `quote` are copied from an inventory** read without the file. Any call listed there may
  be declared, a library's too.
- **`to` names methods that have a body**, as `--entry` does, with their parameters when several have
  the name. An interface's method is refused: name each class. Only the body named is followed, not
  those that override it. What this body calls on its own object may lead to every class that derives
  from it, as for an entry.
- **What is found this way keeps its whole path**, through the call:
  `... > ?HearAsync#1 > Mail.HearAsync#1 > ...`. Its `through` names the call. **It is a claim, not a
  proof**: nobody checks that the program really goes there.
- **Nothing is hidden.** The call stays listed, with what it `leads_to`, and stays to decide: the file
  may forget a method. Every effect listed without the file is still there, under the same id. When
  methods call each other in a circle through `from`, the circle is read once more, and its effects
  have one more path.
- **What a mediator is given needs no declaration** when the reader finds its handler: declared too, the
  handler's effects are listed twice, once under the call and once beside it.
- **A declaration holds for every path to the call.** A dispatcher that all events share leads to every
  method declared for it, whatever the event: there may be too many effects. `from` narrows it to the
  paths that go through one method, by its full name. It does not tell apart two calls inside this
  method, nor the values they pass. Several declarations of one call add up.
- **A declaration that matches no call is stale**: its place is gone or not reached, the call reads
  otherwise, or no path to it goes through `from`. It is not followed, and the report says why. Write
  one file per flow.

## 2. The inventory

Written by the reader, never by hand.

```json
{
  "format": 1,
  "program": "accounts",
  "commit": "v1",
  "entries": ["Accounts.AccountHandler.CreateAsync"],
  "read": { "projects": 2, "files": 7, "methods_reached": 10, "properties": 15,
            "operators": 0, "compile_errors": 0 },
  "calls": [
    { "id": "AccountHandler.CreateAsync > UdpCounters.Add#1 > UdpClient.Send#1",
      "place": "Accounts.App.UdpCounters.Add > UdpClient.Send#1",
      "form": "call", "callee": "System.Net.Sockets.UdpClient.Send",
      "source": "src/Accounts.App/UdpCounters.cs", "line": 12,
      "quote": "udp.Send(line, line.Length)" }
  ],
  "not_reached": [
    { "member": "TraceHandler.SendAsync", "source": "src/Accounts.App/TraceHandler.cs", "line": 9,
      "callees": ["System.IO.File.AppendAllTextAsync", "System.Net.Http.DelegatingHandler.SendAsync"] }
  ]
}
```

| Field | Content |
|---|---|
| `calls[].id` | the path: the entry, then one hop per call. `Type.Method#n` is the `n`-th call to that method in the body of the hop before. No line number: moved lines keep their ids |
| `place` | the call in the code, the same for every path: the full name of the method that holds it, then its hop. No line number here either |
| `form` | `entry`, `call`, `catch` or `recursion` |
| `callee` | the method's full name without type arguments, or the exception caught |
| `overrides` | the methods of base types it overrides, if any |
| `request` | the request to another program that the callee is: `GET /parcels/{id}`, as its attribute says, or `WCF IOrders.CreateAsync`. The verb is the attribute's name when the attribute is not one of Refit's |
| `lock` | the lock function of the database that the call runs, when its SQL text is constant and does nothing else: `pg_advisory_xact_lock` |
| `source`, `line`, `end_line`, `quote` | as in a citation |
| `loop` | true when a loop repeats the path. A hand-written retry is not recognized as one |
| `unresolved` | why the reader does not know what is called |
| `given_to` | the places of the library calls that receive the function this call is written in |
| `read_elsewhere` | true when what the call runs is a function that the caller hands over, listed there. For an execution strategy of Entity Framework, a function written at the call too |
| `approximate` | why the path may be wrong |
| `handled` | true on a mediator's send when the class that handles the message is known and followed |
| `leads_to` | the methods that the file of declared calls gives for this call, on this path |
| `through` | the places of the declared calls that the path goes through |
| `declared` | the declarations themselves, with `stale` when one matches no call. Absent without a file |
| `not_followed` | the methods left out though a call of the flow may run them, and why. Absent when there are none |
| `not_reached` | the methods that call outside and that no entry reaches |
| `flows` | the ways through each method that leads to a call listed, for section 7. Absent in an inventory written before, which stays valid; nothing in sections 3 to 5 reads it |
| `read` | what was read, and what was seen and only counted |

## 3. What a call does

Keel's catalogue (`src/effects/catalogue.json`) gives each callee a kind:

| Kind | Examples |
|---|---|
| `http` | `HttpClient.SendAsync` |
| `db.read`, `db.write`, `db.transaction` | a query that runs, `ExecuteNonQueryAsync`, `SaveChangesAsync`, `BeginTransaction` |
| `message.publish`, `message.consume` | a broker's send, receive and acknowledgement |
| `cache` | Redis, `IMemoryCache` |
| `memory` | concurrent collections, channels, locks: what requests of one process share |
| `file`, `timer`, `background`, `retry` | `File`, `Task.Delay`, `Task.Run`, a Polly pipeline |
| `entry`, `swallow` | the entry itself; a `catch` that can end without throwing |
| `none` | nothing outside: text, collections, building a query or a request |
| `unknown` | all the rest |

- **`unknown` must be decided like an effect.** Logging, mediators, delegates and client libraries are
  unknown until you say otherwise.
- **`none` is the one answer that can hide an effect.** It covers families of methods in the base
  library only (`System.*`). Elsewhere it names one method at a time.
- **What works on something already listed is `none`**: reading the body of a reply, the rows of a
  reader, a call marked `read_elsewhere`.
- **Some `none` may do a little more.** `DbSet.AddAsync` may ask the database for the next number
  of a sequence, as `Add` may. `ClaimsPrincipal.FindFirst` runs the function it is given, as LINQ does. `IMapper.Map`
  stays `unknown`: it runs the converters of the code.
- **An effect is "retried by" a call** when `given_to` leads to one whose kind is `retry`.
- **The kind comes from the name**, except for a call that has a `request`: it is `http`, so a
  `callee` of the links does not set it aside. `ExecuteScalarAsync` is a `db.read` even if its SQL writes: read
  the quote. A `lock` keeps its kind here: only section 7 sets it aside.
- **Few rules for packages are covered by the repository's tests**: Polly's, Refit's attributes, WCF's
  proxies, and how the two mediators are followed. The others were tried once, on a throwaway program, for EF Core, Dapper, Npgsql,
  StackExchange.Redis, Confluent.Kafka, RabbitMQ.Client, MassTransit and SignalR. Those left (SqlClient, Azure, AWS, Hangfire, Quartz,
  NServiceBus, gRPC...) were not. A misspelt rule gives `unknown`, which shows.

## 4. The links

Written by a person or an assistant, and read against the sketch.

```json
{
  "format": 1,
  "sketch": "account",
  "links": [
    { "effect": "AccountHandler.CreateAsync > AccountStore.SaveAsync#1 > DbCommand.ExecuteNonQueryAsync#1",
      "quote": "command.ExecuteNonQueryAsync(stop)",
      "steps": ["handler.save", "store.saved"] },
    { "place": "Accounts.App.AccountStore.SaveAsync > catch DbException#1", "paths": 1,
      "quote": "catch (DbException)", "steps": ["store.refused"] }
  ],
  "outside": [
    { "effect": "AccountHandler.CreateAsync > UdpCounters.Add#1 > UdpClient.Send#1",
      "quote": "udp.Send(line, line.Length)", "why": "counters, nobody reads them back" },
    { "callee": "Microsoft.Extensions.Logging.*", "why": "logs" }
  ]
}
```

- **Each effect is in `links` or in `outside`, once.** In neither, it is undecided.
- **`place` decides every path to one call at once**, and `paths` says how many there were. Use it for
  what the code does there whoever calls: what each save publishes. Use `effect` when the caller
  matters: two saves may be two steps, and a request may be retried on some paths only.
- **With another number of paths, the decision is reported as changed.** Without this, a call nobody
  thought of would hide behind a shared method. The number counts the paths that have an effect.
- **`effect` comes before `place`, and `place` before `callee`.** A `place` whose paths are all decided
  by `effect` is stale.
- **One effect may have several steps**, a request and its replies. Several effects may share a step.
- **`callee` sets aside unknown calls by name**, never an effect that has a kind. A request that Refit
  sends was unknown in older inventories: once the code is read again, a `callee` that names it is stale.
- **`quote` is copied from the inventory.** If the call reads otherwise later, the decision is
  reported as changed. Two identical calls that swap places cannot be told apart.
- Any object may carry a `note`, which is ignored.

`--json` gives `to_decide`: what is undecided in this form, with the steps to fill in. It is a `place`
when no path to it is decided, one `effect` each otherwise. Before you keep a `place`, read its paths.

## 5. The report

| Part | Meaning |
|---|---|
| UNDECIDED | neither linked nor set aside |
| CHANGED | decided for a call that reads otherwise now |
| STALE | a decision whose effect or place is gone, a `callee` that matches nothing, or a declaration that matches no call |
| declared by hand | for information: where these calls lead, and the reason given |
| not followed | for information: a body left out because no class of the loaded projects can run it |
| steps with no effect | for information: a crash or a lapse has no code |
| not reached | for information: a method that calls outside and that no entry reaches. A framework may call it: if it is part of the flow, name it as an entry |
| citations | with a repository, each quote is read again at the inventory's commit |

**The paths to one place are told together when they have the same state and the same decision**, and
only then: otherwise each group says how many paths it has, and what the others are. The paths that a
retry may repeat are told apart from the others. Four paths are shown, `--json` has them all.

Exit code: 0 when nothing is undecided, changed or stale and every quote read again is in its lines; 2
otherwise; 1 on an input error.

**With `--map`** ([trace-format.md](trace-format.md)), each effect names the events to record at its
lines for a replay, and the report lists the events of the map that no effect gives.

## 6. What it does not see

- **Inside libraries and the database**: a driver's retries, the statements of one save, a stored
  procedure, a trigger. The call is seen, not what it runs. The example holds such a write on purpose,
  and the report does not show it.
- **What the startup code configures**: a retry policy from a package, an interceptor. The handlers
  written in the code base are in `not_reached`.
- **Which implementation injection picks**: all those a class can run are followed, so there may be too
  many effects. If the class is in a project that was not read, its base's body is in `not_followed`.
- **Reflection, delegates, a `dynamic` receiver, `using` on what is declared as a library's type**
  (`IDisposable`, for example): the call is listed as unknown, not what it runs, until you say where
  it leads (section 1). The reader does not check what you say, nor find what you forgot.
- **Some retried calls are not marked.** A function is followed from argument to argument and through a
  local variable assigned once, not through a field, a return value, a condition or a second
  assignment. A retry written by hand or set up at startup is not seen. No mark does not mean that the
  call is made once.
- **What a mediator runs around a request**: the pipeline behaviors, which may open a transaction or
  retry. Nothing on the line of `Send` says that there are some; those of the code base are in
  `not_reached`. Whether the program registers a handler is not checked either.
- **Other mediators**, an event or a request built by reflection, and a handler that only inherits its
  `Handle` from a library's class and writes none: the handlers are in `not_reached`, and can be declared.
- **A WCF proxy received from outside**, as a parameter or from injection, looks like any interface: the
  classes of the code that implement it are followed.
- **Generated code**: source generators are not run. Their methods are listed as not resolved, except
  Refit's requests. A `partial void` method that nobody wrote is not listed: the compiler removes its
  calls. This holds when neither the method nor its class has an attribute that could ask a generator
  to write it, `System.*` aside; a generator that needs none would be missed. In `not_reached`, these have only their name, so they show as `unknown`. A prefix
  or headers set elsewhere (`[PathPrefix]`, the client's base address) are not in `request`.
- **A `none` by name**: a query already handed over as `IEnumerable` is counted where it is handed
  over, not where it is read. A collection that the code writes itself and reads through
  `IEnumerable`, `IList` or `IDictionary` is not followed: what it does shows only in `not_reached`.
- **Properties and operators of libraries**: reads and writes are counted, not listed. Indexers are
  listed.
- **Static initializers**: no line calls them. They are in `not_reached`, as `Type.static`.
- **Values.** The inventory says that a call exists, not with what. The lines in `calls` do not say
  when it runs either: section 7 says what the code shows of it, and trace replay looks at what a run did.

**Nothing undecided does not prove that the model is complete.** A link is a claim: nothing checks
that the step models the effect well.

## 7. Order, conditions and windows

```
keel sketch order <effects> [--method <name>] [--all] [--pairs] [--json]
```

Needs only the inventory. It looks at the **lasting writes**: what stays when the program stops. These
are the kinds `http`, `db.write`, `message.publish`, `message.consume` and `file`, less the calls that
only read by their name or their verb, and the jobs that Hangfire and Quartz keep. Two more rules:

- **A cache that several programs share lasts**: Redis, `IDistributedCache`, `HybridCache`. Such a write
  is always marked `[cache]`. A command that is not known to only read counts as a write, and
  `GetOrCreate` counts as a read. `IMemoryCache` goes with the program: it does not count.
- **A database lock does not last.** `SELECT pg_advisory_xact_lock({0})` has the name of a write, and
  keeps nothing. This holds only for a constant text given to the call, that does nothing but call `pg_advisory_*`,
  `sp_getapplock` or `sp_releaseapplock`. Any other text counts, a `SELECT` too: it may call a function
  that writes. A lock kept in Redis (`LockTake`) counts: it stays until it expires.

**The report starts with what it cannot say.** A call that the catalogue does not know may write, so the
absence of a window proves nothing on a path that has one:

```
Cannot conclude for Buses.Flow.Loses: no write is known to follow another, but 4 calls on its paths are unknown and may write: MediatR.IMediator.Send, System.Net.Mail.SmtpClient.SendMailAsync, System.IO.Stream.Flush, System.Text.Json.JsonSerializer.DeserializeAsync.
```

The number counts places in the code. Five methods are named at most: first the sends to a handler that
was not found, then what is not resolved, the functions received and the network clients, last what is
named like a read, the JSON, the streams and the object mappers. The list of all of them ends the report. A send that is `handled`, or declared, is not one.
Two more lists follow it, so that nothing is left out in silence:

- **The calls that only log or print** (`ILogger`, Serilog, NLog, log4net, `Console.WriteLine`), by class and
  method. They are `unknown` for section 3, and are not counted here: a line of a log is not a state of the program.
- **The calls that run a function told where it is written.** `Func.Invoke` and the execution strategies of Entity
  Framework do nothing else that lasts. Where the function comes from elsewhere, a field for example, the
  same call is unknown, and named among the first.

The method of each entry is told in full. Then each other method where a write may follow another takes
one line: its file, the line of its first write, how many writes and windows. When no write is known to
follow another in the entry itself, the methods that its writes lead to are told in full instead, and the report
says so.
`--method <name>` tells one method, by its name or the end of it. `--all` tells every method and every
window.

```
Trips.Desk.Books  (Desk.cs)
  if      seat.Length == 0: false (line 12)
  A  line 17   Store.HoldAsync#1
       writes  System.Data.Common.DbCommand.ExecuteNonQueryAsync [db.write] Writers.cs:13
  B  line 24   Bank.ChargeAsync#1
       writes  System.Net.Http.HttpClient.PostAsync [http] Writers.cs:28
       if      fare <= 0: false (line 18)
  C  line 25   Printer.Print#1
       writes  System.IO.File.WriteAllText [file] Writers.cs:33
       if      fare <= 0: false (line 18)
  A then B, always
       stops if fare <= 0: true
       stops if one throws: Rules.Check#1
  B then C, always
```

- **Per method.** A letter is a call of the method that writes, itself or further down. Two writes
  are told in the method where their paths part, once, whatever the number of paths to it.
- **One letter per call.** When several classes may answer a call, it keeps one letter, and has one window
  with each other call. `one of` names the classes that write and counts the others. The windows say
  `always` only if each class always writes. What only some classes do is said with their name. Two calls on one
  line are two letters. Several places that call the same method take one line, with their number:
  `--all` gives each class and each place, `--json` each class with its own windows.
- **Order.** `always`: no way reaches the second without the first being over. `maybe`: some way has
  the first, then the second. `order unknown`, with the reason: the second may start while the first
  runs (`Task.WhenAll`, a call not awaited), or the reader does not know when one runs (a function given
  to a library, a sequence read later, a declared call, a method it refuses to follow).
- **Conditions.** The tests with a side that leads to the write and another that may not: `if`,
  `switch`, `??`, `?.`, loops, early returns, `catch`. Those of all the writes of a method are said
  once, above them. One that several writes have, not all, is told in full with a number at the first
  of them, then by this number: `if      1 to 3 above`. Each is taken alone: **two tests on the same value are not tied**, so some ways
  shown cannot happen. A test inside a loop, a branch or the filter of a `catch` counts when it is read. A test whose
  two sides go on is not told because a call of one side may fail: only the `catch` that writes says
  `caught`. In a function that is run again, what is thrown leaves it, or leads to a `catch` around it.
- **Windows.** Two writes with none in between, and what the code shows that can stop the program
  there: a side that leaves, a call that may throw or be cancelled (reading or setting a plain
  `{ get; set; }` property is neither). **The process can stop in every window**, and the second write
  can fail: neither is repeated on each line. A window is not a defect: whether what is left half done
  is repaired later is for the reader of the report to say.
- **Marks on a window**: `after an exception`, `from one turn to the next`, `if both writes use it, in the
  transaction opened line n`. The method opens that transaction before the first write and commits
  it after the second, on every way between the two: when a retry gives another way, the mark is not
  there. **Whether both writes use it is not checked**: another module may commit on its own.

- **Windows counted, not told.** A library may run a function again when it fails (Polly, the execution
  strategies of Entity Framework). When this function opens the transaction of the first write, and no
  other way leads to the second, the window takes no line of its own: they share one, with their number
  and their letters. **This does not say that they are harmless**: a write may commit on its own, and the
  first run may have committed before it was run again. A retry without a transaction is told like any
  window: a request sent twice is one of them.

```
Retakes.Desk.Moves  (Desk.cs)
  A  line 19   Store.HoldAsync#1
       writes  System.Data.Common.DbCommand.ExecuteNonQueryAsync [db.write] Desk.cs:112
  B  line 20   Store.SellAsync#1
       writes  System.Data.Common.DbCommand.ExecuteNonQueryAsync [db.write] Desk.cs:119
  A then B, always; if both writes use it, in the transaction opened line 18
  2 more windows only when the transaction opened line 18 is run again: A then A, B then A. What the first run committed is kept, and a write may commit on its own. --all tells them
```

  Some writes only fill a cache: `x = Get(key); if (x is null) { x = query; Set(key, x); }`. Stopping
  before or after them loses nothing that the database does not have. Their windows share one line too,
  and the writes around them have the window that they would have without them. **This does not say that
  the cache is right**: what it keeps may be out of date later. In a transaction that the method opens, the
  cache may keep what is never saved: such a window is told like any other. In one opened elsewhere, this
  does not show. Only this form counts, or the same with a way out when the cache held something:
  the same cache and the same key, never assigned again; a test on nothing else; what a query of Entity
  Framework gives, copies of rows (`AsNoTracking`), plain columns or a count, with nothing computed, no constant and
  nothing from the caller, and that nothing touches before it is kept. An object that the context follows is
  refused, `Find` too: the code may have changed it without saving it. So are a value read, changed and
  written back, a mark that something was done, a counter, a query made by another method of the code: these
  are writes like any other.

```
Plots.Cached.Moves  (Cached.cs)
  A  line 26   Journal.NoteAsync#1
       writes  System.IO.File.AppendAllTextAsync [file] Units.cs:28
  B  line 27   Cached.IdOf#1
       writes  StackExchange.Redis.IDatabaseAsync.StringSetAsync [cache] Units.cs:97, after a miss
       writes  Microsoft.Extensions.Caching.Distributed.DistributedCacheExtensions.SetStringAsync [cache] Units.cs:109, after a miss
  C  line 28   Journal.CloseAsync#1
       writes  System.IO.File.WriteAllTextAsync [file] Units.cs:30
  A then C, always
       stops if one throws: Cached.IdOf#1 (or is cancelled)
  2 more windows with a cache filled after a miss: A then B, B then C. It keeps what a query read, which may be out of date later. --all tells them
```

`--pairs` gives every two writes of each entry by their ids. `--json` always gives everything: `retry` on a
window is the line of the transaction that is run again, `fill` marks a cache filled after a miss, `letter` on a write
is its name in the text (`quote` and `one_of`: the call and how many classes may answer it), and `starts` says where each entry is told, how
many calls on its paths are `unknown`, and what they call (`may_write`), in the order above; `only_say` and
`told_elsewhere` are the two last lists. Exit
code: 0, or 1 on an input error or when no method has the name asked for.

A method in `flows` has `of` (its name, and what it runs for when that changes what it calls), `place`
(its name alone, when that differs), `source`, `leads` (the flow that each hop leads to), `points`,
`unplaced` (the hops that no point holds: their order is unknown) and `unknown` (why there are no points).
Point 0 is the start, 1 the end, 2 the end by an exception. The fields of a point, all optional:

| Field | Content |
|---|---|
| `calls`, `one_of`, `maybe` | the hops that run here: all, one of them, perhaps. `quote` is the call, for `one_of` |
| `fills` | these calls put in a cache what a query gave: `read` are the hops that found nothing there, `from` those of the query |
| `later` | why these calls may still run when the point is left; without it, they are over |
| `over` | the hops of earlier calls that are over once this point is passed: it awaits them |
| `waits` | the text of an `await` that is not on the call itself: a variable, `Task.WhenAll`, something not listed |
| `cancel` | the call is given a cancellation token |
| `test`, `is` | the test, and one answer for each point of `next`. `loop`: the test of a loop |
| `reads` | the calls that give the sequence this point moves on |
| `catch`, `yields` | the `catch` entered, the item given |
| `forks` | the points where other code starts that nobody is known to wait for, and `why` |
| `again` | a turn ends here: `next` says where the following one starts. Without `next`, the function may be run again |
| `next`, `throws` | the points that follow, and those that follow an exception |

What it refuses or does not see, besides section 6:

- **`goto`, a local function that calls itself, a method of more than 20,000 points**: the method's
  `unknown` says it, and every order that goes through the method is unknown.
- **Every call may throw; other expressions are not told as stops**: an index out of range, a null
  receiver, a division, a cast.
- **A call that throws counts as not having written.** In `try { await ReserveAll(); } catch { await
  Restore(); }`, no window goes from the first to the second, though `ReserveAll` may have written some
  lines before it failed. Its own block says so: a write, then the same one at the next turn.
- **What runs a function it is given** is known for `Task.Run`, the execution strategies of Entity
  Framework and Polly. For any other library the order is unknown.
- **A transaction opened elsewhere**, a `TransactionScope` or a mediator's behavior around the handler, is
  not seen.
