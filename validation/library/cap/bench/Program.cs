// Fault-injection bench for CAP v10.1.0's publish path (PostgreSQL storage, RabbitMQ transport).
// Each test answers a premise or a counterexample of Keel's model of that path
// (../cap.design.json, ../cap.problem.json); ../REPORT.md gives the results.
//
// Needs PostgreSQL on localhost:55432 (password "bench") and RabbitMQ on localhost:55672, in the
// containers keel-cap-pg and keel-cap-rmq (run.ps1 starts them). Some tests stop and start
// keel-cap-rmq with the docker CLI (the DOCKER environment variable, else "docker").
//
// CAP's code is not modified. Its timing options are shortened so that each test takes seconds:
// FailedRetryInterval 1 s (default 60), FallbackWindowLookbackSeconds 2 s (default 240),
// CollectorCleaningInterval 1 s (default 300); RabbitMQ client timeouts 3 s. A test that
// changes another option says so.
// Faults are injected from outside: process kills (a DiagnosticListener subscriber that kills
// the process on CAP's BeforePublish event, after the commit and before the transport send),
// docker stop/start of the broker, a second CAP host, rows written directly to cap.published.

using System.Collections.Concurrent;
using System.Diagnostics;
using DotNetCore.CAP;
using DotNetCore.CAP.Diagnostics;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Hosting;
using Microsoft.Extensions.Logging;
using Npgsql;
using RabbitMQ.Client;

// The RabbitMQ client and CAP write connection errors to the console: keep them out of the report.
Console.SetOut(TextWriter.Null);
var mode = args.Length > 0 ? args[0] : "all";
if (mode == "child")
{
    await B.Child(args[1], args[2], args[3], int.Parse(args[4]), int.Parse(args[5]));
    return 0;
}

await B.WaitReady();
var capAssembly = typeof(ICapPublisher).Assembly;
B.Out.WriteLine($"CAP under test: {capAssembly.GetName().Name} "
    + (System.Reflection.CustomAttributeExtensions.GetCustomAttribute<System.Reflection.AssemblyInformationalVersionAttribute>(capAssembly)?.InformationalVersion ?? "?")
    + $" ({Path.GetFileName(Path.GetDirectoryName(capAssembly.Location))})");
var selected = mode == "all" ? B.Tests : B.Tests.Where(t => t.Name == mode).ToArray();
if (selected.Length == 0)
{
    Console.Error.WriteLine($"unknown test '{mode}'; tests: {string.Join(", ", B.Tests.Select(t => t.Name))}");
    return 2;
}

var results = new List<(string Name, string Result)>();
foreach (var (name, run) in selected)
{
    B.Out.WriteLine($"== {name}");
    string result;
    try { result = await run().WaitAsync(TimeSpan.FromMinutes(10)); }
    catch (Exception e)
    {
        result = $"ERROR {e.GetType().Name}: {e.Message}";
        await B.EnsureBrokerUp();
    }
    B.Out.WriteLine($"[{name}] RESULT: {result}");
    results.Add((name, result));
}
B.Out.WriteLine("== summary");
foreach (var (name, result) in results) B.Out.WriteLine($"{name,-22} {result}");
return results.Any(r => r.Result.StartsWith("ERROR") || r.Result.StartsWith("UNEXPECTED")) ? 1 : 0;

static class B
{
    public static readonly TextWriter Out = new StreamWriter(Console.OpenStandardOutput()) { AutoFlush = true };

    const int PgPort = 55432;
    const int RmqPort = 55672;
    const string RmqContainer = "keel-cap-rmq";

    public static readonly (string Name, Func<Task<string>> Run)[] Tests =
    {
        ("kill-after-commit", KillAfterCommit),
        ("kill-mid-retry-pass", KillMidRetryPass),
        ("two-collectors", TwoCollectors),
        ("poison-row", PoisonRow),
        ("serializer-rollback", SerializerRollback),
        ("broker-down-gives-up", BrokerDownGivesUp),
        ("failed-row-expires", FailedRowExpires),
        ("broker-nacks", BrokerNacks),
    };

    // ---- tests ---------------------------------------------------------------------------

