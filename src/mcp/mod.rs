//! Model Context Protocol server on stdio (`keel mcp`).
//!
//! JSON-RPC 2.0, one message per line, written with `serde_json` only. Nothing but
//! JSON-RPC messages is written to stdout; diagnostics go to stderr.
//!
//! The server is dual-era:
//! - a request whose `_meta` carries `io.modelcontextprotocol/protocolVersion` is served
//!   statelessly under that revision (2026-07-28: no handshake, `server/discover`);
//! - otherwise the legacy handshake applies (`initialize`, then
//!   `notifications/initialized`), negotiated against 2025-11-25 and earlier.
//!
//! Tool calls run on their own thread, one at a time (each verification already uses
//! every core), so `ping` and `notifications/cancelled` are handled while a synthesis
//! runs. A cancelled call stops at the next candidate and sends no response.

mod schema;
mod tools;

use crate::catalog;
use crate::control::Control;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

/// Revisions that carry the protocol version on every request, newest first.
pub const MODERN_VERSIONS: [&str; 1] = ["2026-07-28"];
/// Revisions negotiated with the `initialize` handshake, newest first.
pub const LEGACY_VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

const META_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const META_CLIENT_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
const META_SERVER_INFO: &str = "io.modelcontextprotocol/serverInfo";

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
/// `UnsupportedProtocolVersionError` (2026-07-28).
const UNSUPPORTED_VERSION: i64 = -32022;
/// Resource not found up to 2025-11-25; 2026-07-28 uses -32602.
const LEGACY_RESOURCE_NOT_FOUND: i64 = -32002;

/// How long clients may cache lists and resources: they only change with the binary.
const CACHE_TTL_MS: u64 = 3_600_000;

const INSTRUCTIONS: &str = "Keel validates architecture choices by model checking: it is not a bug finder. \
Describe the problem (requirements, infrastructure capabilities yes/no/unknown, failures) and a design \
(request-path steps, background workers, consumer dedup), and Keel explores every interleaving of a finite \
model. Start with keel_schema to learn the JSON shapes, keel_catalog for reference designs. keel_verify checks \
one design; its verdict comes from a hypothesis ablation: VERIFIED when every hypothesis a property may need has a \
source (problem evidence assumes.<name>), CONDITIONAL on hypotheses without one or on unknown capabilities, \
REJECTED with a counterexample trace (also when it needs a hypothesis the problem's contradicted_by cites), UNKNOWN \
for a mechanism declared outside_model, or INCONCLUSIVE; the worst case, every hypothesis withdrawn, comes as \
information. Every exclusion is a hypothesis, including single_instance(<component>) for any component. keel_synthesize derives the minimal designs from the problem alone, or the minimal relaxations \
when none exists. For a design that already runs: keel_repair finds the smallest changes that make it admissible, \
keel_migrate orders those changes so that no intermediate deployment breaks what held before, and keel_unknowns \
tells which unknown facts decide its verdict (the questions worth asking, and those that are not); keel_ablate \
tells which hypotheses each property really needs, with the counterexample each one excludes. keel_compare \
simulates the verified designs under a workload. Verdicts hold for the finite model only, under the assumptions \
each result lists.";

#[derive(Debug)]
pub(crate) struct RpcError {
    code: i64,
    message: String,
    data: Option<Value>,
}

impl RpcError {
    fn new(code: i64, message: impl Into<String>) -> Self {
        RpcError {
            code,
            message: message.into(),
            data: None,
        }
    }
    fn with_data(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }
    pub(crate) fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(INVALID_PARAMS, message)
    }
}

/// The revision family a request is served under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Era {
    /// Per-request `_meta`; results carry `resultType`.
    Modern,
    /// `initialize` handshake semantics (or no version information at all).
    Legacy,
}

