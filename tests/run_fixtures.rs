//! What the API of the runs answers, recorded for the web interface's tests
//! (`tests/fixtures/run/`): one run per case the interface shows.
//!
//! Each file maps a request's path to its answer, as `keel serve` gives it; only the dates
//! and the durations are replaced by constants. This test runs the same requests again and
//! compares; set `KEEL_UPDATE_FIXTURES=1` to write the files again.

use keel::catalog::scenario;
use keel::server::{Config, Handle, start};
use keel::sim::config::{Window, Workload, preset};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const DIR: &str = "tests/fixtures/run";
/// 2026-12-22 08:00:00 UTC, the date of every run and decision of the fixtures.
const DATE: u64 = 1_797_926_400;
const ELAPSED_MS: u64 = 3600;

fn call(h: &Handle, method: &str, path: &str, body: &str) -> (u16, Value) {
    let mut s = TcpStream::connect(h.addr).unwrap();
    write!(
        s,
        "{method} {path} HTTP/1.0\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        h.addr,
        body.len()
    )
    .unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).unwrap();
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let body = serde_json::from_slice(&raw[split + 4..])
        .unwrap_or_else(|e| panic!("{method} {path}: {e}\n{head}"));
    (head[9..12].parse().unwrap(), body)
}

fn get(h: &Handle, path: &str) -> Value {
    let (status, v) = call(h, "GET", path, "");
    assert_eq!(status, 200, "{path}: {v}");
    v
}

fn post(h: &Handle, path: &str, body: &Value) -> Value {
    let (status, v) = call(h, "POST", path, &body.to_string());
    assert!(status < 300, "{path}: {status} {v}");
    v
}

fn submit(h: &Handle, request: &Value) -> String {
    post(h, "/runs", request)["id"].as_str().unwrap().into()
}