    // Premise workers_keep_no_volatile_state: the process dies after the commit, before the
    // send. The message lives only in the committed row (status Scheduled); a restarted host's
    // retry pass must find it and publish it.
    static async Task<string> KillAfterCommit()
    {
        const string db = "bench_kill_commit", ex = "bench.kill.commit", topic = "bench.kill.commit.placed", q = "bench.kill.commit.q";
        await ResetDb(db);
        await DeclareQueue(ex, q, topic);

        var (code, output) = await RunChild(db, ex, topic, "1", "1");
        B.Out.WriteLine($"  child exit {code}: {output.Trim()}");
        var orders = await Scalar<long>(db, "SELECT count(*) FROM orders");
        var rows = await PublishedRows(db);
        var queued = await Count(q);
        B.Out.WriteLine($"  after the kill: orders={orders}, cap.published=[{string.Join(", ", rows)}], queue={queued}");
        if (orders != 1 || rows.Count != 1 || !rows[0].StartsWith("Scheduled") || queued != 0)
            return "UNEXPECTED: the kill did not land between the commit and the send";

        var rec = new Recorder();
        using var host = await StartCap(db, ex, rec);
        var sent = await WaitFor(TimeSpan.FromSeconds(30),
            async () => await Count(q) >= 1 && (await PublishedRows(db))[0].StartsWith("Succeeded"));
        rows = await PublishedRows(db);
        queued = await Count(q);
        B.Out.WriteLine($"  after a restart: cap.published=[{string.Join(", ", rows)}], queue={queued}");
        await host.StopAsync();
        return sent && queued == 1
            ? "CONFIRMED: the Scheduled row survives the kill; the restarted retry pass publishes it, once"
            : "DEFECT: the committed message was not published after the restart";
    }

    // Premise workers_keep_no_volatile_state, retry pass: five rows wait for a retry; a host's
    // retry pass is killed on its third send. A restarted host must publish the rest.
    static async Task<string> KillMidRetryPass()
    {
        const string db = "bench_kill_pass", ex = "bench.kill.pass", topic = "bench.kill.pass.placed", q = "bench.kill.pass.q";
        await ResetDb(db);
        await DeclareQueue(ex, q, topic);

        // One process commits five messages in one transaction and is killed before the first
        // send: five rows wait as Scheduled. (Publishing while the broker is unreachable would
        // leave them Failed, but can block for minutes: see REPORT.md, commit-time blocking.)
        await RunChild(db, ex, topic, "1", "5");
        B.Out.WriteLine($"  five messages committed in one transaction, the process killed before the first send: [{string.Join(", ", await PublishedRows(db))}]");

        var (code, output) = await RunChild(db, ex, topic, "3", "0");
        B.Out.WriteLine($"  child exit {code}: {output.Trim()}");
        B.Out.WriteLine($"  after the kill: cap.published=[{string.Join(", ", await PublishedRows(db))}], queue={await Count(q)}");

        using var host = await StartCap(db, ex, new Recorder());
        var done = await WaitFor(TimeSpan.FromSeconds(40),
            async () => (await PublishedRows(db)).All(r => r.StartsWith("Succeeded")) && await Count(q) >= 5);
        var rows = await PublishedRows(db);
        await host.StopAsync();
        var ids = await Drain(q);
        var distinct = ids.Distinct().Count();
        B.Out.WriteLine($"  after a restart: cap.published=[{string.Join(", ", rows)}], delivered {ids.Count} copies of {distinct} messages");
        return done && distinct == 5
            ? $"CONFIRMED: all five published after the restart ({ids.Count - distinct} duplicate(s))"
            : "DEFECT: a message waiting in the retry pass was not published after the restart";
    }

    // Premise single_instance(outbox_cleanup), contradicted by the code (every host runs a
    // collector). Two hosts collect the same table at once: they must delete exactly what one
    // collector would, the expired Succeeded and Failed rows, and nothing else.
    static async Task<string> TwoCollectors()
    {
        const string db = "bench_collectors", ex = "bench.collectors";
        await ResetDb(db);
        using (var init = await StartCap(db, ex)) await init.StopAsync();
        // Retries 50 keeps the retry pass away from these rows (it takes Retries < 50 only).
        await Sql(db, """
            INSERT INTO cap.published ("Id","Version","Name","Content","Retries","Added","ExpiresAt","StatusName")
            SELECT g, 'v1', 'bench', '{}', 50, TIMESTAMP '2000-01-01',
              CASE WHEN g <= 6000 THEN TIMESTAMP '2000-01-02' WHEN g <= 7000 THEN NULL ELSE TIMESTAMP '2100-01-01' END,
              CASE WHEN g <= 4000 THEN 'Succeeded' WHEN g <= 6000 THEN 'Failed' WHEN g <= 7000 THEN 'Scheduled'
                   WHEN g <= 7500 THEN 'Succeeded' ELSE 'Failed' END
            FROM generate_series(1, 8000) g
            """);
        const string census = """
            SELECT label || '=' || n FROM (
              SELECT "StatusName" || CASE WHEN "ExpiresAt" IS NULL THEN ' no-expiry'
                                          WHEN "ExpiresAt" < TIMESTAMP '2050-01-01' THEN ' expired' ELSE ' live' END AS label,
                     count(*) AS n
              FROM cap.published GROUP BY 1) s ORDER BY 1
            """;
        B.Out.WriteLine($"  seeded: {string.Join(", ", await Rows(db, census))}");

        var (recA, recB) = (new Recorder(collector: true), new Recorder(collector: true));
        var hosts = await Task.WhenAll(StartCap(db, ex, recA), StartCap(db, ex, recB));
        var cleaned = await WaitFor(TimeSpan.FromSeconds(60),
            async () => await Scalar<long>(db, """SELECT count(*) FROM cap.published WHERE "ExpiresAt" < TIMESTAMP '2050-01-01'""") == 0);
        await Task.Delay(TimeSpan.FromSeconds(3));
        foreach (var h in hosts) { await h.StopAsync(); h.Dispose(); }

        var after = await Rows(db, census);
        var errors = recA.Problems.Concat(recB.Problems).ToList();
        B.Out.WriteLine($"  after two collectors: {string.Join(", ", after)}");
        B.Out.WriteLine($"  host A deleted {recA.Deleted}, host B deleted {recB.Deleted}; warnings and errors: {errors.Count}");
        foreach (var e in errors.Take(5)) B.Out.WriteLine($"    {e}");
        var expected = new[] { "Failed live=500", "Scheduled no-expiry=1000", "Succeeded live=500" };
        return cleaned && after.SequenceEqual(expected) && errors.Count == 0 && recA.Deleted + recB.Deleted == 6000
            ? $"CONFIRMED: two collectors deleted the 6000 expired rows between them ({recA.Deleted} + {recB.Deleted}) and nothing else"
            : "DEFECT: two collectors did not delete exactly the expired rows";
    }