struct Shared {
    out: Mutex<Box<dyn Write + Send>>,
    /// Controls of tool calls in progress, by JSON-encoded request id.
    inflight: Mutex<HashMap<String, Control>>,
    /// Held while a tool runs: calls are executed one at a time.
    exec: Mutex<()>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Shared {
    fn send(&self, msg: &Value) {
        let mut line = serde_json::to_string(msg).expect("JSON values serialize");
        line.push('\n');
        let mut out = lock(&self.out);
        if let Err(e) = out.write_all(line.as_bytes()).and_then(|_| out.flush()) {
            eprintln!("keel mcp: cannot write to stdout: {e}");
        }
    }
}

/// Serves MCP on the process's stdin and stdout until stdin is closed.
pub fn serve_stdio() -> std::process::ExitCode {
    let stdin = std::io::stdin();
    serve(stdin.lock(), Box::new(std::io::stdout()));
    std::process::ExitCode::SUCCESS
}

/// Serves MCP on `input` / `output` until `input` reaches end of file. Calls still in
/// progress at that point are cancelled: closing the input is the shutdown signal.
pub fn serve(mut input: impl BufRead, output: Box<dyn Write + Send>) {
    let shared = Arc::new(Shared {
        out: Mutex::new(output),
        inflight: Mutex::new(HashMap::new()),
        exec: Mutex::new(()),
    });
    let mut versions: Vec<&str> = MODERN_VERSIONS.to_vec();
    versions.extend(LEGACY_VERSIONS);
    eprintln!(
        "keel mcp: {} ready on stdio (protocol versions {})",
        crate::ENGINE_VERSION,
        versions.join(", ")
    );
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match input.read_until(b'\n', &mut buf) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) => {
                eprintln!("keel mcp: cannot read stdin: {e}");
                break;
            }
        }
        let line = match std::str::from_utf8(&buf) {
            Ok(s) => s.trim(),
            Err(e) => {
                shared.send(&error_response(
                    &Value::Null,
                    RpcError::new(PARSE_ERROR, format!("message is not UTF-8: {e}")),
                ));
                continue;
            }
        };
        if line.is_empty() {
            continue;
        }
        match serde_json::from_str::<Value>(line) {
            Err(e) => shared.send(&error_response(
                &Value::Null,
                RpcError::new(PARSE_ERROR, format!("invalid JSON: {e}")),
            )),
            Ok(Value::Array(batch)) => {
                // JSON-RPC batches (2025-03-26 only): answered together, synchronously.
                if batch.is_empty() {
                    shared.send(&error_response(
                        &Value::Null,
                        RpcError::new(INVALID_REQUEST, "empty batch"),
                    ));
                    continue;
                }
                let replies: Vec<Value> = batch
                    .into_iter()
                    .filter_map(|m| handle_sync(&shared, m))
                    .collect();
                if !replies.is_empty() {
                    shared.send(&Value::Array(replies));
                }
            }
            Ok(msg) => dispatch(&shared, msg),
        }
    }
    for ctl in lock(&shared.inflight).values() {
        ctl.cancel();
    }
    eprintln!("keel mcp: stdin closed, exiting");
}

/// A request or notification, checked against JSON-RPC 2.0 and MCP framing rules.
enum Incoming {
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
    /// A response from the client: Keel never sends requests, so it is ignored.
    Response,
}

fn classify(msg: Value) -> Result<Incoming, (Value, RpcError)> {
    let Value::Object(mut obj) = msg else {
        return Err((
            Value::Null,
            RpcError::new(INVALID_REQUEST, "a message must be a JSON object"),
        ));
    };
    let id = obj.remove("id");
    let id_ok = matches!(id, Some(Value::String(_)) | Some(Value::Number(_)));
    let reply_id = if id_ok {
        id.clone().unwrap()
    } else {
        Value::Null
    };
    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Err((
            reply_id,
            RpcError::new(INVALID_REQUEST, "\"jsonrpc\" must be \"2.0\""),
        ));
    }
    let Some(method) = obj.get("method").and_then(Value::as_str).map(String::from) else {
        if obj.contains_key("result") || obj.contains_key("error") {
            return Ok(Incoming::Response);
        }
        return Err((
            reply_id,
            RpcError::new(INVALID_REQUEST, "\"method\" must be a string"),
        ));
    };
    let params = obj.remove("params").unwrap_or_else(|| json!({}));
    match id {
        None => Ok(Incoming::Notification { method, params }),
        Some(_) if !id_ok => Err((
            Value::Null,
            RpcError::new(
                INVALID_REQUEST,
                "\"id\" must be a string or a number (not null)",
            ),
        )),
        Some(id) => {
            if !params.is_object() {
                return Err((id, RpcError::invalid_params("\"params\" must be an object")));
            }
            Ok(Incoming::Request { id, method, params })
        }
    }
}