fn wait(h: &Handle, id: &str) -> Value {
    let started = Instant::now();
    loop {
        let run = get(h, &format!("/runs/{id}"));
        if !matches!(run["status"].as_str(), Some("queued" | "running")) {
            return run;
        }
        assert!(started.elapsed() < Duration::from_secs(300), "{id} hangs");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// An id in a path, as the interface's `encodeURIComponent` writes it.
fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// Replaces what changes from one run to the next: the dates and the durations.
fn stable(v: &mut Value) {
    match v {
        Value::Object(m) => {
            for (k, x) in m.iter_mut() {
                match k.as_str() {
                    "created_at_unix_s" | "recorded_at_unix_s" => *x = json!(DATE),
                    "elapsed_ms" if !x.is_null() => *x = json!(ELAPSED_MS),
                    _ => stable(x),
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(stable),
        _ => {}
    }
}

/// Equal, a float up to the last digits: `sqrt` and the divisions are exact, but a
/// platform's math library may not be.
fn same(a: &Value, b: &Value, path: &str) -> Result<(), String> {
    const TOLERANCE: f64 = 1e-9;
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            let (kx, ky): (Vec<_>, Vec<_>) = (x.keys().collect(), y.keys().collect());
            if kx != ky {
                return Err(format!("{path}: keys {kx:?} against {ky:?}"));
            }
            x.iter()
                .try_for_each(|(k, v)| same(v, &y[k], &format!("{path}.{k}")))
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => x
            .iter()
            .zip(y)
            .enumerate()
            .try_for_each(|(i, (v, w))| same(v, w, &format!("{path}[{i}]"))),
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (x.as_f64().unwrap(), y.as_f64().unwrap());
            if (x - y).abs() <= TOLERANCE * x.abs().max(y.abs()) {
                Ok(())
            } else {
                Err(format!("{path}: {x} against {y}"))
            }
        }
        _ if a == b => Ok(()),
        _ => Err(format!("{path}: {a} against {b}")),
    }
}

/// A short workload of a preset: one outage of the broker, and acknowledgements lost at
/// random so that the repetitions differ. Constant arrivals and service times: no result
/// depends on a platform's `ln`.
fn short(name: &str) -> Workload {
    let mut w = preset(name).unwrap();
    w.duration_s = 40.0;
    w.drain_s = 20.0;
    w.failures.broker_outages = vec![Window {
        start_s: 10.0,
        end_s: 20.0,
    }];
    w.failures.relay_ack_loss_probability = 0.05;
    w.repetitions = 2;
    w
}

fn problem(name: &str) -> Value {
    serde_json::to_value(scenario(name).unwrap()).unwrap()
}

/// What the interface asks of a run's candidates: the first page, the next one, a filter.
const PAGES: [&str; 3] = [
    "verdict=&q=&offset=0&limit=50",
    "verdict=&q=&offset=50&limit=50",
    "verdict=REJECTED&q=LIV-01&offset=0&limit=50",
];

type Answers = BTreeMap<String, Value>;

/// The answers about a finished run: the run and its candidates.
fn answers(h: &Handle, id: &str, pages: &[&str], candidates: &[&str]) -> Answers {
    let of_run = std::iter::once(format!("/runs/{id}"));
    let of_pages = pages.iter().map(|p| format!("/runs/{id}/candidates?{p}"));
    let of_candidates = candidates
        .iter()
        .map(|c| format!("/runs/{id}/candidates/{}", enc(c)));
    of_run
        .chain(of_pages)
        .chain(of_candidates)
        .map(|path| (path.clone(), get(h, &path)))
        .collect()
}

/// The example of the first group of rejections by a property.
fn rejected_by(run: &Value, property: &str) -> String {
    run["results"]["synthesis"]["rejections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["property"] == property)
        .unwrap_or_else(|| panic!("no candidate rejected by {property}"))["example"]["protocol"]["id"]
        .as_str()
        .unwrap()
        .into()
}

fn verdicts(run: &Value) -> &Value {
    &run["results"]["synthesis"]["counts"]
}

/// A design a decision can choose: on the frontier, or dominated.
fn pick(run: &Value, frontier: bool) -> Value {
    run["choosable"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["frontier"] == json!(frontier))
        .unwrap_or_else(|| panic!("no design with frontier = {frontier}"))["id"]
        .clone()
}

/// What Keel answers to what the interface sends, by case: the status and the body. The
/// decisions are on `compared`, a run with a simulation.
fn posts(h: &Handle, bundle: Value, compared: &str) -> Answers {
    let valid = problem("db-first");
    let mut invalid = valid.clone();
    invalid["domain"]["quantities"] = json!([60, 0]);
    invalid["domain"]["keys"] = json!([0, 1, 2]);
    let mut misspelt = valid.clone();
    misspelt["capabilities"]["durable_broker_log"] = json!("maybe");
    let mut edited = bundle;
    edited["request"]["problem"]["name"] = json!("Another problem");
    let run = get(h, &format!("/runs/{compared}"));
    let decisions = format!("/runs/{compared}/decisions");
    let decision = json!({
        "chosen": pick(&run, true),
        "rationale": "Bounded storage.",
        "rejected": [{"id": pick(&run, false), "rationale": "Keeps every record."}],
        "unresolved": ["Retention", "Alerts"],
        "decided_by": "Board",
    });
    let unexplained = json!({
        "chosen": pick(&run, false),
        "rationale": "Simple",
        "rejected": [],
        "unresolved": [],
        "decided_by": null,
    });
    [
        ("a valid problem", "/problems", &valid),
        ("an invalid problem", "/problems", &invalid),
        ("not a problem", "/problems", &misspelt),
        ("an invalid run", "/runs", &json!({ "problem": invalid })),
        ("an edited bundle", "/runs/import", &edited),
        ("a decision", decisions.as_str(), &decision),
        ("a refused decision", decisions.as_str(), &unexplained),
    ]
    .into_iter()
    .map(|(case, path, body)| {
        let (status, answer) = call(h, "POST", path, &body.to_string());
        (case.into(), json!({ "status": status, "body": answer }))
    })
    .collect()
}

/// Every fixture, by its file's name: the runs, in the order of their ids.
fn record() -> BTreeMap<String, Answers> {
    let dir = std::env::temp_dir().join(format!("keel-run-fixtures-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let h = start(Config {
        addr: "127.0.0.1:0".into(),
        data_dir: dir.clone(),
        jobs: 1,
        max_queued: 16,
        dossiers: None,
    })
    .unwrap();
    let mut files = BTreeMap::new();

    // Verified designs, a ranked frontier, both sensitivities, a design not simulated, and a
    // decision. The run after it is cancelled while it waits: it never starts.
    let solutions = submit(
        &h,
        &json!({
            "problem": problem("db-first"),
            "workload": short("outage-benchmark"),
            "weights": [["peak_backlog", 2.0], ["peak_storage", 1.0]],
            "workload_sensitivity": true,
            "include": ["dual-write-db-first"],
        }),
    );
    let cancelled = submit(&h, &json!({"problem": problem("event-first")}));
    post(&h, &format!("/runs/{cancelled}/cancel"), &json!({}));
    let run = wait(&h, &solutions);
    assert_eq!(run["results"]["synthesis"]["outcome"], "solutions");
    post(
        &h,
        &format!("/runs/{solutions}/decisions"),
        &json!({
            "chosen": pick(&run, true),
            "rationale": "Bounded storage, and the relay is already operated.",
            "rejected": [{"id": pick(&run, false), "rationale": "Keeps every record forever."}],
            "unresolved": ["Retention window"],
            "decided_by": "review board",
        }),
    );
    let minimal = run["results"]["synthesis"]["minimal_verified"][0]["report"]["protocol"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let livelock = rejected_by(&run, "LIV-01");
    files.insert(
        "solutions".into(),
        answers(
            &h,
            &solutions,
            &PAGES,
            &[&minimal, "dual-write-db-first", &livelock],
        ),
    );
    let run = wait(&h, &cancelled);
    assert_eq!(run["status"], "cancelled");
    assert_eq!(run["results"]["partial"], true);
    files.insert("cancelled".into(), answers(&h, &cancelled, &[], &[]));

    // The arrivals take the whole capacity: the backlog never recovers.
    let mut saturated = short("saturated");
    saturated.repetitions = 1;
    saturated.failures.relay_ack_loss_probability = 0.0;
    let id = submit(
        &h,
        &json!({"problem": problem("db-first"), "workload": saturated}),
    );
    let run = wait(&h, &id);
    let infinite = run["results"]["comparison"]["designs"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| {
            d["simulation"]["summary"]["recovery_time"]["infinite_runs"]
                .as_u64()
                .is_some_and(|n| n > 0)
        });
    assert!(infinite, "no backlog that never recovers");
    files.insert("saturated".into(), answers(&h, &id, &[], &[]));
    let compared = id;

    // A capability nobody declared.
    let mut p = problem("db-first");
    p["capabilities"]["atomic_local_transaction"] = json!("unknown");
    p["capabilities"]["committed_change_history"] = json!("unknown");
    p["capabilities"]["durable_staging"] = json!("unknown");
    let id = submit(&h, &json!({ "problem": p }));
    let run = wait(&h, &id);
    assert_eq!(
        run["results"]["synthesis"]["outcome"],
        "conditional_only",
        "{}",
        verdicts(&run)
    );
    files.insert("conditional".into(), answers(&h, &id, &PAGES[..1], &[]));

    // No valid design: the constraints to relax.
    let no_solution = submit(&h, &json!({"problem": problem("broker-only-db-first")}));
    let run = wait(&h, &no_solution);
    let conflicts = &run["results"]["synthesis"]["conflicts"];
    assert!(!conflicts.as_array().unwrap().is_empty());
    files.insert("no-solution".into(), answers(&h, &no_solution, &[], &[]));

    // A hypothesis Keel does not model, not asserted: it cannot tell.
    let mut p = problem("db-first");
    p["assumes"]
        .as_array_mut()
        .unwrap()
        .retain(|a| a != "fair_progress");
    let id = submit(&h, &json!({ "problem": p }));
    let run = wait(&h, &id);
    assert!(
        verdicts(&run)["unknown"].as_u64() > Some(0),
        "{}",
        verdicts(&run)
    );
    files.insert(
        "unknown".into(),
        answers(
            &h,
            &id,
            &["verdict=UNKNOWN&q=&offset=0&limit=50"],
            &[&minimal],
        ),
    );

    // A state budget too small.
    let mut p = problem("db-first");
    p["limits"]["max_states"] = json!(60);
    let id = submit(&h, &json!({ "problem": p }));
    let run = wait(&h, &id);
    assert!(
        verdicts(&run)["inconclusive"].as_u64() > Some(0),
        "{}",
        verdicts(&run)
    );
    files.insert("inconclusive".into(), answers(&h, &id, &[], &[]));

    // A bundle run again: identical here, and different when another engine made it.
    let bundle = get(&h, &format!("/runs/{no_solution}/export?format=json"));
    let id = post(&h, "/runs/import", &bundle)["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(wait(&h, &id)["reproduction"]["identical"], true);
    files.insert("reproduced".into(), answers(&h, &id, &[], &[]));
    let mut other = bundle.clone();
    other["engine_version"] = json!("keel-core/0.1.0 model/1");
    let id = post(&h, "/runs/import", &other)["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(wait(&h, &id)["reproduction"]["identical"], false);
    files.insert("differs".into(), answers(&h, &id, &[], &[]));

    let shared = ["/meta", "/runs"].map(|p| (p.to_string(), get(&h, p)));
    files.insert("server".into(), BTreeMap::from(shared));
    // Last: a decision changes what `/runs` answers.
    files.insert("posts".into(), posts(&h, bundle, &compared));

    h.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
    for answers in files.values_mut() {
        answers.values_mut().for_each(stable);
    }
    files
}

/// One line per answer, so that a change shows which answers changed.
fn text(answers: &Answers) -> String {
    let lines: Vec<String> = answers
        .iter()
        .map(|(path, v)| format!("{}: {v}", json!(path)))
        .collect();
    format!("{{\n{}\n}}\n", lines.join(",\n"))
}

fn file(name: &str) -> PathBuf {
    Path::new(DIR).join(format!("{name}.json"))
}

#[test]
fn the_run_fixtures_are_what_keel_answers() {
    let recorded = record();
    if std::env::var_os("KEEL_UPDATE_FIXTURES").is_some() {
        std::fs::create_dir_all(DIR).unwrap();
        for (name, answers) in &recorded {
            std::fs::write(file(name), text(answers)).unwrap();
        }
    }
    let mut found: Vec<String> = std::fs::read_dir(DIR)
        .unwrap_or_else(|e| panic!("{DIR}: {e}"))
        .map(|f| {
            f.unwrap()
                .path()
                .file_stem()
                .unwrap()
                .to_str()
                .unwrap()
                .into()
        })
        .collect();
    found.sort();
    assert_eq!(found, recorded.keys().cloned().collect::<Vec<_>>());
    for (name, answers) in &recorded {
        let path = file(name);
        let written: Map<String, Value> =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let answers = Value::Object(answers.clone().into_iter().collect());
        same(&answers, &Value::Object(written), "").unwrap_or_else(|e| {
            panic!(
                "{} is not what Keel answers now: {e}\nSet KEEL_UPDATE_FIXTURES=1 to write it again.",
                path.display()
            )
        });
    }
}