    // Premise fair_progress, unsourced: one row the serializer cannot read sits among the rows
    // waiting for a retry. Does every other row still get its retry?
    static async Task<string> PoisonRow()
    {
        const string db = "bench_poison", ex = "bench.poison", topic = "bench.poison.placed", q = "bench.poison.q";
        await ResetDb(db);
        await DeclareQueue(ex, q, topic);
        var rec = new Recorder();
        using var host = await StartCap(db, ex, rec);

        // A real message, to copy a valid Content from.
        await PublishInTransaction(host, db, topic);
        await WaitFor(TimeSpan.FromSeconds(15), async () => await Count(q) == 1);
        var content = await Scalar<string>(db, """SELECT "Content" FROM cap.published LIMIT 1""");
        await Drain(q);

        const string insert = """
            INSERT INTO cap.published ("Id","Version","Name","Content","Retries","Added","ExpiresAt","StatusName")
            VALUES (@id, 'v1', @name, @content, 1, TIMESTAMP '2000-01-01', TIMESTAMP '2100-01-01', 'Failed')
            """;
        await Sql(db, insert, ("id", 9001L), ("name", topic), ("content", content));
        await Sql(db, insert, ("id", 9002L), ("name", topic), ("content", """{"Headers":{"cap-msg-id":"""));
        B.Out.WriteLine("  inserted row 9001 (Failed, valid content) and row 9002 (Failed, truncated content)");

        await Task.Delay(TimeSpan.FromSeconds(15));
        var blocked = await Count(q);
        var retries = await Scalar<int>(db, """SELECT "Retries" FROM cap.published WHERE "Id" = 9001""");
        var warnings = rec.Problems.Where(p => p.Contains("Get messages from storage failed")).ToList();
        B.Out.WriteLine($"  after 15 s (a retry pass every second): queue={blocked}, row 9001 retries={retries}, "
                          + $"'Get messages from storage failed' logged {warnings.Count} time(s)");
        if (warnings.Count > 0) B.Out.WriteLine($"    {warnings[0]}");

        await Sql(db, """DELETE FROM cap.published WHERE "Id" = 9002""");
        var unblocked = await WaitFor(TimeSpan.FromSeconds(15), async () => await Count(q) >= 1);
        B.Out.WriteLine($"  row 9002 deleted: queue={await Count(q)} within 15 s");
        await host.StopAsync();
        return blocked == 0 && unblocked
            ? "DEFECT REPRODUCED: one unreadable row stops every retry; the other row is published as soon as it is removed"
            : "CONFIRMED: the other row was retried despite the unreadable one";
    }