fn dispatch(shared: &Arc<Shared>, msg: Value) {
    match classify(msg) {
        Err((id, e)) => shared.send(&error_response(&id, e)),
        Ok(Incoming::Response) => {}
        Ok(Incoming::Notification { method, params }) => notification(shared, &method, &params),
        Ok(Incoming::Request { id, method, params }) if method == "tools/call" => {
            spawn_tool_call(shared, id, params)
        }
        Ok(Incoming::Request { id, method, params }) => {
            let reply = match request(&method, &params, &Control::default()) {
                Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
                Err(e) => error_response(&id, e),
            };
            shared.send(&reply);
        }
    }
}

/// Handles one message of a batch to completion and returns its reply, if any.
fn handle_sync(shared: &Arc<Shared>, msg: Value) -> Option<Value> {
    match classify(msg) {
        Err((id, e)) => Some(error_response(&id, e)),
        Ok(Incoming::Response) => None,
        Ok(Incoming::Notification { method, params }) => {
            notification(shared, &method, &params);
            None
        }
        Ok(Incoming::Request { id, method, params }) => {
            let _turn = (method == "tools/call").then(|| lock(&shared.exec));
            Some(match request(&method, &params, &Control::default()) {
                Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
                Err(e) => error_response(&id, e),
            })
        }
    }
}

fn notification(shared: &Shared, method: &str, params: &Value) {
    if method == "notifications/cancelled" {
        // Unknown or finished ids are ignored, as the specification requires.
        if let Some(id) = params.get("requestId")
            && let Some(ctl) = lock(&shared.inflight).get(&id.to_string())
        {
            eprintln!("keel mcp: request {id} cancelled");
            ctl.cancel();
        }
    }
    // notifications/initialized and anything else need no action.
}

fn spawn_tool_call(shared: &Arc<Shared>, id: Value, params: Value) {
    let key = id.to_string();
    let ctl = Control::default();
    {
        let mut inflight = lock(&shared.inflight);
        if inflight.contains_key(&key) {
            drop(inflight);
            shared.send(&error_response(
                &id,
                RpcError::new(
                    INVALID_REQUEST,
                    format!("request id {key} is already in progress"),
                ),
            ));
            return;
        }
        inflight.insert(key.clone(), ctl.clone());
    }
    let shared = Arc::clone(shared);
    std::thread::spawn(move || {
        let outcome = {
            let _turn = lock(&shared.exec);
            (!ctl.cancelled()).then(|| request("tools/call", &params, &ctl))
        };
        lock(&shared.inflight).remove(&key);
        match outcome {
            // A cancelled request gets no response.
            None => {}
            Some(_) if ctl.cancelled() => {}
            Some(Ok(result)) => shared.send(&json!({"jsonrpc": "2.0", "id": id, "result": result})),
            Some(Err(e)) => shared.send(&error_response(&id, e)),
        }
    });
}

fn error_response(id: &Value, e: RpcError) -> Value {
    let mut error = json!({"code": e.code, "message": e.message});
    if let Some(data) = e.data {
        error["data"] = data;
    }
    json!({"jsonrpc": "2.0", "id": id, "error": error})
}

/// Reads the revision a request asks for from its `_meta`.
fn era_of(params: &Value) -> Result<Era, RpcError> {
    let meta = params.get("_meta");
    let Some(version) = meta.and_then(|m| m.get(META_VERSION)) else {
        return Ok(Era::Legacy);
    };
    let Some(version) = version.as_str() else {
        return Err(RpcError::invalid_params(format!(
            "_meta[\"{META_VERSION}\"] must be a string"
        )));
    };
    if MODERN_VERSIONS.contains(&version) {
        if !meta
            .and_then(|m| m.get(META_CLIENT_CAPABILITIES))
            .is_some_and(Value::is_object)
        {
            return Err(RpcError::invalid_params(format!(
                "missing required _meta[\"{META_CLIENT_CAPABILITIES}\"]"
            )));
        }
        Ok(Era::Modern)
    } else if LEGACY_VERSIONS.contains(&version) {
        Ok(Era::Legacy)
    } else {
        Err(unsupported_version(version))
    }
}

