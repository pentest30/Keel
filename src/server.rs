//! Local web service (spec §6) and the structured UI: a bounded background executor with
//! cancellation, persisted immutable runs, decision records and exports.

use crate::ENGINE_VERSION;
use crate::bundle::{
    self, Bundle, Decision, DecisionInput, Reproduction, Run, RunRequest, Status, choosable,
    render_adr,
};
use crate::catalog;
use crate::control::Control;
use crate::engine::find_candidate;
use crate::recognize::recognize;
use crate::sim::stats::MetricId;
use crate::spec::Problem;
use crate::verify::{properties_for, verify};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::Read;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tiny_http::{Header, Method, Request, Response, Server};

use crate::web;

const MAX_BODY: usize = 1 << 20;
const MAX_BUNDLE: usize = 64 << 20;

pub struct Config {
    pub addr: String,
    pub data_dir: PathBuf,
    /// Runs executed concurrently (each run itself uses all cores for verification).
    pub jobs: usize,
    /// Most runs waiting in the queue; further submissions are refused (429).
    pub max_queued: usize,
    /// The directory of dossiers served under `/api/dossiers` (`crate::dossier`).
    pub dossiers: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            addr: "127.0.0.1:8080".into(),
            data_dir: PathBuf::from("keel-data"),
            jobs: 1,
            max_queued: 16,
            dossiers: None,
        }
    }
}

struct Entry {
    run: Run,
    ctl: Control,
    /// Expected results of an imported bundle (compared when the run finishes).
    expected: Option<bundle::Results>,
}

struct State {
    dir: PathBuf,
    runs: Mutex<BTreeMap<String, Entry>>,
    queue: Mutex<VecDeque<String>>,
    wake: Condvar,
    max_queued: usize,
    next_id: Mutex<u64>,
    detail_cache: Mutex<HashMap<(String, String), Value>>,
    stopping: AtomicBool,
    allowed_hosts: Vec<String>,
    dossiers: Option<crate::dossier::Dossiers>,
}

pub struct Handle {
    pub addr: SocketAddr,
    server: Arc<Server>,
    state: Arc<State>,
}

