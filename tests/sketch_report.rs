//! The run report (`keel sketch --presence --report <file>`, schema 1).
//!
//! - The fixtures (`tests/fixtures/report/`) are what Keel writes for their command; set
//!   `KEEL_UPDATE_FIXTURES=1` to write them again.
//! - They follow the published schema (`schema/report.schema.json`).
//! - Their cells are the text matrix of the same command, CONDITIONAL included, and each
//!   counterexample is what `--export` gives for its cell.
//! - The text outputs of the presence sketch are those of the Keel before the report.

use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

const KEEL: &str = env!("CARGO_BIN_EXE_keel");
const DIR: &str = "tests/fixtures/report";

/// A fixture: its file and the command that writes it, without `--report`.
struct Fixture {
    file: &'static str,
    args: &'static [&'static str],
}

const FIXTURES: [Fixture; 2] = [
    // One connection, no source for either hypothesis: every value explored.
    Fixture {
        file: "presence-1.report.json",
        args: &[
            "sketch",
            "--presence",
            "--connections",
            "1",
            "--sources",
            "tests/fixtures/report/presence-demo-steps.sources.json",
        ],
    },
    // Two connections, the values chosen on the command line, the others for comparison;
    // a small state budget leaves some verdicts inconclusive.
    Fixture {
        file: "presence-2.report.json",
        args: &[
            "sketch",
            "--presence",
            "--connections",
            "2",
            "--sources",
            "tests/fixtures/report/presence-demo.sources.json",
            "--assume",
            "heartbeat_write_before_close",
            "--withdraw",
            "heartbeat_before_close",
            "--every-value",
            "--max-states",
            "5000",
        ],
    },
];