fn all_versions() -> Vec<&'static str> {
    MODERN_VERSIONS
        .iter()
        .chain(LEGACY_VERSIONS.iter())
        .copied()
        .collect()
}

fn unsupported_version(requested: &str) -> RpcError {
    RpcError::new(UNSUPPORTED_VERSION, "Unsupported protocol version")
        .with_data(json!({"supported": all_versions(), "requested": requested}))
}

fn server_info() -> Value {
    json!({"name": "keel", "title": "Keel", "version": env!("CARGO_PKG_VERSION")})
}

fn capabilities() -> Value {
    json!({"tools": {}, "resources": {}})
}

/// Handles one request and returns its `result`.
fn request(method: &str, params: &Value, ctl: &Control) -> Result<Value, RpcError> {
    if method == "initialize" {
        return initialize(params);
    }
    let era = era_of(params)?;
    let (mut result, cacheable) = match method {
        "ping" => (json!({}), false),
        "server/discover" => (
            json!({
                "supportedVersions": all_versions(),
                "capabilities": capabilities(),
                "instructions": INSTRUCTIONS,
            }),
            true,
        ),
        "tools/list" => (json!({"tools": tools::definitions()}), true),
        "tools/call" => (call_tool(params, ctl)?, false),
        "resources/list" => (json!({"resources": resource_list()}), true),
        "resources/templates/list" => (json!({"resourceTemplates": []}), true),
        "resources/read" => (read_resource(params, era)?, true),
        _ => {
            return Err(RpcError::new(
                METHOD_NOT_FOUND,
                format!("method not found: {method}"),
            ));
        }
    };
    if era == Era::Modern {
        let obj = result.as_object_mut().expect("results are objects");
        obj.insert("resultType".into(), json!("complete"));
        if cacheable {
            obj.insert("ttlMs".into(), json!(CACHE_TTL_MS));
            obj.insert("cacheScope".into(), json!("public"));
        }
        obj.insert("_meta".into(), json!({ META_SERVER_INFO: server_info() }));
    }
    Ok(result)
}

/// Legacy handshake: echo the client's version when it is a handshake revision Keel
/// supports, otherwise offer the newest one (the client decides whether to continue).
fn initialize(params: &Value) -> Result<Value, RpcError> {
    let Some(requested) = params.get("protocolVersion").and_then(Value::as_str) else {
        return Err(RpcError::invalid_params(
            "initialize needs params.protocolVersion (a string)",
        ));
    };
    let version = if LEGACY_VERSIONS.contains(&requested) {
        requested
    } else {
        LEGACY_VERSIONS[0]
    };
    let client = params
        .pointer("/clientInfo/name")
        .and_then(Value::as_str)
        .unwrap_or("unknown client");
    eprintln!("keel mcp: initialize from {client}: requested {requested}, using {version}");
    Ok(json!({
        "protocolVersion": version,
        "capabilities": capabilities(),
        "serverInfo": server_info(),
        "instructions": INSTRUCTIONS,
    }))
}

fn call_tool(params: &Value, ctl: &Control) -> Result<Value, RpcError> {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return Err(RpcError::invalid_params(
            "tools/call needs params.name (a string)",
        ));
    };
    let empty = Map::new();
    let args = match params.get("arguments") {
        None | Some(Value::Null) => &empty,
        Some(Value::Object(m)) => m,
        Some(_) => {
            return Err(RpcError::invalid_params(
                "tools/call params.arguments must be an object",
            ));
        }
    };
    let started = Instant::now();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        tools::call(name, args, ctl)
    }));
    let elapsed = started.elapsed().as_millis();
    let result = match outcome {
        Ok(Ok(Ok(structured))) => {
            eprintln!("keel mcp: {name} ok ({elapsed} ms)");
            let text = ordered_text(&structured);
            json!({
                "content": [{"type": "text", "text": text}],
                "structuredContent": structured,
                "isError": false,
            })
        }
        Ok(Ok(Err(message))) => {
            eprintln!("keel mcp: {name} returned an error ({elapsed} ms): {message}");
            json!({"content": [{"type": "text", "text": message}], "isError": true})
        }
        Ok(Err(e)) => return Err(e),
        Err(panic) => {
            let what = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default();
            eprintln!("keel mcp: {name} panicked: {what}");
            json!({
                "content": [{"type": "text", "text": format!("internal error in {name}: {what}")}],
                "isError": true,
            })
        }
    };
    Ok(result)
}