impl Handle {
    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }
    /// Stops accepting requests; running jobs are cancelled and persisted as cancelled.
    pub fn shutdown(&self) {
        self.state.stopping.store(true, Ordering::SeqCst);
        for e in self.state.runs.lock().unwrap().values() {
            e.ctl.cancel();
        }
        self.state.wake.notify_all();
        self.server.unblock();
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl State {
    fn run_path(&self, id: &str) -> PathBuf {
        self.dir.join("runs").join(format!("{id}.json"))
    }

    fn persist(&self, run: &Run) {
        let path = self.run_path(&run.id);
        let tmp = path.with_extension("json.tmp");
        let text = serde_json::to_vec(run).unwrap();
        if let Err(e) = std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &path)) {
            eprintln!("warning: cannot persist run {}: {e}", run.id);
        }
    }

    fn load(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(self.dir.join("runs"))?;
        std::fs::create_dir_all(self.dir.join("problems"))?;
        let mut runs = self.runs.lock().unwrap();
        let mut max = 0;
        for f in std::fs::read_dir(self.dir.join("runs"))? {
            let path = f?.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Ok(text) = std::fs::read(&path) else {
                continue;
            };
            match serde_json::from_slice::<Run>(&text) {
                Ok(mut run) => {
                    if !run.status.finished() {
                        run.status = Status::Interrupted;
                        run.error = Some("the server stopped before this run finished".into());
                        self.persist(&run);
                    }
                    if let Some(n) = run.id.strip_prefix("run-").and_then(|n| n.parse().ok()) {
                        max = max.max(n);
                    }
                    runs.insert(
                        run.id.clone(),
                        Entry {
                            run,
                            ctl: Control::default(),
                            expected: None,
                        },
                    );
                }
                Err(e) => eprintln!("warning: skipping {}: {e}", path.display()),
            }
        }
        *self.next_id.lock().unwrap() = max + 1;
        Ok(())
    }

    fn submit(
        &self,
        request: RunRequest,
        reproduction: Option<(Reproduction, bundle::Results)>,
    ) -> Result<Run, (u16, Vec<String>)> {
        if let Err(e) = request.validate() {
            return Err((422, e));
        }
        let mut q = self.queue.lock().unwrap();
        if q.len() >= self.max_queued {
            return Err((
                429,
                vec![format!("{} runs are already queued; try later", q.len())],
            ));
        }
        let id = {
            let mut n = self.next_id.lock().unwrap();
            let id = format!("run-{:05}", *n);
            *n += 1;
            id
        };
        let (reproduction, expected) = match reproduction {
            Some((r, e)) => (Some(r), Some(e)),
            None => (None, None),
        };
        let run = Run {
            id: id.clone(),
            engine_version: ENGINE_VERSION.into(),
            input_hash: request.input_hash(),
            created_at_unix_s: now(),
            status: Status::Queued,
            error: None,
            request,
            results: Default::default(),
            decisions: Vec::new(),
            elapsed_ms: None,
            reproduction,
        };
        self.persist(&run);
        self.runs.lock().unwrap().insert(
            id.clone(),
            Entry {
                run: run.clone(),
                ctl: Control::default(),
                expected,
            },
        );
        q.push_back(id);
        self.wake.notify_one();
        Ok(run)
    }

    fn worker(&self) {
        loop {
            let id = {
                let mut q = self.queue.lock().unwrap();
                loop {
                    if self.stopping.load(Ordering::SeqCst) {
                        return;
                    }
                    if let Some(id) = q.pop_front() {
                        break id;
                    }
                    q = self.wake.wait(q).unwrap();
                }
            };
            let (request, ctl) = {
                let mut runs = self.runs.lock().unwrap();
                let Some(e) = runs.get_mut(&id) else { continue };
                if e.run.status != Status::Queued {
                    continue; // cancelled while queued
                }
                e.run.status = Status::Running;
                self.persist(&e.run);
                (e.run.request.clone(), e.ctl.clone())
            };
            let started = Instant::now();
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                bundle::execute(&request, &ctl)
            }));
            let mut runs = self.runs.lock().unwrap();
            let Some(e) = runs.get_mut(&id) else { continue };
            e.run.elapsed_ms = Some(started.elapsed().as_millis() as u64);
            match outcome {
                Ok(results) => {
                    e.run.status = if ctl.cancelled() {
                        Status::Cancelled
                    } else {
                        Status::Completed
                    };
                    if let (Some(rep), Some(exp)) = (&mut e.run.reproduction, &e.expected)
                        && e.run.status == Status::Completed
                    {
                        rep.differences = bundle::reproduction_differences(exp, &results);
                        if rep.source_engine_version != ENGINE_VERSION {
                            rep.differences.insert(
                                0,
                                format!(
                                    "bundle made by engine {}, re-run on {ENGINE_VERSION}: \
                                         identical results are not expected",
                                    rep.source_engine_version
                                ),
                            );
                        }
                        rep.identical = Some(rep.differences.is_empty());
                    }
                    e.run.results = results;
                }
                Err(p) => {
                    e.run.status = Status::Failed;
                    e.run.error = Some(format!(
                        "internal error: {}",
                        p.downcast_ref::<String>()
                            .cloned()
                            .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                            .unwrap_or_default()
                    ));
                }
            }
            self.persist(&e.run);
        }
    }
}