    // Premise fair_progress, a realistic way to get an unreadable row: a rollback across a
    // serializer change. Version 2 of an application replaces CAP's ISerializer (a documented
    // extension point, docs/content/user-guide/en/cap/serialization.md) with one that stores
    // the content compressed. During the rollback both versions run (a rolling deployment)
    // when the broker goes down: each leaves a message waiting for a retry. Version 2 then
    // stops; version 1, CAP's default JSON serializer, cannot read version 2's row.
    static async Task<string> SerializerRollback()
    {
        const string db = "bench_rollback", ex = "bench.rollback", topic = "bench.rollback.placed", q = "bench.rollback.q";
        await ResetDb(db);
        await DeclareQueue(ex, q, topic);
        var rec = new Recorder();
        var v2 = await StartCap(db, ex, new Recorder(), services: s => s.AddSingleton<DotNetCore.CAP.Serialization.ISerializer, CompressingSerializer>());
        var v1 = await StartCap(db, ex, rec);
        try
        {
            await BrokerDown();
            try
            {
                await PublishInTransaction(v2, db, topic);
                await PublishInTransaction(v1, db, topic);
                B.Out.WriteLine($"  versions 2 (compressing serializer) and 1 (CAP's JSON) running, broker down, one message each: cap.published=[{string.Join(", ", await PublishedRows(db))}]");
                await v2.StopAsync();
                v2.Dispose();
                B.Out.WriteLine("  version 2 stopped: the rollback is done");
            }
            finally
            {
                await BrokerUp();
            }
            await Task.Delay(TimeSpan.FromSeconds(15));
            var blocked = await Count(q);
            var rows = await PublishedRows(db);
            var warnings = rec.Problems.Where(p => p.Contains("Get messages from storage failed")).ToList();
            B.Out.WriteLine($"  broker back for 15 s, a retry pass every second: cap.published=[{string.Join(", ", rows)}], queue={blocked}, "
                            + $"'Get messages from storage failed' logged {warnings.Count} time(s)");
            if (warnings.Count > 0) B.Out.WriteLine($"    {warnings[^1]}");

            await Sql(db, """DELETE FROM cap.published WHERE "Content" NOT LIKE '{%'""");
            var unblocked = await WaitFor(TimeSpan.FromSeconds(15), async () => await Count(q) >= 1);
            B.Out.WriteLine($"  version 2's row deleted: queue={await Count(q)} within 15 s");
            return blocked == 0 && unblocked && warnings.Count > 0
                ? "DEFECT REPRODUCED: after the rollback, the one row version 1 cannot read stops the retry of version 1's own message"
                : "CONFIRMED: version 1's message was retried despite the unreadable row";
        }
        finally
        {
            await v1.StopAsync();
            v1.Dispose();
            await EnsureBrokerUp();
        }
    }

    // A custom ISerializer that stores the content gzip-compressed and base64-encoded; messages
    // on the wire stay CAP's JSON.
    sealed class CompressingSerializer(Microsoft.Extensions.Options.IOptions<CapOptions> options) : DotNetCore.CAP.Serialization.ISerializer
    {
        readonly DotNetCore.CAP.Serialization.JsonUtf8Serializer _json = new(options);

        public string Serialize(DotNetCore.CAP.Messages.Message message)
        {
            var bytes = System.Text.Encoding.UTF8.GetBytes(_json.Serialize(message));
            using var buffer = new MemoryStream();
            using (var gz = new System.IO.Compression.GZipStream(buffer, System.IO.Compression.CompressionLevel.Optimal)) gz.Write(bytes);
            return Convert.ToBase64String(buffer.ToArray());
        }

        public DotNetCore.CAP.Messages.Message? Deserialize(string content)
        {
            using var gz = new System.IO.Compression.GZipStream(new MemoryStream(Convert.FromBase64String(content)), System.IO.Compression.CompressionMode.Decompress);
            using var reader = new StreamReader(gz);
            return _json.Deserialize(reader.ReadToEnd());
        }

        public ValueTask<DotNetCore.CAP.Messages.TransportMessage> SerializeAsync(DotNetCore.CAP.Messages.Message message) => _json.SerializeAsync(message);
        public ValueTask<DotNetCore.CAP.Messages.Message> DeserializeAsync(DotNetCore.CAP.Messages.TransportMessage message, Type? valueType) => _json.DeserializeAsync(message, valueType);
        public object? Deserialize(object value, Type valueType) => _json.Deserialize(value, valueType);
        public bool IsJsonType(object jsonObject) => _json.IsJsonType(jsonObject);
    }

    // Counterexample LIV-01 (relay gives up): the broker is down when the message is committed.
    // FailedRetryCount is lowered from 50 to 3 so that the give-up comes in seconds: the three
    // immediate attempts use up the count, as the 50th attempt does with the default.
    static async Task<string> BrokerDownGivesUp()
    {
        const string db = "bench_gives_up", ex = "bench.gives.up", topic = "bench.gives.up.placed", q = "bench.gives.up.q";
        await ResetDb(db);
        await DeclareQueue(ex, q, topic);
        using var host = await StartCap(db, ex, new Recorder(), x => x.FailedRetryCount = 3);
        await BrokerDown();
        try
        {
            await PublishInTransaction(host, db, topic);
            B.Out.WriteLine($"  broker down, commit returned to the caller without an error; cap.published=[{string.Join(", ", await PublishedRows(db))}]");
        }
        finally
        {
            await BrokerUp();
        }
        await Task.Delay(TimeSpan.FromSeconds(15));
        var rows = await PublishedRows(db);
        var queued = await Count(q);
        B.Out.WriteLine($"  broker back for 15 s: cap.published=[{string.Join(", ", rows)}], queue={queued}");
        await host.StopAsync();
        return rows.Count == 1 && rows[0] == "Failed retries=3" && queued == 0
            ? "REPRODUCED, DOCUMENTED (messaging.md:155-159): the row stays Failed once its retries are used up and is never published"
            : "UNEXPECTED: the message was published after the broker came back";
    }

