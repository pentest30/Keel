//! M5: the HTTP API end to end — run lifecycle, persistence, cancellation, decisions,
//! exports and bundle re-import (FR-08, FR-09, NFR-02).

use keel::bundle::{Bundle, RunRequest, Status, execute, render_adr};
use keel::catalog::event_first_problem;
use keel::control::Control;
use keel::server::{Config, Handle, start};
use keel::sim::config::order_confirmation;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn temp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("keel-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn serve(dir: &std::path::Path) -> Handle {
    start(Config {
        addr: "127.0.0.1:0".into(),
        data_dir: dir.to_path_buf(),
        jobs: 1,
        max_queued: 8,
        dossiers: None,
    })
    .unwrap()
}

struct Resp {
    status: u16,
    headers: String,
    body: Vec<u8>,
}
impl Resp {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&self.body)))
    }
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

fn http(
    h: &Handle,
    method: &str,
    path: &str,
    body: Option<&str>,
    host: Option<&str>,
    ctype: &str,
) -> Resp {
    let host = host.map(String::from).unwrap_or_else(|| h.addr.to_string());
    send(
        h,
        method,
        path,
        body.unwrap_or(""),
        &format!("Host: {host}\r\nContent-Type: {ctype}\r\n"),
    )
}

/// A POST as a page of `origin` sends it.
fn post_from(h: &Handle, path: &str, body: &str, ctype: &str, origin: &str) -> Resp {
    let headers = format!(
        "Host: {}\r\nContent-Type: {ctype}\r\nOrigin: {origin}\r\n",
        h.addr
    );
    send(h, "POST", path, body, &headers)
}

fn send(h: &Handle, method: &str, path: &str, body: &str, headers: &str) -> Resp {
    let mut s = TcpStream::connect(h.addr).unwrap();
    write!(
        s,
        "{method} {path} HTTP/1.1\r\n{headers}Connection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).unwrap();
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let headers = String::from_utf8_lossy(&raw[..split]).into_owned();
    let status = headers[9..12].parse().unwrap();
    let mut body = raw[split + 4..].to_vec();
    if headers
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        body = dechunk(&body);
    }
    Resp {
        status,
        headers,
        body,
    }
}

fn dechunk(mut b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let line_end = b.windows(2).position(|w| w == b"\r\n").unwrap();
        let n =
            usize::from_str_radix(std::str::from_utf8(&b[..line_end]).unwrap().trim(), 16).unwrap();
        if n == 0 {
            return out;
        }
        out.extend_from_slice(&b[line_end + 2..line_end + 2 + n]);
        b = &b[line_end + 4 + n..];
    }
}

fn get(h: &Handle, path: &str) -> Resp {
    http(h, "GET", path, None, None, "application/json")
}
fn post(h: &Handle, path: &str, body: &Value) -> Resp {
    http(
        h,
        "POST",
        path,
        Some(&body.to_string()),
        None,
        "application/json",
    )
}

fn request() -> Value {
    let mut w = order_confirmation();
    w.repetitions = 2;
    json!({ "problem": event_first_problem(), "workload": w,
            "weights": [["acceptance_rate", 2.0], ["cost", 1.0]] })
}