pub fn start(cfg: Config) -> Result<Handle, String> {
    let server =
        Server::http(&cfg.addr).map_err(|e| format!("cannot listen on {}: {e}", cfg.addr))?;
    let addr = server.server_addr().to_ip().ok_or("not an IP listener")?;
    let mut allowed_hosts = vec![
        format!("127.0.0.1:{}", addr.port()),
        format!("localhost:{}", addr.port()),
        format!("[::1]:{}", addr.port()),
    ];
    if !addr.ip().is_loopback() {
        allowed_hosts.push(addr.to_string());
    }
    let state = Arc::new(State {
        dir: cfg.data_dir,
        runs: Mutex::new(BTreeMap::new()),
        queue: Mutex::new(VecDeque::new()),
        wake: Condvar::new(),
        max_queued: cfg.max_queued.max(1),
        next_id: Mutex::new(1),
        detail_cache: Mutex::new(HashMap::new()),
        stopping: AtomicBool::new(false),
        allowed_hosts,
        dossiers: cfg.dossiers.map(|root| crate::dossier::Dossiers { root }),
    });
    state
        .load()
        .map_err(|e| format!("cannot use data directory {}: {e}", state.dir.display()))?;
    for _ in 0..cfg.jobs.max(1) {
        let st = state.clone();
        std::thread::spawn(move || st.worker());
    }
    let server = Arc::new(server);
    {
        let server = server.clone();
        let state = state.clone();
        std::thread::spawn(move || {
            for req in server.incoming_requests() {
                let st = state.clone();
                std::thread::spawn(move || handle(&st, req));
            }
        });
    }
    Ok(Handle {
        addr,
        server,
        state,
    })
}

// ------------------------------------------------------------------------- HTTP

struct Reply {
    status: u16,
    body: Vec<u8>,
    content_type: &'static str,
    disposition: Option<String>,
}

fn json_reply(status: u16, v: &Value) -> Reply {
    Reply {
        status,
        body: serde_json::to_vec(v).unwrap(),
        content_type: "application/json",
        disposition: None,
    }
}
fn errors(status: u16, e: Vec<String>) -> Reply {
    json_reply(status, &json!({ "errors": e }))
}
fn err(status: u16, e: impl Into<String>) -> Reply {
    errors(status, vec![e.into()])
}
fn text(content_type: &'static str, body: &str) -> Reply {
    Reply {
        status: 200,
        body: body.as_bytes().to_vec(),
        content_type,
        disposition: None,
    }
}

/// The web interface's page, or, in a binary built without `web/dist`, the page that says
/// how to build it.
fn web_index() -> Reply {
    match web::file("index.html") {
        Some(page) => Reply {
            status: 200,
            body: page.to_vec(),
            content_type: "text/html; charset=utf-8",
            disposition: None,
        },
        None => text("text/html; charset=utf-8", web::FALLBACK_HTML),
    }
}

/// A file of the web interface, by its path under `web/dist`.
fn web_file(path: &str) -> Reply {
    match web::file(path) {
        Some(bytes) => Reply {
            status: 200,
            body: bytes.to_vec(),
            content_type: web::content_type(path),
            disposition: None,
        },
        None => err(404, format!("no file {path} in the web interface")),
    }
}

fn header(req: &Request, name: &'static str) -> Option<String> {
    req.headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str().to_string())
}

/// Decodes %XX escapes; `plus_is_space` for query strings only (ids contain '+').
fn percent_decode(s: &str, plus_is_space: bool) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(if plus_is_space && b[i] == b'+' {
            b' '
        } else {
            b[i]
        });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn handle(st: &State, mut req: Request) {
    let mut reply = route(st, &mut req);
    // The style elements the web interface adds are allowed by a nonce, fresh for each page.
    let mut style_src = String::from("'self'");
    if reply.content_type.starts_with("text/html")
        && let Ok(page) = std::str::from_utf8(&reply.body)
        && page.contains(web::NONCE_PLACEHOLDER)
    {
        let nonce = web::nonce();
        reply.body = page.replace(web::NONCE_PLACEHOLDER, &nonce).into_bytes();
        style_src = format!("'self' 'nonce-{nonce}'");
    }
    let mut resp = Response::from_data(reply.body)
        .with_status_code(reply.status)
        .with_header(Header::from_bytes("Content-Type", reply.content_type).unwrap())
        .with_header(Header::from_bytes("X-Content-Type-Options", "nosniff").unwrap())
        .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap());
    if reply.content_type.starts_with("text/html") {
        resp = resp.with_header(
            Header::from_bytes(
                "Content-Security-Policy",
                format!(
                    "default-src 'self'; style-src {style_src}; img-src 'self' data:; frame-ancestors 'none'"
                ),
            )
            .unwrap(),
        );
    }
    if let Some(d) = reply.disposition {
        resp = resp.with_header(Header::from_bytes("Content-Disposition", d).unwrap());
    }
    let _ = req.respond(resp);
}