    // Counterexample LIV-01 (EXPIRE UNSENT): a Failed row expires at Added + FailedMessageExpiredAfter
    // whether or not its retries are used up. FailedMessageExpiredAfter is lowered from 15 days to 3 s.
    static async Task<string> FailedRowExpires()
    {
        const string db = "bench_expires", ex = "bench.expires", topic = "bench.expires.placed", q = "bench.expires.q";
        await ResetDb(db);
        await DeclareQueue(ex, q, topic);
        using var host = await StartCap(db, ex, new Recorder(), x => x.FailedMessageExpiredAfter = 3);
        var lastSeen = "";
        var watching = true;
        // Watch the row from the moment it is committed: the send attempts can take longer than
        // its 3 s lifetime.
        var watcher = Task.Run(async () =>
        {
            while (Volatile.Read(ref watching))
            {
                var r = await PublishedRows(db);
                if (r.Count > 0) lastSeen = r[0];
                await Task.Delay(50);
            }
        });
        bool gone;
        await BrokerDown();
        try
        {
            await PublishInTransaction(host, db, topic);
            gone = await WaitFor(TimeSpan.FromSeconds(30), async () => (await PublishedRows(db)).Count == 0);
            Volatile.Write(ref watching, false);
            await watcher;
        }
        finally
        {
            await BrokerUp();
        }
        B.Out.WriteLine($"  broker down: the row was last seen as '{lastSeen}', then {(gone ? "deleted by the collector" : "still there after 30 s")}");
        await Task.Delay(TimeSpan.FromSeconds(10));
        var queued = await Count(q);
        B.Out.WriteLine($"  broker back for 10 s: cap.published=[{string.Join(", ", await PublishedRows(db))}], queue={queued}");
        await host.StopAsync();
        return gone && queued == 0
            ? $"REPRODUCED, DOCUMENTED (FailedMessageExpiredAfter, configuration.md:192-196): the unsent row expired with retries left ({lastSeen}, limit 50) and the message is lost"
            : "CONFIRMED: the row was kept until it was published";
    }

    // Counterexample INV-03 (unconfirmed relay). The queue the topic routes to is durable, holds
    // at most one message (x-max-length 1) with x-overflow reject-publish, and is pre-filled: the
    // broker refuses every further message routed to it, and with publisher confirms it answers
    // with a basic.nack. (An unroutable message would not do: under confirms the broker acks it,
    // and returns it only when mandatory is set.) The raw control proves the nack; then CAP
    // under test (10.1.0) and CAP 8.3.2 publish, with PublishConfirms false and true.
    static async Task<string> BrokerNacks()
    {
        const string ex = "bench.nacks", topic = "bench.nacks.placed", q = "bench.nacks.q";
        async Task Prepare(string db)
        {
            await ResetDb(db);
            await DeclareQueue(ex, q, topic, new Dictionary<string, object?> { ["x-max-length"] = 1, ["x-overflow"] = "reject-publish" });
            await Fill(ex, topic);
        }

        await Prepare("bench_nacks_raw");
        string control;
        await using (var conn = await Rmq())
        await using (var ch = await conn.CreateChannelAsync(new CreateChannelOptions(
                         publisherConfirmationsEnabled: true, publisherConfirmationTrackingEnabled: true)))
        {
            try
            {
                await ch.BasicPublishAsync(ex, topic, false, new BasicProperties { DeliveryMode = DeliveryModes.Persistent }, "raw"u8.ToArray());
                control = "acked";
            }
            catch (RabbitMQ.Client.Exceptions.PublishException e)
            {
                control = e.IsReturn ? "returned" : "nacked";
            }
        }
        B.Out.WriteLine($"  control, RabbitMQ.Client with tracked confirms: the broker {control} the message; queue={await Count(q)}");

        var outcome = new Dictionary<string, string>();
        foreach (var confirms in new[] { false, true })
        {
            var db = confirms ? "bench_nacks_10_true" : "bench_nacks_10_false";
            await Prepare(db);
            using var host = await StartCap(db, ex, new Recorder(), rabbit: o => o.PublishConfirms = confirms);
            await PublishInTransaction(host, db, topic);
            await Task.Delay(TimeSpan.FromSeconds(5));
            var row = string.Join(", ", await PublishedRows(db));
            outcome[$"test/{confirms}"] = row;
            B.Out.WriteLine($"  CAP under test, PublishConfirms={confirms}: cap.published=[{row}], queue={await Count(q)}");
            await host.StopAsync();
        }

        var bench = new DirectoryInfo(AppContext.BaseDirectory);
        while (bench != null && !Directory.Exists(Path.Combine(bench.FullName, "cap-8.3.2"))) bench = bench.Parent;
        var old = Path.Combine(bench!.FullName, "cap-8.3.2", "bin", "Release", "net10.0", "Cap832.dll");
        foreach (var confirms in new[] { false, true })
        {
            var db = confirms ? "bench_nacks_8_true" : "bench_nacks_8_false";
            await Prepare(db);
            var (code, output) = await Run("dotnet", old, db, ex, topic, confirms.ToString());
            var row = output.Trim();
            outcome[$"8.3.2/{confirms}"] = row;
            B.Out.WriteLine($"  CAP 8.3.2, PublishConfirms={confirms}: cap.published=[{row}] (exit {code}), queue={await Count(q)}");
        }

        var ok = control == "nacked" && outcome["test/False"].StartsWith("Succeeded")
                 && outcome["test/True"].StartsWith("Succeeded") && outcome["8.3.2/True"].StartsWith("Failed");
        return ok
            ? "DEFECT REPRODUCED: with PublishConfirms true, the CAP under test marks a nacked message Succeeded; CAP 8.3.2 marks it Failed and retries it. "
              + "With PublishConfirms false (the default), no confirmation is requested and both versions mark it Succeeded"
            : "UNEXPECTED: see the lines above";
    }