fn keel(args: &[&str]) -> String {
    let out = Command::new(KEEL).args(args).output().expect("keel runs");
    assert!(
        out.status.success(),
        "keel {}: {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("utf-8")
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("keel-report-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn read_json(path: &Path) -> Value {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Runs a fixture's command with `--report` to `out`: the text output and the report.
fn run(f: &Fixture, out: &Path) -> (String, Value) {
    let mut args: Vec<&str> = f.args.to_vec();
    let path = out.to_str().unwrap();
    args.extend(["--report", path]);
    let text = keel(&args);
    (text, read_json(out))
}

fn fixture(f: &Fixture) -> Value {
    read_json(&Path::new(DIR).join(f.file))
}

/// The report without what changes from one run to the next: when, by which build, and
/// the command (its `--report` path).
fn stable(mut r: Value) -> Value {
    let id = r["identity"].as_object_mut().unwrap();
    for k in ["keel_commit", "keel_version", "created_at", "command"] {
        id.remove(k);
    }
    r
}

/// The verdict tables of a text output, as it writes them: each from its `design` line to
/// the blank line after it, after the line that says which values of the hypotheses it is
/// under. The web interface's tests compare what it shows to them.
fn table_text(text: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    let mut header = "";
    for l in text.lines() {
        if l.starts_with("Presence sketch, ") {
            header = l;
        }
        if l.starts_with("design ") {
            inside = true;
            out.push_str(header.trim_end());
            out.push('\n');
        }
        if inside {
            out.push_str(l.trim_end());
            out.push('\n');
            if l.trim().is_empty() {
                inside = false;
            }
        }
    }
    out
}

/// `presence-1.report.json` -> `presence-1.tables.txt`.
fn tables_file(f: &Fixture) -> PathBuf {
    Path::new(DIR).join(f.file.replace(".report.json", ".tables.txt"))
}

#[test]
fn the_fixtures_are_what_keel_writes() {
    let update = std::env::var_os("KEEL_UPDATE_FIXTURES").is_some();
    let dir = temp_dir("fixtures");
    for f in &FIXTURES {
        let out = if update {
            Path::new(DIR).join(f.file)
        } else {
            dir.join(f.file)
        };
        let (text, written) = run(f, &out);
        if update {
            std::fs::write(tables_file(f), table_text(&text)).unwrap();
        } else {
            assert!(
                stable(written) == stable(fixture(f)),
                "{} differs from what keel writes now: run the tests with KEEL_UPDATE_FIXTURES=1 and review the change",
                f.file
            );
            let tables = std::fs::read_to_string(tables_file(f)).unwrap();
            assert!(
                tables.replace("\r\n", "\n") == table_text(&text),
                "{} differs from the tables keel writes now",
                tables_file(f).display()
            );
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

// ------------------------------------------------------------------ the schema

/// A small validator for the subset of JSON Schema the report's schema uses: `type`,
/// `const`, `enum`, `properties`, `required`, `additionalProperties`, `items`, `minimum`,
/// `oneOf` and local `$ref`.
fn validate(schema: &Value, root: &Value, v: &Value, at: &str, errors: &mut Vec<String>) {
    if let Some(r) = schema.get("$ref").and_then(Value::as_str) {
        let name = r.strip_prefix("#/definitions/").expect("a local $ref");
        return validate(&root["definitions"][name], root, v, at, errors);
    }
    if let Some(options) = schema.get("oneOf").and_then(Value::as_array) {
        let ok = options
            .iter()
            .filter(|o| {
                let mut e = Vec::new();
                validate(o, root, v, at, &mut e);
                e.is_empty()
            })
            .count();
        if ok != 1 {
            errors.push(format!("{at}: {ok} of the oneOf options match"));
        }
        return;
    }
    if let Some(c) = schema.get("const")
        && v != c
    {
        errors.push(format!("{at}: {v} is not {c}"));
    }
    if let Some(e) = schema.get("enum").and_then(Value::as_array)
        && !e.contains(v)
    {
        errors.push(format!("{at}: {v} is not one of {e:?}"));
    }
    if let Some(t) = schema.get("type") {
        let types: Vec<&str> = match t {
            Value::String(s) => vec![s.as_str()],
            Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
            _ => panic!("type"),
        };
        let is = |t: &str| match t {
            "object" => v.is_object(),
            "array" => v.is_array(),
            "string" => v.is_string(),
            "boolean" => v.is_boolean(),
            "null" => v.is_null(),
            "integer" => v.is_u64() || v.is_i64(),
            "number" => v.is_number(),
            other => panic!("type {other}"),
        };
        if !types.iter().any(|t| is(t)) {
            errors.push(format!("{at}: expected {types:?}, found {v}"));
            return;
        }
    }
    if let (Some(min), Some(n)) = (schema.get("minimum").and_then(Value::as_i64), v.as_i64())
        && n < min
    {
        errors.push(format!("{at}: {n} < {min}"));
    }
    if let Some(o) = v.as_object() {
        let props = schema.get("properties").and_then(Value::as_object);
        for k in schema
            .get("required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let k = k.as_str().unwrap();
            if !o.contains_key(k) {
                errors.push(format!("{at}: missing {k}"));
            }
        }
        for (k, x) in o {
            match props.and_then(|p| p.get(k)) {
                Some(s) => validate(s, root, x, &format!("{at}.{k}"), errors),
                None => match schema.get("additionalProperties") {
                    Some(Value::Bool(false)) => {
                        errors.push(format!("{at}: unexpected property {k}"));
                    }
                    Some(s @ Value::Object(_)) => {
                        validate(s, root, x, &format!("{at}.{k}"), errors);
                    }
                    _ => {}
                },
            }
        }
    }
    if let (Some(items), Some(a)) = (schema.get("items"), v.as_array()) {
        for (i, x) in a.iter().enumerate() {
            validate(items, root, x, &format!("{at}[{i}]"), errors);
        }
    }
}

fn schema() -> Value {
    serde_json::from_str(keel::sketch_report::SCHEMA_JSON).expect("the schema is JSON")
}

#[test]
fn the_fixtures_follow_the_published_schema() {
    let s = schema();
    for f in &FIXTURES {
        let mut errors = Vec::new();
        validate(&s, &s, &fixture(f), "$", &mut errors);
        assert!(
            errors.is_empty(),
            "{}:\n{}",
            f.file,
            errors[..errors.len().min(20)].join("\n")
        );
    }
}

#[test]
fn the_validator_catches_a_field_the_schema_does_not_have() {
    let s = schema();
    let mut r = fixture(&FIXTURES[0]);
    r["identity"]
        .as_object_mut()
        .unwrap()
        .insert("heartbeat_before_close".into(), Value::Bool(true));
    r["sets"][0]["cells"][0]["verdict"] = Value::String("CONDITIONAL".into());
    let mut errors = Vec::new();
    validate(&s, &s, &r, "$", &mut errors);
    assert_eq!(errors.len(), 2, "{errors:#?}");
}

#[test]
fn keel_schema_report_prints_the_published_schema() {
    let printed = keel(&["schema", "report"]);
    let file = std::fs::read_to_string("schema/report.schema.json").unwrap();
    assert_eq!(printed.replace("\r\n", "\n"), file.replace("\r\n", "\n"));
    let s: Value = serde_json::from_str(&printed).unwrap();
    assert_eq!(s["properties"]["schema"]["const"], 1);
}

// --------------------------------------------- faithful to the CLI (A1)

/// The verdict tables of a text output, in order: each row's code and its verdict per
/// column, by the column's name.
/// A verdict table: each row's code, and its verdict by column.
type Table = Vec<(String, Vec<(String, String)>)>;

fn tables(text: &str) -> Vec<Table> {
    let mut out = Vec::new();
    let mut lines = text.lines();
    while let Some(l) = lines.next() {
        if !l.starts_with("design ") {
            continue;
        }
        let columns: Vec<String> = l.split_whitespace().skip(1).map(String::from).collect();
        let mut rows = Vec::new();
        for row in lines.by_ref() {
            if row.trim().is_empty() {
                break;
            }
            let mut words = row.split_whitespace();
            let code = words.next().unwrap().to_string();
            let cells = columns
                .iter()
                .cloned()
                .zip(words.map(|w| {
                    match w {
                        "holds" => "HOLDS",
                        "FAILS" => "FAILS",
                        "CONDITIONAL" => "CONDITIONAL",
                        "inconclusive" => "INCONCLUSIVE",
                        other => panic!("verdict {other}"),
                    }
                    .to_string()
                }))
                .collect();
            rows.push((code, cells));
        }
        out.push(rows);
    }
    out
}

/// `(design, scenario) -> verdict` of a list of cells or verdicts, sorted.
fn by_cell(cells: &Value) -> Vec<((String, String), String)> {
    let mut out: Vec<_> = cells
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                (
                    c["design"].as_str().unwrap().to_string(),
                    c["scenario"].as_str().unwrap().to_string(),
                ),
                c["verdict"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    out.sort();
    out
}

fn table_cells(t: &[(String, Vec<(String, String)>)]) -> Vec<((String, String), String)> {
    let mut out: Vec<_> = t
        .iter()
        .flat_map(|(code, cells)| {
            cells
                .iter()
                .map(move |(col, v)| ((code.clone(), col.clone()), v.clone()))
        })
        .collect();
    out.sort();
    out
}

#[test]
fn each_cell_is_the_text_matrix_of_the_same_command() {
    let dir = temp_dir("a1");
    for f in &FIXTURES {
        let (text, r) = run(f, &dir.join(f.file));
        let tables = tables(&text);
        let sets = r["sets"].as_array().unwrap();
        let in_play: Vec<&Value> = sets.iter().filter(|s| s["role"] != "compared").collect();
        let compared: Vec<&Value> = sets.iter().filter(|s| s["role"] == "compared").collect();
        // Several sets in play: first the table over them, then one per set.
        let (overall, per_set) = if in_play.len() > 1 {
            (Some(&tables[0]), &tables[1..])
        } else {
            (None, &tables[..])
        };
        assert_eq!(per_set.len(), in_play.len() + compared.len(), "{}", f.file);
        let expected = overall.unwrap_or(&per_set[0]);
        assert_eq!(table_cells(expected).len(), 240);
        assert!(
            by_cell(&r["verdicts"]) == table_cells(expected),
            "{}: the verdicts differ from the text",
            f.file
        );
        for (s, t) in in_play.iter().chain(&compared).zip(per_set) {
            assert!(
                by_cell(&s["cells"]) == table_cells(t),
                "{}: set {} differs from its text matrix",
                f.file,
                s["id"]
            );
        }
        // The CONDITIONAL verdicts are exactly those the text counts.
        let conditional = r["verdicts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["verdict"] == "CONDITIONAL")
            .count();
        if in_play.len() > 1 {
            assert!(
                text.contains(&format!("CONDITIONAL: {conditional} of 240 verdicts")),
                "{}",
                f.file
            );
            assert!(conditional > 0, "the fixture shows CONDITIONAL verdicts");
        } else {
            assert_eq!(conditional, 0);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The flags that give a set's values on the command line.
fn value_flags(set: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for (k, v) in set["values"].as_object().unwrap() {
        out.push(if v.as_bool().unwrap() {
            "--assume".to_string()
        } else {
            "--withdraw".to_string()
        });
        out.push(k.clone());
    }
    out
}

#[test]
fn each_counterexample_is_the_export_of_its_cell() {
    for f in &FIXTURES {
        let r = fixture(f);
        let connections = f.args[3];
        let sources = f.args[5];
        let max_states = f
            .args
            .iter()
            .position(|a| *a == "--max-states")
            .map(|i| f.args[i + 1]);
        let sets = r["sets"].as_array().unwrap();
        let mut seen = 0;
        for cx in r["counterexamples"].as_array().unwrap() {
            let set = sets.iter().find(|s| s["id"] == cx["set"]).unwrap();
            let scenario = cx["scenario"].as_str().unwrap();
            let mut args: Vec<String> = [
                "sketch",
                "--presence",
                "--connections",
                connections,
                "--sources",
                sources,
                "--design",
                cx["design"].as_str().unwrap(),
                "--export",
            ]
            .map(String::from)
            .to_vec();
            if let Some(n) = max_states {
                args.extend(["--max-states".into(), n.into()]);
            }
            args.extend(value_flags(set));
            let property = match scenario.strip_prefix("conv/") {
                Some("none") => "converge",
                Some(faults) => {
                    args.extend(["--faults".into(), faults.replace('+', ",")]);
                    "converge"
                }
                None => {
                    args.push("--manual".into());
                    "manual"
                }
            };
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let exports: Value = serde_json::from_str(&keel(&args)).unwrap();
            let export = exports
                .as_array()
                .unwrap()
                .iter()
                .find(|e| e["property"] == property)
                .unwrap_or_else(|| panic!("no {property} export for {cx}"));
            assert_eq!(&cx["export"], export, "{}: {}", f.file, cx["id"]);
            seen += 1;
        }
        assert!(seen > 100, "{}: {seen} counterexamples", f.file);
    }
}

#[test]
fn each_failing_cell_has_its_counterexample_and_no_other_has_one() {
    for f in &FIXTURES {
        let r = fixture(f);
        let ids: Vec<&str> = r["counterexamples"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["id"].as_str().unwrap())
            .collect();
        for s in r["sets"].as_array().unwrap() {
            for c in s["cells"].as_array().unwrap() {
                let cx = c.get("counterexample").and_then(Value::as_str);
                assert_eq!(c["verdict"] == "FAILS", cx.is_some(), "{c}");
                if let Some(id) = cx {
                    assert!(ids.contains(&id));
                    let steps = c["steps"].as_u64().unwrap();
                    let found = r["counterexamples"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|x| x["id"] == id)
                        .unwrap();
                    assert_eq!(
                        found["export"]["steps"].as_array().unwrap().len() as u64,
                        steps
                    );
                    assert_eq!(found["set"], s["id"]);
                }
            }
        }
    }
}

#[test]
fn every_kind_of_verdict_shows_in_the_fixtures() {
    let mut kinds: Vec<String> = Vec::new();
    for f in &FIXTURES {
        let r = fixture(f);
        for c in r["verdicts"].as_array().unwrap() {
            let v = c["verdict"].as_str().unwrap().to_string();
            if !kinds.contains(&v) {
                kinds.push(v);
            }
        }
    }
    kinds.sort();
    assert_eq!(kinds, ["CONDITIONAL", "FAILS", "HOLDS", "INCONCLUSIVE"]);
    // One reference set, values compared with it, and a report with none.
    let two = fixture(&FIXTURES[1]);
    assert_eq!(two["reference"], "heartbeat_write_before_close");
    assert_eq!(fixture(&FIXTURES[0])["reference"], Value::Null);
}

/// A step's fields say what its state string says.
#[test]
fn the_fields_of_a_step_are_its_state() {
    for f in &FIXTURES {
        let r = fixture(f);
        for cx in r["counterexamples"].as_array().unwrap() {
            let e = &cx["export"];
            let steps = e["steps"].as_array().unwrap().iter();
            for s in steps.chain(
                e.get("cycle")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten(),
            ) {
                let fields: Vec<(&str, &str)> = s["fields"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|x| (x["name"].as_str().unwrap(), x["value"].as_str().unwrap()))
                    .collect();
                let get = |n: &str| fields.iter().find(|(k, _)| *k == n).map(|(_, v)| *v);
                let mut line = format!("row {}", get("row").unwrap());
                if let Some(v) = get("row version") {
                    line.push_str(&format!(" ({v} version)"));
                }
                let entries: Vec<String> = fields
                    .iter()
                    .filter_map(|(k, v)| k.strip_prefix("registry ").map(|c| format!("{c} {v}")))
                    .collect();
                line.push_str(&format!(
                    " | registry: {} | connected: {}",
                    entries.join(", "),
                    get("connected").unwrap()
                ));
                assert_eq!(s["state"].as_str().unwrap(), line);
            }
            assert_eq!(cx["expected"][0]["name"], "row");
        }
    }
}

#[test]
fn the_hypotheses_and_citations_are_named_by_key_and_id() {
    let r = fixture(&FIXTURES[1]);
    let ids: Vec<&str> = r["citations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&"step.close.read/1"), "{ids:?}");
    assert!(ids.contains(&"contradicted_by.heartbeat_before_close/0"));
    let h = r["hypotheses"].as_array().unwrap();
    assert_eq!(h[0]["key"], "heartbeat_write_before_close");
    assert_eq!(h[0]["support"], "supported");
    assert_eq!(h[0]["use"], "assumed");
    assert_eq!(h[0]["chosen"], true);
    assert_eq!(
        h[0]["citations"][0],
        "assumes.heartbeat_write_before_close/0"
    );
    assert_eq!(h[1]["support"], "contradicted");
    assert_eq!(h[1]["implies"][0], "heartbeat_write_before_close");
    for c in h.iter().flat_map(|h| h["citations"].as_array().unwrap()) {
        assert!(ids.contains(&c.as_str().unwrap()));
    }
    // No field of the report is proper to one sketch: the hypotheses are named by key
    // only where they are listed, in the sets' values and in rests_on.
    let mut identity = r["identity"].clone();
    identity.as_object_mut().unwrap().remove("command");
    let text = serde_json::to_string(&identity).unwrap();
    assert!(!text.contains("heartbeat"));
    for c in r["sets"][0]["cells"].as_array().unwrap() {
        assert!(
            c.as_object()
                .unwrap()
                .keys()
                .all(|k| !k.contains("heartbeat"))
        );
    }
    let one = fixture(&FIXTURES[0]);
    assert_eq!(one["hypotheses"][0]["use"], "both_ways");
    assert_eq!(one["sets"].as_array().unwrap().len(), 3);
    assert!(
        one["identity"]["sketch_digest"]
            .as_str()
            .unwrap()
            .starts_with("sha256:")
    );
}

#[test]
fn a_report_needs_the_whole_matrix() {
    for extra in [
        &["--design", "separate+loaded"][..],
        &["--manual"],
        &["--faults", "lapse"],
    ] {
        let mut args = vec!["sketch", "--presence", "--connections", "1"];
        args.extend_from_slice(extra);
        args.extend(["--report", "unused.json"]);
        let out = Command::new(KEEL).args(&args).output().unwrap();
        assert!(!out.status.success(), "{args:?}");
        assert!(!Path::new("unused.json").exists());
    }
    let out = Command::new(KEEL)
        .args(["sketch", "--presence", "--every-value", "--json"])
        .output()
        .unwrap();
    assert!(!out.status.success());
}

// ------------------------------------------------------------- non-regression

/// SHA-256 of the text output of the presence sketch for some commands, as the Keel
/// before the run report (5778f39) wrote them. `--report` and `--every-value` are new;
/// without them nothing changes.
const OUTPUTS: [(&str, &str); 10] = [
    (
        "sketch --presence --connections 1",
        "ef026a3da915d90233a84c34c7a54b83a32068a7e43f8a81343e958f5a05b7c2",
    ),
    (
        "sketch --presence --connections 1 --sources tests/fixtures/report/presence-demo-steps.sources.json",
        "97530e77a256c7a51f4873a6d71f318cfa5d81c389c439fd70f7258ce5bd961b",
    ),
    (
        "sketch --presence --connections 1 --sources tests/fixtures/report/presence-demo.sources.json",
        "b0fa0c4aff3154f303cc2247cb3778f141e3ea2125ac436cdd77afd602d24463",
    ),
    (
        "sketch --presence --connections 1 --json",
        "6b8a26d634a49241cbf038f73a6ffcec5bf931bccde6697fdba000863a0f8083",
    ),
    (
        "sketch --presence --connections 1 --design separate+loaded+hb --faults lapse",
        "896e1c06bf4738bfe13be9a529e745329998ef1e1ca1aab25bad96e70cb42755",
    ),
    (
        "sketch --presence --connections 2 --design separate+loaded --manual --sources tests/fixtures/report/presence-demo.sources.json",
        "efec9c05753e547cccb56cc91130908007f2f0a02d81873939210b776c55f524",
    ),
    (
        "sketch --presence --connections 2 --design atomic+versioned+tomb --every-end --assume heartbeat_before_close",
        "800c24569e426df7a73fc82474acd5dbc552e8e24dd13758c90bc6a93d903b47",
    ),
    (
        "sketch --presence --connections 2 --max-states 5000 --assume heartbeat_write_before_close --withdraw heartbeat_before_close",
        "7fb6bfccefac6c55729a5d324ccc6f21849cff3d6a1cdeb6a17f2b8eaff0ac19",
    ),
    (
        "sketch --presence --connections 2 --max-states 5000 --assume heartbeat_write_before_close --withdraw heartbeat_before_close --json",
        "94624d0230d8c07469762d1b5f14a611a09ca7550565195df5fa143c79eb2c15",
    ),
    (
        "sketch --presence --connections 1 --design separate+loaded --json",
        "bcc7b82f23a3b43e2f8d15ceda28c690fc1ff843fe2ef127b9bc20602294c273",
    ),
];

#[test]
fn the_text_outputs_are_unchanged() {
    for (command, want) in OUTPUTS {
        let args: Vec<&str> = command.split(' ').collect();
        let out = keel(&args);
        let got = keel::predictions::hex(&keel::predictions::sha256(out.as_bytes()));
        assert_eq!(got, want, "keel {command}");
    }
}

/// `--export` only adds the fields of each step.
#[test]
fn the_export_only_adds_the_fields_of_each_step() {
    let out = keel(&[
        "sketch",
        "--presence",
        "--connections",
        "1",
        "--design",
        "separate+loaded",
        "--manual",
        "--export",
        "--sources",
        "tests/fixtures/report/presence-demo.sources.json",
    ]);
    let mut now: Value = serde_json::from_str(&out).unwrap();
    let mut fields = 0;
    for e in now.as_array_mut().unwrap() {
        for list in ["steps", "cycle"] {
            if let Some(steps) = e.get_mut(list).and_then(Value::as_array_mut) {
                for s in steps {
                    let s: &mut Map<String, Value> = s.as_object_mut().unwrap();
                    fields += usize::from(s.remove("fields").is_some());
                }
            }
        }
    }
    assert!(fields > 10);
    let before = read_json(Path::new(
        "tests/fixtures/cli/presence-export-1.before-fields.json",
    ));
    assert_eq!(now, before);
}

/// The files under `dir`, at any depth.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .flat_map(|e| {
            let p = e.path();
            if p.is_dir() { files_under(&p) } else { vec![p] }
        })
        .collect()
}

/// Whether a text names a path of a machine: a drive (`C:\`, `D:/`) or a home directory.
fn local_path(text: &str) -> Option<&str> {
    let b = text.as_bytes();
    let drive = (0..b.len().saturating_sub(2)).find(|&i| {
        b[i].is_ascii_alphabetic()
            && b[i + 1] == b':'
            && matches!(b[i + 2], b'\\' | b'/')
            && (i == 0 || !b[i - 1].is_ascii_alphanumeric())
    });
    if let Some(i) = drive {
        return Some(&text[i..(i + 20).min(text.len())]);
    }
    ["/Users/", "/home/", "\\Users\\", "\\\\Users\\\\"]
        .into_iter()
        .find(|p| text.contains(p))
}

/// The fixtures are public: none names a path of the machine that wrote them (A5 of the web
/// interface).
#[test]
fn the_fixtures_name_no_local_path() {
    assert_eq!(local_path(r"C:\x"), Some(r"C:\x"));
    assert_eq!(local_path("see https://example.invalid/a"), None);
    let files = files_under(Path::new(DIR));
    assert!(files.len() > 6, "{files:?}");
    for f in files {
        let Ok(text) = std::fs::read_to_string(&f) else {
            continue;
        };
        assert_eq!(local_path(&text), None, "{}", f.display());
    }
}