fn read_body(req: &mut Request, limit: usize) -> Result<Vec<u8>, Reply> {
    if !header(req, "Content-Type").is_some_and(|c| c.starts_with("application/json")) {
        return Err(err(415, "Content-Type must be application/json"));
    }
    if req.body_length().is_some_and(|n| n > limit) {
        return Err(err(413, format!("body larger than {limit} bytes")));
    }
    let mut body = Vec::new();
    req.as_reader()
        .take(limit as u64 + 1)
        .read_to_end(&mut body)
        .map_err(|e| err(400, format!("cannot read body: {e}")))?;
    if body.len() > limit {
        return Err(err(413, format!("body larger than {limit} bytes")));
    }
    Ok(body)
}

fn parse<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T, Reply> {
    serde_json::from_slice(body).map_err(|e| err(400, format!("invalid JSON: {e}")))
}

/// Whether an `Origin` header names a page of this server.
fn own_origin(allowed_hosts: &[String], origin: &str) -> bool {
    origin
        .strip_prefix("http://")
        .is_some_and(|h| allowed_hosts.iter().any(|a| a == h))
}

fn route(st: &State, req: &mut Request) -> Reply {
    // DNS-rebinding guard: only answer requests addressed to this server.
    if !header(req, "Host").is_some_and(|h| st.allowed_hosts.contains(&h)) {
        return err(421, "unexpected Host header");
    }
    // Cross-site guard: a browser names the page a POST comes from. A script sends no Origin.
    if req.method() == &Method::Post
        && header(req, "Origin").is_some_and(|o| !own_origin(&st.allowed_hosts, &o))
    {
        return err(403, "a POST from another origin is refused");
    }
    let url = req.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let query: HashMap<String, String> = query
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (percent_decode(k, true), percent_decode(v, true)))
        .collect();
    let seg: Vec<String> = path
        .split('/')
        .filter(|s| !s.is_empty())
        .map(|s| percent_decode(s, false))
        .collect();
    let seg: Vec<&str> = seg.iter().map(String::as_str).collect();
    let method = req.method().clone();

    match (&method, seg.as_slice()) {
        // The web interface at `/`, its files under `/assets/`, and its deep links: `/d/…`
        // for a dossier, `/r/…` for a run (`/runs/…` is the API's). The previous interface
        // is under `/classic/`, its API calls unchanged.
        (Method::Get, []) | (Method::Get, ["d" | "r", ..]) => web_index(),
        (Method::Get, ["assets", ..]) => web_file(&seg.join("/")),
        (Method::Get, ["classic"]) => text("text/html; charset=utf-8", web::CLASSIC_HTML),
        // Browsers ask for it by themselves; neither interface has one.
        (Method::Get, ["favicon.ico"]) => Reply {
            status: 204,
            body: Vec::new(),
            content_type: "image/x-icon",
            disposition: None,
        },
        (Method::Get, ["classic", "app.js"]) => {
            text("text/javascript; charset=utf-8", web::CLASSIC_JS)
        }
        (Method::Get, ["classic", "style.css"]) => {
            text("text/css; charset=utf-8", web::CLASSIC_CSS)
        }
        (Method::Get, ["meta"]) => meta(),
        (Method::Get, ["api", "dossiers", rest @ ..]) => {
            match crate::dossier::api(st.dossiers.as_ref(), rest, &query) {
                Ok(crate::dossier::Body::Json(v)) => json_reply(200, &v),
                Ok(crate::dossier::Body::File(body)) => Reply {
                    status: 200,
                    body,
                    content_type: "application/json",
                    disposition: None,
                },
                Err((code, e)) => err(code, e),
            }
        }
        (Method::Post, ["problems"]) => match read_body(req, MAX_BODY) {
            Ok(b) => post_problem(st, &b),
            Err(r) => r,
        },
        (Method::Get, ["problems", id]) => get_problem(st, id),
        (Method::Post, ["runs"]) => {
            match read_body(req, MAX_BODY).and_then(|b| parse::<RunRequest>(&b)) {
                Ok(r) => match st.submit(r, None) {
                    Ok(run) => json_reply(202, &run_summary(&run, &Control::default())),
                    Err((code, e)) => errors(code, e),
                },
                Err(r) => r,
            }
        }
        (Method::Post, ["runs", "import"]) => match read_body(req, MAX_BUNDLE) {
            Ok(b) => import(st, &b),
            Err(r) => r,
        },
        (Method::Get, ["runs"]) => {
            let runs = st.runs.lock().unwrap();
            let list: Vec<Value> = runs
                .values()
                .rev()
                .map(|e| run_summary(&e.run, &e.ctl))
                .collect();
            json_reply(200, &json!({ "runs": list }))
        }
        (Method::Get, ["runs", id]) => get_run(st, id),
        (Method::Get, ["runs", id, "candidates"]) => list_candidates(st, id, &query),
        (Method::Get, ["runs", id, "candidates", cid]) => candidate(st, id, cid),
        (Method::Post, ["runs", id, "cancel"]) => cancel(st, id),
        (Method::Post, ["runs", id, "decisions"]) => {
            match read_body(req, MAX_BODY).and_then(|b| parse::<DecisionInput>(&b)) {
                Ok(d) => decide(st, id, d),
                Err(r) => r,
            }
        }
        (Method::Get, ["runs", id, "export"]) => {
            export(st, id, query.get("format").map(String::as_str))
        }
        (_, _) => err(404, format!("no route for {method} {path}")),
    }
}