/// Top-level keys that open a tool's text block, in this order; `TRAILING_KEYS` close it.
const LEADING_KEYS: [&str; 39] = [
    "summary",
    "verdict",
    "outcome",
    "synthesis_outcome",
    "problem",
    "workload",
    "candidate",
    "current",
    "design",
    "start",
    "target",
    "target_source",
    "decision",
    "decisive",
    "not_worth_asking",
    "questions",
    "verified_repairs",
    "conditional_repairs",
    "order",
    "safe_order",
    "regressions",
    "changes",
    "steps",
    "unsafe_first",
    "violated",
    "unknown_capabilities",
    "unavailable_capabilities",
    "inconclusive",
    "reasons",
    "minimal_verified",
    "minimal_conditional",
    "relaxations",
    "relaxations_bounded",
    "rejections",
    "counts",
    "designs",
    "pareto",
    "ranking",
    "skipped",
];
const TRAILING_KEYS: [&str; 2] = ["assumptions", "engine_version"];

/// The JSON text of a tool result, with the verdict and summary first. `serde_json`
/// sorts object keys; a reader of the text block should not have to reach the end of it
/// for the conclusion. Same document as `structuredContent`, only the key order differs.
fn ordered_text(v: &Value) -> String {
    let Value::Object(m) = v else {
        return v.to_string();
    };
    let rank = |k: &str| {
        if let Some(i) = LEADING_KEYS.iter().position(|x| *x == k) {
            (0, i)
        } else if let Some(i) = TRAILING_KEYS.iter().position(|x| *x == k) {
            (2, i)
        } else {
            (1, 0)
        }
    };
    let mut keys: Vec<&String> = m.keys().collect();
    keys.sort_by_key(|k| (rank(k), *k));
    let fields: Vec<String> = keys
        .iter()
        .map(|k| format!("{}:{}", Value::String((*k).clone()), m[*k]))
        .collect();
    format!("{{{}}}", fields.join(","))
}

// ---------------------------------------------------------------------------- resources

struct Resource {
    uri: String,
    name: String,
    title: String,
    description: String,
    text: String,
}

const EXAMPLE_PROBLEM: &str = include_str!("../../examples/db-first.json");
const EXAMPLE_WORKLOAD: &str = include_str!("../../examples/order-confirmation.workload.json");

fn resources() -> Vec<Resource> {
    let mut v = vec![
        Resource {
            uri: "keel://examples/db-first.json".into(),
            name: "db-first.json".into(),
            title: "Example problem: order confirmation, database-first".into(),
            description: "examples/db-first.json: a keel.problem/0.1 document".into(),
            text: EXAMPLE_PROBLEM.into(),
        },
        Resource {
            uri: "keel://examples/order-confirmation.workload.json".into(),
            name: "order-confirmation.workload.json".into(),
            title: "Example workload: order confirmation".into(),
            description: "examples/order-confirmation.workload.json: a keel.workload/0.1 document for keel_compare".into(),
            text: EXAMPLE_WORKLOAD.into(),
        },
    ];
    for name in catalog::SCENARIOS {
        let p = catalog::scenario(name).expect("listed scenarios exist");
        v.push(Resource {
            uri: format!("keel://scenarios/{name}"),
            name: format!("{name}.problem.json"),
            title: format!("Scenario {name}"),
            description: format!("Built-in problem: {}", p.name),
            text: serde_json::to_string_pretty(&p).expect("problems serialize"),
        });
    }
    for p in catalog::all() {
        v.push(Resource {
            uri: format!("keel://catalog/{}", p.id),
            name: format!("{}.protocol.json", p.id),
            title: format!("Catalog protocol {}", p.id),
            description: p.name.clone(),
            text: serde_json::to_string_pretty(&p).expect("protocols serialize"),
        });
    }
    v
}

fn resource_list() -> Vec<Value> {
    resources()
        .into_iter()
        .map(|r| {
            json!({
                "uri": r.uri,
                "name": r.name,
                "title": r.title,
                "description": r.description,
                "mimeType": "application/json",
                "size": r.text.len(),
            })
        })
        .collect()
}

