//! `keel mcp` end to end: the binary is started as an MCP client would start it, and
//! spoken to over stdin/stdout. Verdicts must match the CLI's on the same inputs.

use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const KEEL: &str = env!("CARGO_BIN_EXE_keel");
const EXAMPLE_PROBLEM: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/db-first.json");
const TIMEOUT: Duration = Duration::from_secs(120);

struct Server {
    child: Child,
    /// `None` once closed (the shutdown signal).
    stdin: Option<ChildStdin>,
    messages: Receiver<Value>,
    /// Messages received while waiting for another id.
    pending: HashMap<String, Value>,
    stderr: Arc<Mutex<String>>,
}

impl Server {
    fn start() -> Server {
        let mut child = Command::new(KEEL)
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("keel binary starts");
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let mut stderr_pipe = child.stderr.take().unwrap();
        let (tx, messages) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let line = line.expect("stdout is UTF-8");
                // Everything on stdout must be a JSON-RPC message.
                let v: Value = serde_json::from_str(&line)
                    .unwrap_or_else(|e| panic!("non-JSON line on stdout ({e}): {line}"));
                let batch = v.is_array();
                assert!(
                    batch || v["jsonrpc"] == "2.0",
                    "not a JSON-RPC message: {line}"
                );
                if tx.send(v).is_err() {
                    break;
                }
            }
        });
        let stderr = Arc::new(Mutex::new(String::new()));
        let sink = stderr.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = stderr_pipe.read(&mut buf) {
                if n == 0 {
                    break;
                }
                sink.lock()
                    .unwrap()
                    .push_str(&String::from_utf8_lossy(&buf[..n]));
            }
        });
        Server {
            child,
            stdin: Some(stdin),
            messages,
            pending: HashMap::new(),
            stderr,
        }
    }

    fn send(&mut self, msg: &Value) {
        self.send_raw(&msg.to_string());
    }

    fn send_raw(&mut self, line: &str) {
        let stdin = self.stdin.as_mut().expect("stdin is open");
        writeln!(stdin, "{line}").unwrap();
        stdin.flush().unwrap();
    }

    /// Waits for the message answering `id`.
    fn reply(&mut self, id: &Value, within: Duration) -> Value {
        let key = id.to_string();
        if let Some(v) = self.pending.remove(&key) {
            return v;
        }
        let deadline = Instant::now() + within;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.messages.recv_timeout(left) {
                Ok(v) if v["id"] == *id => return v,
                Ok(v) => {
                    self.pending.insert(v["id"].to_string(), v);
                }
                Err(RecvTimeoutError::Timeout) => panic!(
                    "no reply to {key} within {within:?}; stderr:\n{}",
                    self.stderr.lock().unwrap()
                ),
                Err(e) => panic!("server stopped: {e}"),
            }
        }
    }

    fn request(&mut self, id: i64, method: &str, params: Value) -> Value {
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        self.reply(&json!(id), TIMEOUT)
    }

    /// Legacy handshake, as Claude Code and most clients open a session.
    fn initialize(&mut self) -> Value {
        let r = self.request(
            0,
            "initialize",
            json!({"protocolVersion": "2025-11-25", "capabilities": {},
                   "clientInfo": {"name": "keel-tests", "version": "0"}}),
        );
        self.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        r
    }

    /// Calls a tool; returns `(isError, structuredContent or text)`.
    fn tool(&mut self, id: i64, name: &str, arguments: Value) -> (bool, Value) {
        let r = self.request(
            id,
            "tools/call",
            json!({"name": name, "arguments": arguments}),
        );
        let result = &r["result"];
        assert!(result.is_object(), "{name}: {r}");
        let is_error = result["isError"].as_bool().unwrap();
        let text = result["content"][0]["text"].as_str().unwrap();
        if is_error {
            assert!(result.get("structuredContent").is_none());
            return (true, json!(text));
        }
        // The text block is the same document as structuredContent.
        let parsed: Value = serde_json::from_str(text).expect("text block is JSON");
        assert_eq!(parsed, result["structuredContent"], "{name}");
        (false, result["structuredContent"].clone())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The CLI's JSON output for the same request.
fn cli_json(args: &[&str]) -> Value {
    let out = Command::new(KEEL).args(args).output().unwrap();
    assert!(
        out.status.code() != Some(1),
        "CLI input error: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("CLI prints JSON")
}

fn rejected(properties: &[Value]) -> Vec<String> {
    properties
        .iter()
        .filter(|p| p["verdict"] == "REJECTED")
        .map(|p| {
            p.get("property")
                .or(p.get("id"))
                .unwrap()
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect()
}

fn temp_file(name: &str, content: &Value) -> String {
    let path = std::env::temp_dir().join(format!("keel-mcp-{}-{name}", std::process::id()));
    std::fs::write(&path, content.to_string()).unwrap();
    path.to_string_lossy().into_owned()
}

/// The structured result carries every key its tool's outputSchema requires, with the
/// declared top-level type.
fn check_output_schema(tools: &[Value], name: &str, v: &Value) {
    let schema = &tools.iter().find(|t| t["name"] == name).unwrap()["outputSchema"];
    for key in schema["required"].as_array().into_iter().flatten() {
        let key = key.as_str().unwrap();
        let want = schema["properties"][key]["type"].as_str().unwrap();
        let x = &v[key];
        let ok = match want {
            "string" => x.is_string(),
            "array" => x.is_array(),
            "object" => x.is_object(),
            "boolean" => x.is_boolean(),
            _ => true,
        };
        assert!(ok, "{name}: '{key}' should be a {want}, found {x}");
    }
}

#[test]
fn handshake_list_and_verify_match_the_cli() {
    let mut s = Server::start();
    let init = s.initialize();
    assert_eq!(init["result"]["protocolVersion"], "2025-11-25");
    assert!(init["result"]["capabilities"]["tools"].is_object());
    assert_eq!(init["result"]["serverInfo"]["name"], "keel");

    assert_eq!(s.request(1, "ping", json!({}))["result"], json!({}));

    let list = s.request(2, "tools/list", json!({}));
    let tools = list["result"]["tools"].as_array().unwrap().clone();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "keel_verify",
            "keel_synthesize",
            "keel_repair",
            "keel_migrate",
            "keel_unknowns",
            "keel_ablate",
            "keel_catalog",
            "keel_compare",
            "keel_schema"
        ]
    );
    for t in &tools {
        assert_eq!(t["inputSchema"]["type"], "object");
        assert_eq!(t["annotations"]["readOnlyHint"], true);
    }

    // An inline copy of the catalog's outbox-no-dedup, on the example problem file.
    let protocol = json!({
        "id": "outbox-no-dedup",
        "authority": "database",
        "steps": [{"primitive": "db_commit", "check": true, "effect": true, "outbox": true, "history": false}],
        "workers": [{"worker": "outbox_relay"}, {"worker": "outbox_cleanup", "require_sent": true}],
        "dedup": "none"
    });
    let (err, v) = s.tool(
        3,
        "keel_verify",
        json!({"problem_file": EXAMPLE_PROBLEM, "protocol": protocol}),
    );
    assert!(!err, "{v}");
    check_output_schema(&tools, "keel_verify", &v);
    let cli = cli_json(&[
        "verify",
        "--problem",
        EXAMPLE_PROBLEM,
        "--protocol",
        "outbox-no-dedup",
        "--json",
    ]);
    let c = &cli[0];
    assert_eq!(v["verdict"], c["verdict"]);
    assert_eq!(v["verdict"], "REJECTED");
    assert_eq!(v["violated"][0]["property"], "INV-04");
    assert_eq!(
        rejected(v["properties"].as_array().unwrap()),
        rejected(c["properties"].as_array().unwrap())
    );
    assert_eq!(v["exploration"], c["exploration"]);
    let trace = &v["violated"][0]["counterexample"]["trace"];
    assert!(trace.as_array().unwrap().len() >= 2, "{trace}");
    assert!(v["summary"].as_str().unwrap().starts_with("REJECTED"));

    // The same design by catalog id, then the verified outbox, both as the CLI says.
    for (id, protocol_id) in [(4, "outbox-no-dedup"), (5, "outbox")] {
        let (_, v) = s.tool(
            id,
            "keel_verify",
            json!({"problem_file": EXAMPLE_PROBLEM, "protocol_id": protocol_id, "traces": false}),
        );
        let cli = cli_json(&[
            "verify",
            "--problem",
            EXAMPLE_PROBLEM,
            "--protocol",
            protocol_id,
            "--json",
        ]);
        assert_eq!(v["verdict"], cli[0]["verdict"], "{protocol_id}");
        assert!(
            v["violated"]
                .as_array()
                .unwrap()
                .iter()
                .all(|x| x.get("counterexample").is_none())
        );
    }
}

#[test]
fn unknown_capabilities_make_a_design_conditional() {
    let mut s = Server::start();
    s.initialize();
    let mut problem: Value =
        serde_json::from_str(&std::fs::read_to_string(EXAMPLE_PROBLEM).unwrap()).unwrap();
    problem["capabilities"]["atomic_deduplication"] = json!("unknown");
    let (err, v) = s.tool(
        1,
        "keel_verify",
        json!({"problem": problem, "protocol_id": "outbox"}),
    );
    assert!(!err, "{v}");
    assert_eq!(v["verdict"], "CONDITIONAL");
    assert_eq!(
        v["unknown_capabilities"][0]["capability"],
        "atomic_deduplication"
    );
    assert!(v["violated"].as_array().unwrap().is_empty());
    let file = temp_file("conditional.problem.json", &problem);
    let cli = cli_json(&[
        "verify",
        "--problem",
        &file,
        "--protocol",
        "outbox",
        "--json",
    ]);
    assert_eq!(v["verdict"], cli[0]["verdict"]);
    let _ = std::fs::remove_file(file);
}

#[test]
fn synthesis_returns_minimal_designs_or_relaxations() {
    let mut s = Server::start();
    s.initialize();
    let tools = s.request(1, "tools/list", json!({}))["result"]["tools"]
        .as_array()
        .unwrap()
        .clone();

    let (err, v) = s.tool(
        2,
        "keel_synthesize",
        json!({"scenario": "db-first", "max_steps": 1}),
    );
    assert!(!err, "{v}");
    check_output_schema(&tools, "keel_synthesize", &v);
    assert_eq!(v["outcome"], "solutions");
    assert!(
        v.get("pruning").is_none(),
        "pruning rules only with verbose"
    );
    let ids: Vec<&str> = v["minimal_verified"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["id"].as_str().unwrap())
        .collect();
    let cli = cli_json(&[
        "synthesize",
        "--scenario",
        "db-first",
        "--max-steps",
        "1",
        "--json",
    ]);
    let cli_ids: Vec<&str> = cli["minimal_verified"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["report"]["protocol"]["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, cli_ids);
    assert!(ids.contains(&"db:C.ceo|orelay|dedup"), "{ids:?}");
    assert_eq!(v["counts"], cli["counts"]);
    let groups: Vec<&str> = v["rejections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["property"].as_str().unwrap())
        .collect();
    assert!(groups.contains(&"INV-04"), "{groups:?}");

    // A synthesized design can be handed back to keel_verify. The scenario asserts its
    // hypotheses without citing a source, so the main verdict is CONDITIONAL on them.
    let design = v["minimal_verified"][0]["protocol"].clone();
    let (_, again) = s.tool(
        3,
        "keel_verify",
        json!({"scenario": "db-first", "protocol": design}),
    );
    assert_eq!(again["verdict"], "CONDITIONAL");
    assert!(again["violated"].as_array().unwrap().is_empty());
    assert!(!again["conditional"].as_array().unwrap().is_empty());

    let (_, verbose) = s.tool(
        4,
        "keel_synthesize",
        json!({"scenario": "db-first", "max_steps": 1, "verbose": true}),
    );
    assert!(!verbose["pruning"].as_array().unwrap().is_empty());

    // Contradictory requirements: no valid solution, with minimal relaxations.
    let (_, none) = s.tool(
        5,
        "keel_synthesize",
        json!({"scenario": "broker-only-db-first", "max_steps": 1}),
    );
    assert_eq!(none["outcome"], "no_valid_solution");
    let relax = none["relaxations"].as_array().unwrap();
    assert!(
        relax
            .iter()
            .any(|r| r["relax"] == json!(["drop INV-05 Database-first visibility"])),
        "{relax:?}"
    );
}

#[test]
fn repair_migrate_and_unknowns_match_the_cli() {
    let mut s = Server::start();
    s.initialize();
    let tools = s.request(1, "tools/list", json!({}))["result"]["tools"]
        .as_array()
        .unwrap()
        .clone();

    // Repair: the closest verified repair, as the CLI ranks it.
    let (err, v) = s.tool(
        2,
        "keel_repair",
        json!({"scenario": "db-first", "protocol_id": "outbox-unsafe-cleanup"}),
    );
    assert!(!err, "{v}");
    check_output_schema(&tools, "keel_repair", &v);
    let cli = cli_json(&[
        "repair",
        "--scenario",
        "db-first",
        "--protocol",
        "outbox-unsafe-cleanup",
        "--json",
    ]);
    assert_eq!(v["outcome"], cli["outcome"]);
    assert_eq!(v["current"]["verdict"], "REJECTED");
    let closest = &v["verified_repairs"][0];
    assert_eq!(
        closest["id"],
        cli["verified"][0]["report"]["protocol"]["id"]
    );
    assert_eq!(closest["distance"], cli["verified"][0]["distance"]);
    assert_eq!(closest["distance"], 1);
    assert!(
        v["summary"]
            .as_str()
            .unwrap()
            .contains("closest VERIFIED repair: 1 change(s)")
    );

    // Migration from outbox to CDC: expand, switch, contract, as the CLI orders it.
    let (err, v) = s.tool(
        3,
        "keel_migrate",
        json!({"scenario": "db-first", "protocol_id": "outbox", "target_id": "cdc-reconstruction"}),
    );
    assert!(!err, "{v}");
    check_output_schema(&tools, "keel_migrate", &v);
    let cli = cli_json(&[
        "migrate",
        "--scenario",
        "db-first",
        "--protocol",
        "outbox",
        "--to",
        "cdc-reconstruction",
        "--json",
    ]);
    let cli_order: Vec<Value> = cli["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["change"].clone())
        .collect();
    assert_eq!(v["order"], json!(cli_order));
    assert_eq!(v["order"], json!([4, 5, 1, 2, 3]));
    assert_eq!(v["outcome"], "safe_order");
    // A plan that removes the old relay first is rejected at that step.
    let (_, v) = s.tool(
        4,
        "keel_migrate",
        json!({"scenario": "db-first", "protocol_id": "outbox",
               "target_id": "cdc-reconstruction", "order": [2, 4, 1, 3, 5]}),
    );
    assert_eq!(v["outcome"], "given_order_rejected");
    assert_eq!(v["steps"][0]["breaks"], json!(["LIV-01", "LIV-03"]));
    assert_eq!(v["safe_order"], json!([4, 5, 1, 2, 3]));

    // Unknowns: the CLI's decision tree, with each question's fact named. Without dedup, a
    // lost ACK or a crash between a send and its record applies the effect twice.
    let (err, v) = s.tool(
        5,
        "keel_unknowns",
        json!({"scenario": "db-first", "protocol_id": "outbox-no-dedup",
               "unknowns": ["design.dedup", "failures.lost_acks", "failures.client_retries",
                            "failures.max_crashes"]}),
    );
    assert!(!err, "{v}");
    check_output_schema(&tools, "keel_unknowns", &v);
    let cli = cli_json(&[
        "unknowns",
        "--scenario",
        "db-first",
        "--protocol",
        "outbox-no-dedup",
        "--unknown",
        "design.dedup",
        "--unknown",
        "failures.lost_acks",
        "--unknown",
        "failures.client_retries",
        "--unknown",
        "failures.max_crashes",
        "--json",
    ]);
    assert_eq!(v["outcome"], cli["outcome"]);
    let root = cli["decision"]["question"].as_u64().unwrap() as usize;
    assert_eq!(v["decision"]["fact"], cli["questions"][root]["fact"]);
    assert_eq!(v["decision"]["fact"], "design.dedup");
    assert_eq!(
        v["decision"]["answers"]["no"]["answers"]["yes"]["reasons"],
        json!(["INV-04"])
    );
    assert_eq!(v["not_worth_asking"], json!(["failures.client_retries"]));
    assert!(v.get("combinations").is_none());

    // Ablation: the outbox with every hypothesis asserted needs consumer_dedup_kept for
    // INV-04, with the counterexample; nothing needs a pair withdrawn.
    let (err, v) = s.tool(
        51,
        "keel_ablate",
        json!({"scenario": "db-first", "protocol_id": "outbox"}),
    );
    assert!(!err, "{v}");
    check_output_schema(&tools, "keel_ablate", &v);
    let inv04 = v["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["property"] == "INV-04")
        .unwrap();
    let cell = inv04["cells"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["hypothesis"] == "consumer_dedup_kept")
        .unwrap();
    assert_eq!(cell["need"], "needed", "{cell}");
    assert!(cell["counterexample"].is_object(), "{cell}");
    assert_eq!(v["pairs_checked"], true);

    // Errors name what to correct, and the server keeps serving.
    let (err, e) = s.tool(
        6,
        "keel_unknowns",
        json!({"scenario": "db-first", "protocol_id": "outbox", "unknowns": ["failures.nope"]}),
    );
    assert!(
        err && e.as_str().unwrap().contains("unknown failure 'nope'"),
        "{e}"
    );
    let (err, e) = s.tool(
        7,
        "keel_migrate",
        json!({"scenario": "db-first", "protocol_id": "outbox", "target_id": "nope"}),
    );
    assert!(
        err && e.as_str().unwrap().contains("unknown target_id 'nope'"),
        "{e}"
    );
    let (err, e) = s.tool(
        8,
        "keel_migrate",
        json!({"scenario": "db-first", "protocol_id": "outbox", "target": {}, "target_id": "outbox"}),
    );
    assert!(
        err && e
            .as_str()
            .unwrap()
            .contains("give only one of target, target_file, target_id"),
        "{e}"
    );
}

#[test]
fn model_errors_are_tool_errors_and_the_server_keeps_serving() {
    let mut s = Server::start();
    s.initialize();

    // Not JSON at all: a JSON-RPC parse error with a null id.
    s.send_raw("{not json");
    let parse = s.reply(&Value::Null, TIMEOUT);
    assert_eq!(parse["error"]["code"], -32700);

    // Unknown primitive: isError with the faulty element named.
    let (err, msg) = s.tool(
        1,
        "keel_verify",
        json!({"scenario": "db-first", "protocol": {
            "authority": "database",
            "steps": [{"primitive": "dbcommit", "check": true}],
            "workers": [], "dedup": "atomic"}}),
    );
    assert!(err);
    let msg = msg.as_str().unwrap();
    assert!(
        msg.contains("steps[0]") && msg.contains("db_commit"),
        "{msg}"
    );

    // Invalid problem: a missing section, then an out-of-range value.
    let (err, msg) = s.tool(
        2,
        "keel_synthesize",
        json!({"problem": {"allowed_authorities": ["database"], "requirements": {
            "db_first_visibility": true, "at_most_once_effect": true, "eventual_publication": true,
            "eventual_materialization": true, "eventual_consumer_effect": true}}}),
    );
    assert!(err);
    assert!(msg.as_str().unwrap().contains("domain"), "{msg}");
    let (err, msg) = s.tool(
        3,
        "keel_synthesize",
        json!({"scenario": "db-first", "max_steps": 9}),
    );
    assert!(err && msg.as_str().unwrap().contains("max_steps"), "{msg}");

    // A protocol inline as a JSON string that does not parse, a missing file.
    let (err, _) = s.tool(
        4,
        "keel_verify",
        json!({"scenario": "db-first", "protocol": "{oops"}),
    );
    assert!(err);
    let (err, msg) = s.tool(
        5,
        "keel_verify",
        json!({"problem_file": "/no/such/problem.json", "protocol_id": "outbox"}),
    );
    assert!(
        err && msg.as_str().unwrap().contains("cannot read"),
        "{msg}"
    );

    // Unknown tool: a protocol error, as the specification requires.
    let r = s.request(
        6,
        "tools/call",
        json!({"name": "keel_nope", "arguments": {}}),
    );
    assert_eq!(r["error"]["code"], -32602);
    let r = s.request(7, "no/such/method", json!({}));
    assert_eq!(r["error"]["code"], -32601);

    // Still serving.
    let (err, v) = s.tool(
        8,
        "keel_verify",
        json!({"scenario": "db-first", "protocol_id": "outbox", "traces": false}),
    );
    assert!(!err);
    assert_eq!(v["verdict"], "CONDITIONAL");
}

#[test]
fn modern_clients_are_served_per_request() {
    let mut s = Server::start();
    let meta = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
        "io.modelcontextprotocol/clientInfo": {"name": "keel-tests", "version": "0"}
    });
    let d = s.request(1, "server/discover", json!({"_meta": meta}));
    assert_eq!(d["result"]["resultType"], "complete");
    assert!(
        d["result"]["supportedVersions"]
            .as_array()
            .unwrap()
            .contains(&json!("2026-07-28"))
    );
    assert!(d["result"]["ttlMs"].is_number());

    let r = s.request(
        2,
        "tools/call",
        json!({"_meta": meta, "name": "keel_verify",
               "arguments": {"scenario": "event-first", "protocol_id": "listen-to-yourself"}}),
    );
    assert_eq!(r["result"]["resultType"], "complete");
    assert_eq!(r["result"]["structuredContent"]["verdict"], "CONDITIONAL");
    assert_eq!(
        r["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "keel"
    );

    let mut old = meta.clone();
    old["io.modelcontextprotocol/protocolVersion"] = json!("1900-01-01");
    let r = s.request(3, "tools/list", json!({"_meta": old}));
    assert_eq!(r["error"]["code"], -32022);
    assert_eq!(r["error"]["data"]["requested"], "1900-01-01");
}

#[test]
fn a_cancelled_synthesis_stops_and_sends_nothing() {
    let mut s = Server::start();
    s.initialize();
    // The full db-first synthesis takes seconds; cancel it while it runs.
    s.send(
        &json!({"jsonrpc": "2.0", "id": "long", "method": "tools/call",
                   "params": {"name": "keel_synthesize", "arguments": {"scenario": "db-first"}}}),
    );
    std::thread::sleep(Duration::from_millis(300));
    let started = Instant::now();
    assert_eq!(s.request(1, "ping", json!({}))["result"], json!({}));
    assert!(started.elapsed() < Duration::from_secs(5), "ping blocked");
    s.send(
        &json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
                   "params": {"requestId": "long", "reason": "test"}}),
    );
    // The next call runs once the cancelled one has stopped.
    let (err, v) = s.tool(
        2,
        "keel_verify",
        json!({"scenario": "db-first", "protocol_id": "outbox", "traces": false}),
    );
    assert!(!err);
    assert_eq!(v["verdict"], "CONDITIONAL");
    match s.messages.recv_timeout(Duration::from_millis(500)) {
        Ok(m) => panic!("unexpected message after cancellation: {m}"),
        Err(RecvTimeoutError::Timeout) => {}
        Err(e) => panic!("{e}"),
    }
    assert!(!s.pending.contains_key("\"long\""));
    assert!(s.stderr.lock().unwrap().contains("cancelled"));
}

#[test]
fn catalog_schema_compare_and_resources() {
    let mut s = Server::start();
    s.initialize();
    let tools = s.request(1, "tools/list", json!({}))["result"]["tools"]
        .as_array()
        .unwrap()
        .clone();

    let (_, cat) = s.tool(2, "keel_catalog", json!({}));
    check_output_schema(&tools, "keel_catalog", &cat);
    let outbox = cat["protocols"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "outbox")
        .unwrap();
    assert_eq!(outbox["recognized"], "Transactional Outbox");
    assert_eq!(outbox["protocol"]["dedup"], "atomic");
    assert!(!cat["scenarios"].as_array().unwrap().is_empty());

    let (_, schema) = s.tool(3, "keel_schema", json!({}));
    for part in [
        "problem",
        "protocol",
        "evidence",
        "properties",
        "verdicts",
        "candidate_ids",
        "workload",
    ] {
        assert!(schema[part].is_object(), "{part}");
    }
    // The schema's example problem and protocol verify as given. The example's capabilities
    // are unknown and it cites no source, as a model of a running system starts: the
    // outbox is CONDITIONAL on its capabilities and hypotheses, and in the worst case
    // (information) it is rejected by a replayed commit.
    let (err, v) = s.tool(
        4,
        "keel_verify",
        json!({"problem": schema["problem"]["example"], "protocol": schema["protocol"]["example"]}),
    );
    assert!(!err, "{v}");
    assert_eq!(v["verdict"], "CONDITIONAL");
    assert_eq!(v["worst_case"]["verdict"], "REJECTED");
    assert!(
        !v["unknown_capabilities"].as_array().unwrap().is_empty(),
        "{v}"
    );

    let mut problem: Value =
        serde_json::from_str(&std::fs::read_to_string(EXAMPLE_PROBLEM).unwrap()).unwrap();
    problem["limits"]["max_steps"] = json!(1);
    let (err, cmp) = s.tool(
        5,
        "keel_compare",
        json!({"problem": problem, "workload": "order-confirmation",
               "weights": {"acceptance_rate": 2, "cost": 1}}),
    );
    assert!(!err, "{cmp}");
    check_output_schema(&tools, "keel_compare", &cmp);
    assert_eq!(cmp["synthesis_outcome"], "solutions");
    assert!(!cmp["pareto"]["frontier"].as_array().unwrap().is_empty());
    assert!(cmp["ranking"].is_object());
    assert!(cmp["designs"][0]["metrics"]["acceptance_rate"].is_object());

    let list = s.request(6, "resources/list", json!({}));
    let uris: Vec<&str> = list["result"]["resources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["uri"].as_str().unwrap())
        .collect();
    assert!(uris.contains(&"keel://examples/db-first.json"));
    assert!(uris.contains(&"keel://catalog/outbox"));
    let read = s.request(
        7,
        "resources/read",
        json!({"uri": "keel://examples/db-first.json"}),
    );
    let text = read["result"]["contents"][0]["text"].as_str().unwrap();
    assert_eq!(text, std::fs::read_to_string(EXAMPLE_PROBLEM).unwrap());
    let missing = s.request(8, "resources/read", json!({"uri": "keel://nope"}));
    assert_eq!(missing["error"]["code"], -32002);
}

#[test]
fn evidence_is_reported_and_checked() {
    let mut s = Server::start();
    s.initialize();
    let (_, schema) = s.tool(1, "keel_schema", json!({"part": "evidence"}));
    let mut design = schema_example(&mut s);
    design["evidence"] = schema["evidence"]["example"].clone();
    let (err, v) = s.tool(
        2,
        "keel_verify",
        json!({"scenario": "db-first", "protocol": design}),
    );
    assert!(!err, "{v}");
    assert_eq!(v["verdict"], "CONDITIONAL");
    let e = &v["evidence"];
    assert_eq!(e["supported"][0]["fact"], "design.steps[0]");
    assert_eq!(e["supported"][0]["evidence"][0]["line"], 42);
    assert_eq!(e["supported"][1]["fact"], "design.workers[0]");
    let unsupported: Vec<&str> = e["unsupported"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["fact"].as_str().unwrap())
        .collect();
    assert_eq!(
        unsupported,
        [
            "design.authority",
            "design.workers[1]",
            "design.dedup",
            "design.acks_failures"
        ]
    );
    let summary = v["summary"].as_str().unwrap();
    assert!(
        summary.ends_with("Evidence: 2 fact(s) cited, 4 claim(s) without evidence"),
        "{summary}"
    );

    // A fact of the problem cited in the design, an item with an unknown field.
    design["evidence"] = json!({"capability.atomic_deduplication": [{"source": "a.rs"}]});
    let (err, v) = s.tool(
        3,
        "keel_verify",
        json!({"scenario": "db-first", "protocol": design}),
    );
    assert!(err);
    assert!(
        v.as_str()
            .unwrap()
            .contains("is a fact of the problem; cite it in the problem"),
        "{v}"
    );
    design["evidence"] = json!({"design.dedup": [{"file": "a.rs"}]});
    let (err, v) = s.tool(
        4,
        "keel_verify",
        json!({"scenario": "db-first", "protocol": design}),
    );
    assert!(err);
    assert!(
        v.as_str()
            .unwrap()
            .contains("evidence: unknown field `file`"),
        "{v}"
    );

    // Without evidence, reports carry none.
    design.as_object_mut().unwrap().remove("evidence");
    let (_, v) = s.tool(
        5,
        "keel_verify",
        json!({"scenario": "db-first", "protocol": design}),
    );
    assert!(v["evidence"].is_null(), "{v}");
}

/// The outbox example of `keel_schema part=protocol`.
fn schema_example(s: &mut Server) -> Value {
    let (_, schema) = s.tool(90, "keel_schema", json!({"part": "protocol"}));
    schema["protocol"]["example"].clone()
}

#[test]
fn closing_stdin_stops_the_server() {
    let mut s = Server::start();
    s.initialize();
    s.stdin = None;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = s.child.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        assert!(Instant::now() < deadline, "server still running after EOF");
        std::thread::sleep(Duration::from_millis(50));
    }
}