fn meta() -> Reply {
    let scenarios: BTreeMap<&str, Value> = catalog::SCENARIOS
        .iter()
        .map(|n| {
            (
                *n,
                serde_json::to_value(catalog::scenario(n).unwrap()).unwrap(),
            )
        })
        .collect();
    let presets: BTreeMap<&str, Value> = crate::sim::config::PRESETS
        .iter()
        .map(|n| {
            (
                *n,
                serde_json::to_value(crate::sim::config::preset(n).unwrap()).unwrap(),
            )
        })
        .collect();
    let metrics: Vec<Value> = MetricId::ALL
        .iter()
        .map(
            |m| json!({"key": m.key(), "unit": m.unit(), "higher_is_better": m.higher_is_better()}),
        )
        .collect();
    let defaults: Vec<&str> = crate::pareto::default_objectives()
        .iter()
        .map(|o| o.metric.key())
        .collect();
    let catalog: Vec<Value> = catalog::all()
        .iter()
        .map(|p| json!({"id": p.id, "name": p.name, "signature": p.signature()}))
        .collect();
    json_reply(
        200,
        &json!({
            "engine_version": ENGINE_VERSION,
            "scenarios": scenarios,
            "workload_presets": presets,
            "metrics": metrics,
            "default_objectives": defaults,
            "catalog": catalog,
        }),
    )
}

fn post_problem(st: &State, body: &[u8]) -> Reply {
    let p: Problem = match parse(body) {
        Ok(p) => p,
        Err(r) => return r,
    };
    if let Err(e) = p.validate() {
        return errors(422, e);
    }
    let canon = serde_json::to_string(&p).unwrap();
    let mut h = crate::explore::Fnv::default();
    std::hash::Hasher::write(&mut h, canon.as_bytes());
    let id = format!("prob-{:016x}", std::hash::Hasher::finish(&h));
    let _ = std::fs::write(st.dir.join("problems").join(format!("{id}.json")), &canon);
    json_reply(201, &problem_view(&id, &p))
}

fn problem_view(id: &str, p: &Problem) -> Value {
    let props: Vec<Value> = properties_for(p)
        .into_iter()
        .map(|x| json!({"code": x.code(), "title": x.title(), "formula": x.formula(), "origin": x.origin()}))
        .collect();
    json!({ "id": id, "problem": p, "properties": props })
}

fn get_problem(st: &State, id: &str) -> Reply {
    if !id.starts_with("prob-") || !id[5..].chars().all(|c| c.is_ascii_hexdigit()) {
        return err(404, "unknown problem");
    }
    match std::fs::read(st.dir.join("problems").join(format!("{id}.json")))
        .ok()
        .and_then(|b| serde_json::from_slice::<Problem>(&b).ok())
    {
        Some(p) => json_reply(200, &problem_view(id, &p)),
        None => err(404, "unknown problem"),
    }
}

