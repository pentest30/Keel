//! The dossiers API of `keel serve --dossiers` (`keel::dossier`): read-only, a report as
//! the engine wrote it, and a citation's lines read at its revision from the clone the
//! dossier names. The demo repositories are made here, from `tests/fixtures/report/`.

use keel::server::{Config, Handle, start};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::Command;

const FIXTURES: &str = "tests/fixtures/report";

fn temp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("keel-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let target = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &target);
        } else {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "core.autocrlf=false",
            "-c",
            "user.name=Keel tests",
            "-c",
            "user.email=tests@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "tag.gpgsign=false",
        ])
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A repository holding `tests/fixtures/report/<name>` in one commit, tagged `tag`.
fn demo_repo(root: &Path, name: &str, tag: &str) -> PathBuf {
    let dir = root.join(name);
    copy_dir(&Path::new(FIXTURES).join(name), &dir);
    git(&dir, &["init", "-q"]);
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "demo"]);
    git(&dir, &["tag", tag]);
    dir
}

fn fixture(name: &str) -> String {
    std::fs::canonicalize(Path::new(FIXTURES).join(name))
        .unwrap()
        .display()
        .to_string()
}

fn write_dossier(root: &Path, id: &str, d: &Value) -> PathBuf {
    let dir = root.join(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("dossier.json"),
        serde_json::to_vec_pretty(d).unwrap(),
    )
    .unwrap();
    dir
}

/// The demo dossiers: the presence at 1 and 2 connections, and one whose report was not
/// computed with its sources file.
fn dossiers(name: &str) -> PathBuf {
    let tmp = temp_dir(name);
    let code = demo_repo(&tmp.join("repos"), "demo-code", "v1");
    let framework = demo_repo(&tmp.join("repos"), "demo-framework", "v2");
    let root = tmp.join("dossiers");
    let base = |title: &str, sources: &str, report: &str| {
        json!({
            "title": title,
            "codebase": { "name": "demo-code", "path": code.display().to_string() },
            "repositories": { "demo-framework": framework.display().to_string() },
            "sources": fixture(sources),
            "reports": [fixture(report)],
            "annotations": "annotations.json",
            "recommended": ["separate+loaded"],
        })
    };
    let one = write_dossier(
        &root,
        "presence-1",
        &base(
            "Presence, 1 connection (demo)",
            "presence-demo-steps.sources.json",
            "presence-1.report.json",
        ),
    );
    std::fs::write(
        one.join("annotations.json"),
        serde_json::to_vec(&json!({"annotations": [{
            "design": "separate+loaded", "scenario": "manual", "step": 3,
            "text": "The read of the close handler is stale here.", "author": "analyst"
        }]}))
        .unwrap(),
    )
    .unwrap();
    write_dossier(
        &root,
        "presence-2",
        &base(
            "Presence, 2 connections (demo)",
            "presence-demo.sources.json",
            "presence-2.report.json",
        ),
    );
    write_dossier(
        &root,
        "mismatch",
        &base(
            "Sources and report differ",
            "presence-demo.sources.json",
            "presence-1.report.json",
        ),
    );
    // Not a dossier: no dossier.json.
    std::fs::create_dir_all(root.join("notes")).unwrap();
    root
}

fn serve(dossiers: Option<PathBuf>, name: &str) -> Handle {
    start(Config {
        addr: "127.0.0.1:0".into(),
        data_dir: temp_dir(&format!("{name}-data")),
        jobs: 1,
        max_queued: 8,
        dossiers,
    })
    .unwrap()
}

struct Resp {
    status: u16,
    body: Vec<u8>,
}

impl Resp {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&self.body)))
    }
}

fn get_with_host(h: &Handle, path: &str, host: &str) -> Resp {
    let mut s = TcpStream::connect(h.addr).unwrap();
    write!(
        s,
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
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
    Resp { status, body }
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
    get_with_host(h, path, &h.addr.to_string())
}

fn report_fixture(name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(Path::new(FIXTURES).join(name)).unwrap()).unwrap()
}