fn read_resource(params: &Value, era: Era) -> Result<Value, RpcError> {
    let Some(uri) = params.get("uri").and_then(Value::as_str) else {
        return Err(RpcError::invalid_params(
            "resources/read needs params.uri (a string)",
        ));
    };
    match resources().into_iter().find(|r| r.uri == uri) {
        Some(r) => Ok(json!({
            "contents": [{"uri": r.uri, "mimeType": "application/json", "text": r.text}]
        })),
        None => {
            let code = match era {
                Era::Modern => INVALID_PARAMS,
                Era::Legacy => LEGACY_RESOURCE_NOT_FOUND,
            };
            Err(RpcError::new(code, "Resource not found").with_data(json!({"uri": uri})))
        }
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    struct Sink(Arc<Mutex<Vec<u8>>>);
    impl Write for Sink {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            lock(&self.0).extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Serves `input` to completion and returns the messages written.
    fn serve_text(input: &str) -> Vec<Value> {
        let out = Arc::new(Mutex::new(Vec::<u8>::new()));
        serve(input.as_bytes(), Box::new(Sink(out.clone())));
        let text = String::from_utf8(lock(&out).clone()).unwrap();
        text.lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn run(lines: &[Value]) -> Vec<Value> {
        serve_text(&lines.iter().map(|l| format!("{l}\n")).collect::<String>())
    }

    #[test]
    fn legacy_version_negotiation() {
        let replies = run(&[
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                   "params": {"protocolVersion": "2025-06-18", "capabilities": {}}}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "initialize",
                   "params": {"protocolVersion": "2099-01-01", "capabilities": {}}}),
        ]);
        assert_eq!(replies[0]["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(replies[1]["result"]["protocolVersion"], LEGACY_VERSIONS[0]);
        assert!(replies[0]["result"].get("resultType").is_none());
    }

    #[test]
    fn modern_requests_are_checked_per_request() {
        let meta = |v: &str| json!({META_VERSION: v, META_CLIENT_CAPABILITIES: {}});
        let replies = run(&[
            json!({"jsonrpc": "2.0", "id": 1, "method": "server/discover",
                   "params": {"_meta": meta("2026-07-28")}}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list",
                   "params": {"_meta": meta("1900-01-01")}}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list",
                   "params": {"_meta": {META_VERSION: "2026-07-28"}}}),
        ]);
        assert_eq!(replies[0]["result"]["resultType"], "complete");
        assert_eq!(replies[0]["result"]["supportedVersions"][0], "2026-07-28");
        assert_eq!(replies[1]["error"]["code"], UNSUPPORTED_VERSION);
        assert_eq!(replies[1]["error"]["data"]["requested"], "1900-01-01");
        assert_eq!(replies[2]["error"]["code"], INVALID_PARAMS);
    }

    #[test]
    fn malformed_messages_get_errors_and_notifications_get_nothing() {
        let replies = serve_text(
            "not json\n{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n[]\n\n",
        );
        assert_eq!(replies.len(), 2);
        assert_eq!(replies[0]["error"]["code"], PARSE_ERROR);
        assert_eq!(replies[0]["id"], Value::Null);
        assert_eq!(replies[1]["error"]["code"], INVALID_REQUEST);
    }

    #[test]
    fn ordered_text_is_the_structured_document() {
        let v = json!({"engine_version": "x", "assumptions": [], "verdict": "REJECTED",
                       "summary": "s", "zeta": {"b": 1, "a": "\"q\""}});
        let text = ordered_text(&v);
        assert!(text.starts_with("{\"summary\":\"s\",\"verdict\""), "{text}");
        assert!(text.ends_with("\"engine_version\":\"x\"}"), "{text}");
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), v);
    }

    #[test]
    fn every_resource_is_readable_json() {
        for r in resources() {
            let v = read_resource(&json!({"uri": r.uri}), Era::Legacy).unwrap();
            let text = v["contents"][0]["text"].as_str().unwrap();
            serde_json::from_str::<Value>(text).unwrap();
        }
        let missing = read_resource(&json!({"uri": "keel://nope"}), Era::Modern).unwrap_err();
        assert_eq!(missing.code, INVALID_PARAMS);
    }
}