fn run_summary(run: &Run, ctl: &Control) -> Value {
    let syn = run.results.synthesis.as_ref();
    json!({
        "id": run.id,
        "name": run.request.problem.name,
        "workload": run.request.workload.as_ref().map(|w| &w.name),
        "status": run.status,
        "created_at_unix_s": run.created_at_unix_s,
        "input_hash": run.input_hash,
        "engine_version": run.engine_version,
        "outcome": syn.map(|s| &s["outcome"]),
        "partial": run.results.partial,
        "progress": (run.status == Status::Running).then(|| ctl.progress()),
        "decision": run.decisions.last().map(|d| &d.input.chosen),
        "reproduction": run.reproduction,
        "elapsed_ms": run.elapsed_ms,
        "error": run.error,
    })
}

fn get_run(st: &State, id: &str) -> Reply {
    let runs = st.runs.lock().unwrap();
    let Some(e) = runs.get(id) else {
        return err(404, "unknown run");
    };
    let run = &e.run;
    let mut v = serde_json::to_value(run).unwrap();
    // The full candidate list is served by /runs/{id}/candidates.
    if let Some(c) = v["results"]["synthesis"].get_mut("candidates") {
        let n = c.as_array().map_or(0, Vec::len);
        *c = json!(n);
    }
    v["progress"] = json!((run.status == Status::Running).then(|| e.ctl.progress()));
    v["choosable"] = json!(
        choosable(&run.results)
            .into_iter()
            .map(|(id, label, frontier)| json!({"id": id, "label": label, "frontier": frontier}))
            .collect::<Vec<_>>()
    );
    v["limitations"] = json!(bundle::limitations(run));
    json_reply(200, &v)
}

fn list_candidates(st: &State, id: &str, q: &HashMap<String, String>) -> Reply {
    let runs = st.runs.lock().unwrap();
    let Some(e) = runs.get(id) else {
        return err(404, "unknown run");
    };
    let Some(syn) = &e.run.results.synthesis else {
        return json_reply(200, &json!({"total": 0, "items": []}));
    };
    let all = syn["candidates"].as_array().cloned().unwrap_or_default();
    let verdict = q.get("verdict").filter(|v| !v.is_empty());
    let needle = q
        .get("q")
        .map(|s| s.to_lowercase())
        .filter(|v| !v.is_empty());
    let minimal = q.get("minimal").is_some_and(|v| v == "true");
    let filtered: Vec<&Value> = all
        .iter()
        .filter(|c| verdict.is_none_or(|v| c["verdict"] == v.as_str()))
        .filter(|c| !minimal || c["minimal"] == true)
        .filter(|c| {
            needle
                .as_ref()
                .is_none_or(|n| c.to_string().to_lowercase().contains(n.as_str()))
        })
        .collect();
    let offset: usize = q.get("offset").and_then(|v| v.parse().ok()).unwrap_or(0);
    let limit: usize = q
        .get("limit")
        .and_then(|v| v.parse().ok())
        .unwrap_or(100)
        .min(1000);
    let items: Vec<&Value> = filtered.iter().skip(offset).take(limit).copied().collect();
    json_reply(
        200,
        &json!({"total": filtered.len(), "offset": offset, "items": items}),
    )
}

/// Full (not early-stopped) verification of one candidate, with all evidence.
fn candidate(st: &State, id: &str, cid: &str) -> Reply {
    let problem = {
        let runs = st.runs.lock().unwrap();
        let Some(e) = runs.get(id) else {
            return err(404, "unknown run");
        };
        e.run.request.problem.clone()
    };
    let key = (id.to_string(), cid.to_string());
    if let Some(v) = st.detail_cache.lock().unwrap().get(&key) {
        return json_reply(200, v);
    }
    let Some(proto) = find_candidate(&problem, cid).or_else(|| catalog::get(cid)) else {
        return err(404, format!("'{cid}' is not a candidate of this problem"));
    };
    let mut report = verify(&problem, &proto);
    report.evidence = crate::evidence::summarize(&problem, &proto);
    let v = json!({ "recognition": recognize(&proto), "report": report });
    let mut cache = st.detail_cache.lock().unwrap();
    if cache.len() > 256 {
        cache.clear();
    }
    cache.insert(key, v.clone());
    json_reply(200, &v)
}