#[test]
fn without_dossiers_the_list_is_empty() {
    let h = serve(None, "dossiers-none");
    let r = get(&h, "/api/dossiers");
    assert_eq!(r.status, 200);
    assert_eq!(r.json(), json!({"configured": false, "dossiers": []}));
    assert_eq!(get(&h, "/api/dossiers/presence-1").status, 404);
    h.shutdown();
}

#[test]
fn the_list_names_each_dossier_and_its_latest_report() {
    let h = serve(Some(dossiers("dossiers-list")), "dossiers-list");
    let r = get(&h, "/api/dossiers");
    assert_eq!(r.status, 200);
    let v = r.json();
    assert_eq!(v["configured"], true);
    let ids: Vec<&str> = v["dossiers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["mismatch", "presence-1", "presence-2"]);
    let two = &v["dossiers"][2];
    assert_eq!(two["title"], "Presence, 2 connections (demo)");
    assert_eq!(two["codebase"], "demo-code");
    assert_eq!(two["revision"], "v1");
    assert_eq!(two["reports"], 1);
    assert_eq!(two["latest"]["id"], "presence-2");
    assert_eq!(
        two["latest"]["created_at"],
        report_fixture("presence-2.report.json")["identity"]["created_at"]
    );
    h.shutdown();
}

#[test]
fn a_dossier_lists_its_reports_and_whether_they_cite_its_sources() {
    let h = serve(Some(dossiers("dossiers-get")), "dossiers-get");
    let v = get(&h, "/api/dossiers/presence-2").json();
    assert_eq!(v["id"], "presence-2");
    assert_eq!(v["recommended"], json!(["separate+loaded"]));
    assert_eq!(v["repositories"], json!(["demo-framework"]));
    assert_eq!(v["sources"]["commit"], "v1");
    let r = &v["reports"][0];
    assert_eq!(r["id"], "presence-2");
    assert_eq!(r["schema"], 1);
    assert_eq!(r["sketch"], "presence");
    assert_eq!(r["designs"], 48);
    assert_eq!(r["scenarios"], 5);
    assert_eq!(r["reference"], "heartbeat_write_before_close");
    assert_eq!(r["sets"].as_array().unwrap().len(), 3);
    assert_eq!(r["sources_match"], true);
    let m = get(&h, "/api/dossiers/mismatch").json();
    assert_eq!(m["reports"][0]["sources_match"], false);
    h.shutdown();
}

#[test]
fn a_report_is_served_as_the_engine_wrote_it() {
    let h = serve(Some(dossiers("dossiers-report")), "dossiers-report");
    for (d, f) in [
        ("presence-1", "presence-1.report.json"),
        ("presence-2", "presence-2.report.json"),
    ] {
        let r = get(
            &h,
            &format!(
                "/api/dossiers/{d}/reports/{}",
                f.trim_end_matches(".report.json")
            ),
        );
        assert_eq!(r.status, 200);
        assert_eq!(r.body, std::fs::read(Path::new(FIXTURES).join(f)).unwrap());
    }
    // Only the reports a dossier declares, by id: never a path.
    for bad in [
        "/api/dossiers/presence-1/reports/presence-2",
        "/api/dossiers/presence-1/reports/..%2F..%2Fdossier",
        "/api/dossiers/presence-1/reports/..%2Fpresence-2%2Fdossier.json",
        "/api/dossiers/..%2Fpresence-1/reports/presence-1",
        "/api/dossiers/notes",
    ] {
        assert_eq!(get(&h, bad).status, 404, "{bad}");
    }
    h.shutdown();
}

fn squeeze(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn every_citation_reads_its_lines_at_its_revision() {
    let h = serve(Some(dossiers("dossiers-excerpt")), "dossiers-excerpt");
    let report = report_fixture("presence-2.report.json");
    let cites = report["citations"].as_array().unwrap();
    assert!(cites.len() > 10);
    let mut named = 0;
    for c in cites {
        let id = c["id"].as_str().unwrap();
        let r = get(
            &h,
            &format!("/api/dossiers/presence-2/excerpt?citation={id}&report=presence-2"),
        );
        assert_eq!(r.status, 200, "{id}: {}", String::from_utf8_lossy(&r.body));
        let v = r.json();
        assert_eq!(v["citation"], *c, "{id}");
        assert_eq!(v["check"]["ok"], true, "{id}: {}", v["check"]["detail"]);
        assert_eq!(v["state"], "found", "{id}");
        let first = v["first"].as_u64().unwrap();
        let (from, to) = (
            v["highlight"]["from"].as_u64().unwrap(),
            v["highlight"]["to"].as_u64().unwrap(),
        );
        let lines: Vec<&str> = v["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l.as_str().unwrap())
            .collect();
        assert!(from >= first && (to - first) < lines.len() as u64, "{id}");
        let cited = lines[(from - first) as usize..=(to - first) as usize].join("\n");
        let quote = squeeze(v["quote"].as_str().unwrap());
        assert!(squeeze(&cited).contains(&quote), "{id}: {cited}");
        assert!(from - first <= 3);
        if v["repository"] == "demo-framework" {
            named += 1;
            assert_eq!(v["revision"], "v2");
        } else {
            assert_eq!(v["repository"], Value::Null);
            assert_eq!(v["revision"], "v1");
        }
        assert_eq!(v["language"], "typescript");
    }
    assert!(named > 0, "a citation of a named repository");
    h.shutdown();
}

#[test]
fn an_unknown_citation_is_refused() {
    let h = serve(Some(dossiers("dossiers-refuse")), "dossiers-refuse");
    for (path, code) in [
        ("/api/dossiers/presence-2/excerpt", 400),
        (
            "/api/dossiers/presence-2/excerpt?citation=step.close.read/99",
            404,
        ),
        (
            "/api/dossiers/presence-2/excerpt?citation=step.nothing/0",
            404,
        ),
        // A citation's index is written one way only.
        (
            "/api/dossiers/presence-2/excerpt?citation=step.close.read/00",
            404,
        ),
        (
            "/api/dossiers/presence-2/excerpt?citation=step.close.read/%2B0",
            404,
        ),
        (
            "/api/dossiers/presence-2/excerpt?citation=src%2Fhub.ts",
            404,
        ),
        (
            "/api/dossiers/presence-2/excerpt?citation=..%2F..%2Fsrc%2Fhub.ts/0",
            404,
        ),
        // The report's citations are not those of the dossier's sources.
        (
            "/api/dossiers/mismatch/excerpt?citation=step.close.read/0&report=presence-1",
            409,
        ),
        (
            "/api/dossiers/presence-2/excerpt?citation=step.close.read/0&report=nothing",
            404,
        ),
    ] {
        assert_eq!(get(&h, path).status, code, "{path}");
    }
    h.shutdown();
}

#[test]
fn annotations_are_read_from_the_dossier() {
    let root = dossiers("dossiers-annotations");
    let h = serve(Some(root.clone()), "dossiers-annotations");
    let v = get(&h, "/api/dossiers/presence-1/annotations").json();
    assert_eq!(v["annotations"][0]["step"], 3);
    assert_eq!(v["annotations"][0]["author"], "analyst");
    // Declared but not written yet: none.
    assert_eq!(
        get(&h, "/api/dossiers/presence-2/annotations").json(),
        json!({"annotations": []})
    );
    std::fs::write(
        root.join("presence-2").join("annotations.json"),
        r#"{"annotations": [{"design": "x", "step": 1}]}"#,
    )
    .unwrap();
    assert_eq!(get(&h, "/api/dossiers/presence-2/annotations").status, 500);
    h.shutdown();
}

#[test]
fn the_api_keeps_the_host_guard() {
    let h = serve(Some(dossiers("dossiers-host")), "dossiers-host");
    let port = h.addr.port();
    assert_eq!(
        get_with_host(&h, "/api/dossiers", &format!("evil.example:{port}")).status,
        421
    );
    assert_eq!(
        get_with_host(&h, "/api/dossiers", &format!("localhost:{port}")).status,
        200
    );
    h.shutdown();
}