    // ---- child process: killed on the n-th BeforePublish ------------------------------------

    public static async Task Child(string db, string exchange, string topic, int killAt, int messages)
    {
        var seen = 0;
        using var all = DiagnosticListener.AllListeners.Subscribe(new Observer<DiagnosticListener>(listener =>
        {
            if (listener.Name != CapDiagnosticListenerNames.DiagnosticListenerName) return;
            listener.Subscribe(new Observer<KeyValuePair<string, object?>>(e =>
            {
                if (e.Key != CapDiagnosticListenerNames.BeforePublish || Interlocked.Increment(ref seen) != killAt) return;
                B.Out.WriteLine($"child: killed on BeforePublish #{killAt}");
                B.Out.Flush();
                Process.GetCurrentProcess().Kill();
            }));
        }));
        using var host = await StartCap(db, exchange, new Recorder());
        if (messages > 0)
        {
            await PublishInTransaction(host, db, topic, messages);
            B.Out.WriteLine("child: commit returned");
        }
        await Task.Delay(TimeSpan.FromSeconds(30));
        B.Out.WriteLine("child: not killed within 30 s");
    }

    static async Task<(int Code, string Output)> RunChild(params string[] args)
    {
        var self = Environment.ProcessPath!;
        var psi = new ProcessStartInfo(self) { RedirectStandardOutput = true, RedirectStandardError = true };
        if (Path.GetFileNameWithoutExtension(self).Equals("dotnet", StringComparison.OrdinalIgnoreCase))
            psi.ArgumentList.Add(typeof(B).Assembly.Location);
        psi.ArgumentList.Add("child");
        foreach (var a in args) psi.ArgumentList.Add(a);
        using var p = Process.Start(psi)!;
        var stdout = p.StandardOutput.ReadToEndAsync();
        var stderr = p.StandardError.ReadToEndAsync();
        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(90));
        try { await p.WaitForExitAsync(cts.Token); }
        catch (OperationCanceledException) { p.Kill(true); }
        return (p.HasExited ? p.ExitCode : -999, (await stdout) + (await stderr));
    }

    static async Task<(int Code, string Output)> Run(string file, params string[] args)
    {
        var psi = new ProcessStartInfo(file) { RedirectStandardOutput = true, RedirectStandardError = true };
        foreach (var a in args) psi.ArgumentList.Add(a);
        using var p = Process.Start(psi)!;
        var stdout = p.StandardOutput.ReadToEndAsync();
        var stderr = p.StandardError.ReadToEndAsync();
        await p.WaitForExitAsync();
        var err = await stderr;
        return (p.ExitCode, (await stdout) + (p.ExitCode == 0 ? "" : err));
    }

    sealed class Observer<T>(Action<T> next) : IObserver<T>
    {
        public void OnNext(T value) => next(value);
        public void OnError(Exception error) { }
        public void OnCompleted() { }
    }

    // ---- CAP -------------------------------------------------------------------------------

    static async Task<IHost> StartCap(string db, string exchange, Recorder? rec = null,
        Action<CapOptions>? tweak = null, Action<RabbitMQOptions>? rabbit = null, Action<IServiceCollection>? services = null)
    {
        var builder = Host.CreateApplicationBuilder(Array.Empty<string>());
        services?.Invoke(builder.Services);
        builder.Logging.ClearProviders();
        builder.Logging.SetMinimumLevel(LogLevel.Debug);
        if (rec != null) builder.Logging.AddProvider(rec);
        builder.Services.AddCap(x =>
        {
            x.UsePostgreSql(Pg(db));
            x.UseRabbitMQ(o =>
            {
                o.HostName = "localhost";
                o.Port = RmqPort;
                o.ExchangeName = exchange;
                // With the broker stopped, a connection attempt otherwise waits for the client's
                // default timeouts, which makes the outage tests slow and their duration erratic.
                o.ConnectionFactoryOptions = f =>
                {
                    f.RequestedConnectionTimeout = TimeSpan.FromSeconds(3);
                    f.HandshakeContinuationTimeout = TimeSpan.FromSeconds(3); f.ContinuationTimeout = TimeSpan.FromSeconds(3);
                };
                rabbit?.Invoke(o);
            });
            x.FailedRetryInterval = 1;
            x.FallbackWindowLookbackSeconds = 2;
            x.CollectorCleaningInterval = 1;
            tweak?.Invoke(x);
        });
        var host = builder.Build();
        await host.StartAsync();
        await WaitFor(TimeSpan.FromSeconds(30), async () => await Scalar<bool>(db, "SELECT to_regclass('cap.published') IS NOT NULL"));
        return host;
    }

    static async Task PublishInTransaction(IHost host, string db, string topic, int messages = 1)
    {
        var publisher = host.Services.GetRequiredService<ICapPublisher>();
        var id = Guid.NewGuid().ToString("N");
        await using var conn = new NpgsqlConnection(Pg(db));
        await conn.OpenAsync();
        using var tx = await conn.BeginTransactionAsync(publisher, autoCommit: false);
        await using (var cmd = new NpgsqlCommand("INSERT INTO orders(id) VALUES (@id)", conn, (NpgsqlTransaction)tx.DbTransaction!))
        {
            cmd.Parameters.AddWithValue("id", id);
            await cmd.ExecuteNonQueryAsync();
        }
        for (var i = 0; i < messages; i++) await publisher.PublishAsync(topic, new { OrderId = id, Line = i });
        await tx.CommitAsync();
    }

    static Task<List<string>> PublishedRows(string db) =>
        Rows(db, """SELECT "StatusName" || ' retries=' || "Retries" FROM cap.published WHERE "Name" <> 'bench' ORDER BY "Id" """);

    // Warnings and errors, plus the collector's "deleted N" lines when asked.
    sealed class Recorder(bool collector = false) : ILoggerProvider
    {
        public readonly ConcurrentQueue<string> Problems = new();
        public bool Collector { get; } = collector;
        int _deleted;
        public int Deleted => _deleted;
        public ILogger CreateLogger(string category) => new Logger(this, category);
        public void Dispose() { }

        sealed class Logger(Recorder r, string category) : ILogger
        {
            public IDisposable? BeginScope<TState>(TState state) where TState : notnull => null;
            public bool IsEnabled(LogLevel level) => level >= LogLevel.Warning || (r.Collector && category.EndsWith("CollectorProcessor"));
            public void Log<TState>(LogLevel level, EventId id, TState state, Exception? e, Func<TState, Exception?, string> format)
            {
                if (!IsEnabled(level)) return;
                var text = format(state, e);
                if (level < LogLevel.Warning)
                {
                    var m = System.Text.RegularExpressions.Regex.Match(text, @"deleted (\d+) expired items from table '[^']*published[^']*'");
                    if (m.Success) Interlocked.Add(ref r._deleted, int.Parse(m.Groups[1].Value));
                    return;
                }
                // The bench's own shortened lookback window draws this warning on every start.
                if (text.Contains("FallbackWindowLookbackSeconds of")) return;
                r.Problems.Enqueue($"{level} {category.Split('.').Last()}: {text}{(e is null ? "" : $" [{e.GetType().Name}: {e.Message}]")}");
            }
        }
    }

    // ---- PostgreSQL ------------------------------------------------------------------------

    static string Pg(string db) => $"Host=localhost;Port={PgPort};Username=postgres;Password=bench;Database={db}";

    static async Task ResetDb(string db)
    {
        NpgsqlConnection.ClearAllPools();
        await using (var c = new NpgsqlConnection(Pg("postgres")))
        {
            await c.OpenAsync();
            await using (var drop = new NpgsqlCommand($"DROP DATABASE IF EXISTS {db} WITH (FORCE)", c)) await drop.ExecuteNonQueryAsync();
            await using (var create = new NpgsqlCommand($"CREATE DATABASE {db}", c)) await create.ExecuteNonQueryAsync();
        }
        await Sql(db, "CREATE TABLE orders(id text PRIMARY KEY)");
    }

    static async Task Sql(string db, string sql, params (string Name, object Value)[] ps)
    {
        await using var c = new NpgsqlConnection(Pg(db));
        await c.OpenAsync();
        await using var cmd = new NpgsqlCommand(sql, c);
        foreach (var (n, v) in ps) cmd.Parameters.AddWithValue(n, v);
        await cmd.ExecuteNonQueryAsync();
    }

    static async Task<T> Scalar<T>(string db, string sql)
    {
        await using var c = new NpgsqlConnection(Pg(db));
        await c.OpenAsync();
        await using var cmd = new NpgsqlCommand(sql, c);
        return (T)Convert.ChangeType((await cmd.ExecuteScalarAsync())!, typeof(T));
    }

    static async Task<List<string>> Rows(string db, string sql)
    {
        await using var c = new NpgsqlConnection(Pg(db));
        await c.OpenAsync();
        await using var cmd = new NpgsqlCommand(sql, c);
        await using var r = await cmd.ExecuteReaderAsync();
        var rows = new List<string>();
        while (await r.ReadAsync()) rows.Add(r.GetString(0));
        return rows;
    }

    // ---- RabbitMQ --------------------------------------------------------------------------

    static Task<IConnection> Rmq() => new ConnectionFactory
    {
        HostName = "localhost",
        Port = RmqPort,
        RequestedConnectionTimeout = TimeSpan.FromSeconds(3),
        HandshakeContinuationTimeout = TimeSpan.FromSeconds(3),
    }.CreateConnectionAsync();

    static async Task DeclareQueue(string exchange, string queue, string topic, IDictionary<string, object?>? arguments = null)
    {
        await using var conn = await Rmq();
        await using var ch = await conn.CreateChannelAsync();
        await ch.ExchangeDeclareAsync(exchange, ExchangeType.Topic, durable: true);
        await ch.QueueDeleteAsync(queue);
        await ch.QueueDeclareAsync(queue, durable: true, exclusive: false, autoDelete: false, arguments: arguments);
        await ch.QueueBindAsync(queue, exchange, topic);
    }

    static async Task Fill(string exchange, string topic)
    {
        await using var conn = await Rmq();
        await using var ch = await conn.CreateChannelAsync();
        await ch.BasicPublishAsync(exchange, topic, false, new BasicProperties { DeliveryMode = DeliveryModes.Persistent }, "filler"u8.ToArray());
        await Task.Delay(500);
    }

    static async Task<uint> Count(string queue)
    {
        await using var conn = await Rmq();
        await using var ch = await conn.CreateChannelAsync();
        return (await ch.QueueDeclarePassiveAsync(queue)).MessageCount;
    }

    static async Task<List<string>> Drain(string queue)
    {
        await using var conn = await Rmq();
        await using var ch = await conn.CreateChannelAsync();
        var ids = new List<string>();
        while (await ch.BasicGetAsync(queue, autoAck: true) is { } m) ids.Add(m.BasicProperties.MessageId ?? "?");
        return ids;
    }

    // ---- environment -----------------------------------------------------------------------

    static async Task Docker(params string[] args)
    {
        var psi = new ProcessStartInfo(Environment.GetEnvironmentVariable("DOCKER") ?? "docker")
            { RedirectStandardOutput = true, RedirectStandardError = true };
        foreach (var a in args) psi.ArgumentList.Add(a);
        using var p = Process.Start(psi)!;
        var stdout = p.StandardOutput.ReadToEndAsync();
        var stderr = p.StandardError.ReadToEndAsync();
        await p.WaitForExitAsync();
        await stdout;
        if (p.ExitCode != 0) throw new Exception($"docker {string.Join(' ', args)}: {await stderr}");
    }

    static void Trace(string what)
    {
        if (Environment.GetEnvironmentVariable("BENCH_TRACE") != null) Out.WriteLine($"    [{DateTime.Now:HH:mm:ss}] {what}");
    }

    static Task BrokerDown() => Docker("stop", RmqContainer);

    public static async Task EnsureBrokerUp()
    {
        if (!await RmqReady()) await BrokerUp();
    }

    static async Task BrokerUp()
    {
        Trace("docker start");
        await Docker("start", RmqContainer);
        Trace("docker started");
        if (!await WaitFor(TimeSpan.FromSeconds(90), RmqReady)) throw new Exception("RabbitMQ did not come back");
    }

    static async Task<bool> RmqReady()
    {
        try { await using var c = await Rmq(); return true; }
        catch (Exception e) { Trace($"RabbitMQ not ready: {e.GetType().Name}"); return false; }
    }

    static async Task<bool> PgReady()
    {
        try { await using var c = new NpgsqlConnection(Pg("postgres")); await c.OpenAsync(); return true; }
        catch { return false; }
    }

    public static async Task WaitReady()
    {
        if (!await WaitFor(TimeSpan.FromSeconds(60), PgReady)) throw new Exception("PostgreSQL is not reachable on localhost:55432");
        if (!await WaitFor(TimeSpan.FromSeconds(90), RmqReady)) throw new Exception("RabbitMQ is not reachable on localhost:55672");
    }

    static async Task<bool> WaitFor(TimeSpan max, Func<Task<bool>> condition)
    {
        var sw = Stopwatch.StartNew();
        while (sw.Elapsed < max)
        {
            if (await condition()) return true;
            await Task.Delay(250);
        }
        return await condition();
    }
}