fn wait(h: &Handle, id: &str) -> Value {
    let t = Instant::now();
    loop {
        let r = get(h, &format!("/runs/{id}")).json();
        if !matches!(r["status"].as_str(), Some("queued" | "running")) {
            return r;
        }
        assert!(t.elapsed() < Duration::from_secs(120), "run did not finish");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn csp(r: &Resp) -> String {
    r.headers
        .lines()
        .find_map(|l| l.strip_prefix("Content-Security-Policy: "))
        .unwrap_or_default()
        .to_string()
}

/// A page's text, its nonce (the one its CSP gives) put back to the placeholder.
fn page(r: &Resp) -> String {
    let policy = csp(r);
    match policy
        .split("'nonce-")
        .nth(1)
        .and_then(|n| n.split('\'').next())
    {
        Some(nonce) => r.text().replace(nonce, keel::web::NONCE_PLACEHOLDER),
        None => r.text(),
    }
}

/// The routes of the web interface (D6): the interface at `/`, its files under `/assets/`,
/// a deep link `/d/…` or `/r/…` rendering its page, the previous interface under `/classic/` with
/// its API calls unchanged. A binary built without `web/dist` shows at `/` how to build it.
#[test]
fn web_interface_routes() {
    let dir = temp_dir("web");
    let h = serve(&dir);

    let index = get(&h, "/");
    assert_eq!(index.status, 200);
    assert!(index.headers.contains("text/html"));
    for deep in [
        "/d/presence-2/cex/a%2Bb/conv%2Fnone",
        "/r/new",
        "/r/run-00001/candidates/db%3AS%3EC.ce%7Cres%2B%7Cdedup",
    ] {
        assert_eq!(page(&get(&h, deep)), page(&index), "{deep}");
    }
    if keel::web::embedded() {
        assert!(index.text().contains(r#"<div id="root">"#));
        // Each page gets its own nonce, the one its CSP allows for the interface's styles.
        assert!(!index.text().contains(keel::web::NONCE_PLACEHOLDER));
        let again = get(&h, "/d/presence-2/matrix");
        let (a, b) = (csp(&index), csp(&again));
        assert!(a.contains("style-src 'self' 'nonce-"), "{a}");
        assert_ne!(a, b);
        let nonce = a
            .split("'nonce-")
            .nth(1)
            .unwrap()
            .split('\'')
            .next()
            .unwrap();
        assert!(index.text().contains(&format!(r#"content="{nonce}""#)));
        for (path, bytes) in keel::web::WEB_FILES {
            let f = get(&h, &format!("/{path}"));
            if path.starts_with("assets/") {
                assert_eq!(f.status, 200, "{path}");
                assert_eq!(&f.body[..], *bytes, "{path}");
            }
            if path.ends_with(".js") {
                assert!(f.headers.contains("text/javascript"), "{path}");
            }
        }
    } else {
        assert!(index.text().contains("built without its web interface"));
        assert!(csp(&index).contains("style-src 'self';"));
    }
    assert_eq!(get(&h, "/assets/missing.js").status, 404);

    let classic = get(&h, "/classic/");
    assert_eq!(classic.status, 200);
    assert!(classic.text().contains(r#"href="/classic/style.css""#));
    assert!(classic.text().contains(r#"src="/classic/app.js""#));
    assert!(get(&h, "/classic/style.css").headers.contains("text/css"));
    assert!(
        get(&h, "/classic/app.js")
            .headers
            .contains("text/javascript")
    );
    // The previous interface calls the API at the root, where it stays.
    assert_eq!(get(&h, "/meta").status, 200);
    assert_eq!(get(&h, "/runs").status, 200);
    assert_eq!(get(&h, "/app.js").status, 404);
    assert_eq!(get(&h, "/favicon.ico").status, 204);
    h.shutdown();
}

/// FR-08 / FR-09 / §6: the complete decision workflow through the API.
#[test]
fn decision_workflow_end_to_end() {
    let dir = temp_dir("workflow");
    let h = serve(&dir);

    // The previous UI and its assets are served under /classic/.
    let index = get(&h, "/classic/");
    assert_eq!(index.status, 200);
    assert!(index.text().contains("/classic/app.js"));
    assert!(index.headers.contains("Content-Security-Policy"));
    assert_eq!(get(&h, "/classic/app.js").status, 200);

    // POST /problems validates and stores the problem.
    let p = post(&h, "/problems", &json!(event_first_problem()));
    assert_eq!(p.status, 201);
    let pid = p.json()["id"].as_str().unwrap().to_string();
    assert!(p.json()["properties"].as_array().unwrap().len() >= 7);
    assert_eq!(get(&h, &format!("/problems/{pid}")).status, 200);

    // POST /runs queues the run; it identifies its inputs and engine.
    let r = post(&h, "/runs", &request());
    assert_eq!(r.status, 202, "{}", r.text());
    let id = r.json()["id"].as_str().unwrap().to_string();
    let run = wait(&h, &id);
    assert_eq!(run["status"], "completed");
    assert_eq!(run["engine_version"], keel::ENGINE_VERSION);
    let hash = run["input_hash"].as_str().unwrap().to_string();
    assert_eq!(
        hash,
        serde_json::from_value::<RunRequest>(request())
            .unwrap()
            .input_hash()
    );
    assert_eq!(run["results"]["synthesis"]["outcome"], "solutions");
    assert!(
        run["results"]["comparison"]["pareto"]["frontier"]
            .as_array()
            .unwrap()
            .len()
            >= 2
    );

    // Candidates: filtered list and full evidence of one candidate.
    let list = get(
        &h,
        &format!("/runs/{id}/candidates?verdict=REJECTED&limit=5"),
    )
    .json();
    assert!(list["total"].as_u64().unwrap() > 1000);
    assert_eq!(list["items"].as_array().unwrap().len(), 5);
    let detail = get(
        &h,
        &format!("/runs/{id}/candidates/{}", enc("db:S>C.ce|res+|dedup")),
    );
    assert_eq!(detail.status, 200, "{}", detail.text());
    let d = detail.json();
    assert_eq!(d["report"]["verdict"], "VERIFIED");
    assert!(
        d["recognition"]["patterns"][0]
            .as_str()
            .unwrap()
            .contains("Commit-Gated")
    );
    // A rejected candidate is fully verified on demand and carries its counterexample.
    let bad = get(
        &h,
        &format!("/runs/{id}/candidates/{}", enc("dual-write-db-first")),
    )
    .json();
    assert_eq!(bad["report"]["verdict"], "REJECTED");
    assert!(
        bad["report"]["properties"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| !p["counterexample"].is_null())
    );
    assert_eq!(get(&h, &format!("/runs/{id}/candidates/nope")).status, 404);

    // Decisions: only verified designs; a dominated choice needs a reason.
    let choosable = run["choosable"].as_array().unwrap();
    let frontier = choosable.iter().find(|c| c["frontier"] == true).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let dominated = choosable.iter().find(|c| c["frontier"] == false).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let path = format!("/runs/{id}/decisions");
    assert_eq!(
        post(
            &h,
            &path,
            &json!({"chosen": "dual-write-db-first", "rationale": "fast"})
        )
        .status,
        422
    );
    assert_eq!(
        post(&h, &path, &json!({"chosen": dominated, "rationale": "x"})).status,
        422
    );
    let ok = post(
        &h,
        &path,
        &json!({
        "chosen": frontier, "rationale": "Keeps accepting during broker outages.",
        "rejected": [{"id": dominated, "rationale": "keeps every record forever"}],
        "unresolved": ["Retention window"], "decided_by": "review board"}),
    );
    assert_eq!(ok.status, 201, "{}", ok.text());
    assert_eq!(ok.json()["seq"], 1);

    // Exports: Markdown ADR and JSON bundle.
    let md = get(&h, &format!("/runs/{id}/export?format=md"));
    assert_eq!(md.status, 200);
    assert!(md.headers.contains("attachment"));
    let md = md.text();
    for needle in [
        "**Status:** Accepted",
        &hash,
        "## Verification evidence",
        "## Trade-offs",
        "## Options not chosen",
        "keeps every record forever",
        "- [ ] Retention window",
        "INV-01",
        "## Consequences and limitations",
    ] {
        assert!(md.contains(needle), "ADR lacks {needle}");
    }
    let bundle_text = get(&h, &format!("/runs/{id}/export?format=json")).text();
    let bundle: Bundle = serde_json::from_str(&bundle_text).unwrap();
    assert_eq!(bundle.input_hash, hash);
    assert_eq!(bundle.decisions.len(), 1);
    assert!(!bundle.limitations.is_empty());
    assert!(bundle.properties.iter().any(|p| p["code"] == "LIV-03"));
    assert_eq!(
        render_adr(&bundle),
        md,
        "the CLI renders the same ADR from the bundle"
    );
    assert_eq!(
        get(&h, &format!("/runs/{id}/export?format=pdf")).status,
        400
    );

    // FR-09: re-importing the bundle into the same engine reproduces it exactly.
    let imp = http(
        &h,
        "POST",
        "/runs/import",
        Some(&bundle_text),
        None,
        "application/json",
    );
    assert_eq!(imp.status, 202, "{}", imp.text());
    let id2 = imp.json()["id"].as_str().unwrap().to_string();
    let again = wait(&h, &id2);
    assert_eq!(
        again["reproduction"]["identical"], true,
        "{}",
        again["reproduction"]
    );
    assert_eq!(again["input_hash"], hash.as_str());
    assert_eq!(again["decisions"].as_array().unwrap().len(), 1);

    // An edited bundle is refused.
    let mut tampered: Value = serde_json::from_str(&bundle_text).unwrap();
    tampered["request"]["workload"]["seed"] = json!(7);
    assert_eq!(post(&h, "/runs/import", &tampered).status, 422);

    // Runs are persisted: a restarted server lists them with their decisions.
    h.shutdown();
    let h2 = serve(&dir);
    let listed = get(&h2, "/runs").json();
    let ids: Vec<&str> = listed["runs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&id.as_str()) && ids.contains(&id2.as_str()));
    let reloaded = get(&h2, &format!("/runs/{id}")).json();
    assert_eq!(reloaded["decisions"][0]["chosen"], frontier.as_str());
    assert_eq!(reloaded["results"], run["results"]);
    // New ids continue after the persisted ones.
    let r3 = post(&h2, "/runs", &json!({"problem": event_first_problem()}));
    assert_eq!(r3.status, 202);
    assert!(r3.json()["id"].as_str().unwrap() > id2.as_str());
    h2.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// NFR-02: cancelling a running job stops it and keeps the partial results, marked as such.
#[test]
fn cancellation_keeps_partial_results() {
    let dir = temp_dir("cancel");
    let h = serve(&dir);
    let id = post(&h, "/runs", &request()).json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let t = Instant::now();
    while get(&h, &format!("/runs/{id}")).json()["status"] != "running" {
        assert!(t.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(
        post(&h, &format!("/runs/{id}/cancel"), &json!({})).status,
        202
    );
    let run = wait(&h, &id);
    assert_eq!(run["status"], "cancelled");
    assert_eq!(run["results"]["partial"], true);
    let syn = &run["results"]["synthesis"];
    assert_eq!(syn["search"]["cancelled"], true);
    assert_ne!(
        syn["outcome"], "no_valid_solution",
        "a cancelled run never claims no solution"
    );
    assert!(run["results"]["comparison"].is_null());
    // Finished runs cannot be cancelled again or decided on; exports say they are incomplete.
    assert_eq!(
        post(&h, &format!("/runs/{id}/cancel"), &json!({})).status,
        409
    );
    assert_eq!(
        post(
            &h,
            &format!("/runs/{id}/decisions"),
            &json!({"chosen": "x", "rationale": "y"})
        )
        .status,
        409
    );
    let md = get(&h, &format!("/runs/{id}/export?format=md")).text();
    assert!(md.contains("Draft (run incomplete)") && md.contains("partial"));

    // Cancelling a queued run: it never starts.
    let a = post(&h, "/runs", &request()).json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let b = post(&h, "/runs", &request()).json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let c = post(&h, &format!("/runs/{b}/cancel"), &json!({}));
    assert_eq!(c.status, 200, "{}", c.text());
    assert_eq!(c.json()["status"], "cancelled");
    post(&h, &format!("/runs/{a}/cancel"), &json!({}));
    wait(&h, &a);
    assert!(get(&h, &format!("/runs/{b}")).json()["results"]["synthesis"].is_null());
    h.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn api_rejects_bad_requests() {
    let dir = temp_dir("bad");
    let h = serve(&dir);
    // DNS-rebinding guard and JSON-only POSTs (no form-based cross-site requests).
    assert_eq!(
        http(
            &h,
            "GET",
            "/meta",
            None,
            Some("evil.example:80"),
            "application/json"
        )
        .status,
        421
    );
    assert_eq!(
        http(&h, "POST", "/runs", Some("{}"), None, "text/plain").status,
        415
    );
    assert_eq!(get(&h, "/nowhere").status, 404);
    assert_eq!(get(&h, "/runs/run-99999").status, 404);
    assert_eq!(post(&h, "/runs", &json!({"problem": 1})).status, 400);
    let mut p = json!(event_first_problem());
    p["domain"]["quantities"] = json!([]);
    let r = post(&h, "/runs", &json!({"problem": p}));
    assert_eq!(r.status, 422);
    assert!(!r.json()["errors"].as_array().unwrap().is_empty());
    let mut req = request();
    req["objectives"] = json!(["no_such_metric"]);
    assert_eq!(post(&h, "/runs", &req).status, 422);
    assert_eq!(
        post(&h, "/runs/import", &json!({"bundle_schema": "x"})).status,
        400
    );
    let meta = get(&h, "/meta").json();
    assert_eq!(meta["engine_version"], keel::ENGINE_VERSION);
    assert!(meta["scenarios"]["db-first"].is_object());
    h.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A POST that a page of another site sends is refused on every route, those that read no
/// body among them; the interface's own POSTs and those of a script (no Origin) pass.
#[test]
fn posts_from_another_origin_are_refused() {
    let dir = temp_dir("origin");
    let h = serve(&dir);
    let port = h.addr.port();
    let own = format!("http://{}", h.addr);
    let id = post(&h, "/runs", &json!({"problem": event_first_problem()})).json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let json_type = "application/json";
    let form = "application/x-www-form-urlencoded";
    let cancel = format!("/runs/{id}/cancel");
    let decisions = format!("/runs/{id}/decisions");
    for origin in [
        "http://evil.example".to_string(),
        "null".to_string(),
        format!("https://127.0.0.1:{port}"),
        format!("http://127.0.0.1:{}", port.wrapping_add(1)),
        format!("http://127.0.0.1:{port}.evil.example"),
    ] {
        for (path, ctype) in [
            (cancel.as_str(), form),
            ("/problems", json_type),
            ("/runs", json_type),
            ("/runs/import", json_type),
            (decisions.as_str(), json_type),
        ] {
            let r = post_from(&h, path, "", ctype, &origin);
            assert_eq!(r.status, 403, "{path} from {origin}: {}", r.text());
        }
    }
    let run = wait(&h, &id);
    assert_eq!(run["status"], "completed", "no refused POST cancelled it");

    // The run is over: 409 says that the request reached its route.
    assert_eq!(post_from(&h, &cancel, "", form, &own).status, 409);
    let localhost = format!("http://localhost:{port}");
    assert_eq!(post_from(&h, &cancel, "", form, &localhost).status, 409);
    assert_eq!(http(&h, "POST", &cancel, None, None, form).status, 409);
    h.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A run without a workload stops after verification and says so.
#[test]
fn verification_only_run() {
    let req = RunRequest {
        problem: keel::catalog::broker_only_db_first_problem(),
        workload: None,
        objectives: vec![],
        weights: vec![],
        workload_sensitivity: false,
        include: vec![],
    };
    let r = execute(&req, &Control::default());
    assert!(r.comparison.is_none() && !r.partial);
    assert!(r.comparison_errors[0].contains("no workload"));
    assert_eq!(
        r.synthesis.as_ref().unwrap()["outcome"],
        "no_valid_solution"
    );
    assert!(keel::bundle::choosable(&r).is_empty());
    let _ = Status::Completed;
}