fn cancel(st: &State, id: &str) -> Reply {
    let mut runs = st.runs.lock().unwrap();
    let Some(e) = runs.get_mut(id) else {
        return err(404, "unknown run");
    };
    match e.run.status {
        Status::Queued => {
            e.run.status = Status::Cancelled;
            e.run.results.partial = true;
            e.run.results.comparison_errors = vec!["cancelled before it started".into()];
            e.ctl.cancel();
            st.persist(&e.run);
            json_reply(200, &run_summary(&e.run, &e.ctl))
        }
        Status::Running => {
            e.ctl.cancel();
            json_reply(202, &run_summary(&e.run, &e.ctl))
        }
        s => err(409, format!("run already finished ({s:?})")),
    }
}

fn decide(st: &State, id: &str, d: DecisionInput) -> Reply {
    let mut runs = st.runs.lock().unwrap();
    let Some(e) = runs.get_mut(id) else {
        return err(404, "unknown run");
    };
    if e.run.status != Status::Completed {
        return err(409, "a decision can only be recorded on a completed run");
    }
    if let Err(x) = bundle::check_decision(&e.run.results, &d) {
        return errors(422, x);
    }
    let decision = Decision {
        seq: e.run.decisions.len() + 1,
        recorded_at_unix_s: now(),
        input: d,
    };
    e.run.decisions.push(decision.clone());
    st.persist(&e.run);
    json_reply(201, &serde_json::to_value(decision).unwrap())
}

fn export(st: &State, id: &str, format: Option<&str>) -> Reply {
    let runs = st.runs.lock().unwrap();
    let Some(e) = runs.get(id) else {
        return err(404, "unknown run");
    };
    if !e.run.status.finished() {
        return err(409, "the run has not finished");
    }
    let b = bundle::bundle(&e.run);
    match format.unwrap_or("json") {
        "json" => Reply {
            status: 200,
            body: serde_json::to_vec_pretty(&b).unwrap(),
            content_type: "application/json",
            disposition: Some(format!("attachment; filename=\"{id}.bundle.json\"")),
        },
        "md" => Reply {
            status: 200,
            body: render_adr(&b).into_bytes(),
            content_type: "text/markdown; charset=utf-8",
            disposition: Some(format!("attachment; filename=\"{id}.adr.md\"")),
        },
        f => err(400, format!("unknown format '{f}' (md or json)")),
    }
}

fn import(st: &State, body: &[u8]) -> Reply {
    let b: Bundle = match parse(body) {
        Ok(b) => b,
        Err(r) => return r,
    };
    if b.bundle_schema != bundle::BUNDLE_SCHEMA {
        return err(
            422,
            format!(
                "unsupported bundle schema '{}' (expected {})",
                b.bundle_schema,
                bundle::BUNDLE_SCHEMA
            ),
        );
    }
    if b.status != Status::Completed {
        return err(422, "only completed runs can be reproduced");
    }
    if b.request.input_hash() != b.input_hash && b.engine_version == ENGINE_VERSION {
        return err(
            422,
            "the bundle's request does not match its input hash: it was edited after export",
        );
    }
    let rep = Reproduction {
        source_input_hash: b.input_hash.clone(),
        source_engine_version: b.engine_version.clone(),
        identical: None,
        differences: Vec::new(),
    };
    match st.submit(b.request, Some((rep, b.results))) {
        Ok(run) => {
            // Carry the decision history over: it belongs to the same inputs.
            let mut runs = st.runs.lock().unwrap();
            if let Some(e) = runs.get_mut(&run.id) {
                e.run.decisions = b.decisions;
                st.persist(&e.run);
                return json_reply(202, &run_summary(&e.run, &e.ctl));
            }
            json_reply(202, &run_summary(&run, &Control::default()))
        }
        Err((code, e)) => errors(code, e),
    }
}
