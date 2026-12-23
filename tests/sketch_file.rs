//! Sketch files: declarations, holes and designs (docs/sketch-format.md, sections 1, 2, 7).

use keel::sketch_file::{CheckError, Sketch, compile};
use keel::sketch_presence::Design as Native;
use serde_json::{Value, json};

const PRESENCE: &str = "docs/sketches/presence.sketch.json";
const CACHE_ASIDE: &str = "docs/sketches/cache-aside.sketch.json";

fn load(path: &str) -> Sketch {
    let text = std::fs::read_to_string(path).unwrap();
    compile(&text).unwrap_or_else(|e| panic!("{path}: {e:?}"))
}

fn presence_json() -> Value {
    serde_json::from_str(&std::fs::read_to_string(PRESENCE).unwrap()).unwrap()
}

/// Compiles the presence file changed by `edit`, and returns its errors.
fn errors(edit: impl FnOnce(&mut Value)) -> Vec<CheckError> {
    let mut v = presence_json();
    edit(&mut v);
    match compile(&v.to_string()) {
        Ok(_) => Vec::new(),
        Err(e) => e,
    }
}

fn assert_error(errs: &[CheckError], path: &str, reason: &str) {
    assert!(
        errs.iter()
            .any(|e| e.path == path && e.reason.contains(reason)),
        "no error at {path} containing '{reason}': {errs:?}"
    );
}

#[test]
fn presence_designs_match_the_native_ones() {
    let sk = load(PRESENCE);
    let file: Vec<String> = sk.designs().iter().map(|d| sk.code(d)).collect();
    let native: Vec<String> = Native::all().iter().map(Native::code).collect();
    assert_eq!(native.len(), 48);
    assert_eq!(file, native);
}

#[test]
fn within_and_changes_match_the_native_ones() {
    let sk = load(PRESENCE);
    let file = sk.designs();
    let native = Native::all();
    for (a, na) in file.iter().zip(&native) {
        assert_eq!(sk.changes(a), na.changes(), "{}", na.code());
        for (b, nb) in file.iter().zip(&native) {
            assert_eq!(
                sk.within(a, b),
                na.within(nb),
                "{} within {}",
                na.code(),
                nb.code()
            );
        }
    }
}

#[test]
fn codes_round_trip() {
    let sk = load(PRESENCE);
    for d in sk.designs() {
        assert_eq!(sk.parse_code(&sk.code(&d)), Some(d));
    }
    assert_eq!(sk.parse_code("atomic+bogus"), None);
    assert_eq!(sk.parse_code("separate+versioned"), None);
}

#[test]
fn cache_aside_has_nine_designs() {
    let sk = load(CACHE_ASIDE);
    let ds = sk.designs();
    assert_eq!(ds.len(), 9);
    assert_eq!(sk.code(&ds[0]), "after+plain");
    let before = sk.parse_code("before+lease").unwrap();
    let double = sk.parse_code("double+lease").unwrap();
    assert!(sk.within(&before, &double));
    assert!(!sk.within(&double, &before));
}

#[test]
fn presence_declarations() {
    let sk = load(PRESENCE);
    assert_eq!(sk.name(), "presence");
    let p = &sk.params()[0];
    assert_eq!(
        (p.name.as_str(), p.min, p.max, p.default),
        ("connections", 1, 3, 2)
    );
    assert_eq!(sk.faults(), vec!["lapse", "crash"]);
    assert_eq!(sk.actor_flags(), vec!["manual"]);
}

#[test]
fn declaration_errors_name_their_path() {
    assert_error(&errors(|v| v["foo"] = json!(1)), "foo", "unknown field");
    assert_error(
        &errors(|v| v["holes"][1]["as_built"] = json!("bogus")),
        "holes[1].as_built",
        "not an option",
    );
    assert_error(
        &errors(|v| {
            v["holes"][1]["within"] = json!([["guarded", "versioned"], ["versioned", "guarded"]])
        }),
        "holes[1].within",
        "cycle",
    );
    // A constraint the design as built meets is accepted, even one that leaves no design
    // with an atomic cache (the steps that need one are then reported, not the constraint).
    assert!(
        !errors(|v| v["constraints"] = json!(["cache == separate"]))
            .iter()
            .any(|e| e.path.starts_with("constraints"))
    );
    assert_error(
        &errors(|v| v["constraints"] = json!(["false"])),
        "constraints[0]",
        "no design satisfies",
    );
    assert_error(
        &errors(|v| v["constraints"] = json!(["!(write == loaded)"])),
        "constraints",
        "the design as built breaks",
    );
    assert_error(
        &errors(|v| v["constraints"] = json!(["write == bogus"])),
        "constraints[0]",
        "'bogus' is not an option of 'write'",
    );
    assert_error(
        &errors(|v| v["index"][0]["size"] = json!("bogus")),
        "index[0].size",
        "unknown parameter",
    );
    assert_error(
        &errors(|v| v["state"][0]["type"] = json!("conn -> Bogus")),
        "state[0].type",
        "unknown type 'Bogus'",
    );
    assert_error(
        &errors(|v| v["params"][0]["max"] = json!(9)),
        "index[0]",
        "more than 8",
    );
    assert_error(
        &errors(|v| {
            v["enums"]
                .as_array_mut()
                .unwrap()
                .insert(1, json!({"name": "Status", "values": ["x"]}))
        }),
        "enums[1].name",
        "declared twice",
    );
    assert_error(
        &errors(|v| v["state"][1]["typo"] = json!(true)),
        "state[1].typo",
        "unknown field",
    );
    // A note is allowed on any object.
    assert!(errors(|v| v["state"][1]["note"] = json!("why")).is_empty());
}

fn keel_check(file: &str) -> (bool, String) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_keel"))
        .args(["sketch", "check", file])
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), text)
}

/// Each deliberately wrong file is rejected, with the path of the faulty field and the
/// reason (docs/sketch-format.md, section 9).
#[test]
fn each_bad_file_is_rejected_with_its_path() {
    const CASES: &[(&str, &str, &str)] = &[
        (
            "unknown-variable",
            "runs[0].steps[0].do[0]",
            "unknown name 't'",
        ),
        ("unknown-type", "state[0].type", "unknown type 'T'"),
        ("unknown-index", "actions[0].for", "unknown index 'j'"),
        ("unknown-hole", "runs[0].steps[1].if", "unknown name 'g'"),
        (
            "unknown-hypothesis",
            "hypotheses[0].implies[0]",
            "unknown hypothesis 'k'",
        ),
        ("missing-key", "runs[0].steps[0]", "no key"),
        (
            "duplicate-key",
            "runs[0].steps[1].key",
            "key 'r.set' used twice",
        ),
        ("constraint-never", "constraints[0]", "no design satisfies"),
        ("step-never", "runs[0].steps[1].if", "no valid design"),
        ("hypothesis-run", "hypotheses[0].blocks", "unknown run 'q'"),
        (
            "hypothesis-step",
            "hypotheses[0].steps[0]",
            "unknown step 'r.nope'",
        ),
        ("property-type", "properties[0].converge", "expected bool"),
        (
            "if-reads-state",
            "runs[0].steps[1].if",
            "reads shared state",
        ),
        ("end-stays", "runs[0].end", "does not leave the phase"),
        ("ordinal-shown", "describe", "an ordinal is not displayed"),
        ("name-clash", "state[1].name", "also a value of enum 'S'"),
        ("spawn-per", "actions[1].spawn", "has per"),
        ("lowest-no-for", "actions[0].lowest", "needs for"),
        ("start-phase-run", "actions[0].do[0]", "bound to a phase"),
        ("unbalanced-hole", "describe", "column 3"),
        ("empty-program", "runs[0]", "empty program"),
        (
            "run-ends-at-start",
            "runs[0]",
            "the run ends as it starts, with no step taken, in design f",
        ),
        (
            "run-waits-on-local",
            "runs[0]",
            "the run ends as it starts, with no step taken, in the design as built",
        ),
        ("implies-cycle", "hypotheses", "cycle"),
        (
            "hypothesis-name-clash",
            "hypotheses[0].key",
            "also the name of",
        ),
        ("action-no-key", "actions[0]", "an action with no key"),
        ("run-no-steady", "runs[0]", "missing field 'steady'"),
        ("no-max-states", "", "missing field 'max_states'"),
        (
            "zero-max-states",
            "max_states",
            "expected a positive number",
        ),
        (
            "scenario-needs-actor",
            "scenarios[0].actors",
            "the property 'on' needs the actor 'user'",
        ),
        ("spawn-no-guard", "actions[1]", "missing field 'guard'"),
        (
            "fault-spawn",
            "faults[0].actions[1]",
            "a fault cannot spawn",
        ),
        (
            "size-is-an-option",
            "params[1].name",
            "--sources is an option of keel sketch",
        ),
        (
            "flag-is-an-option",
            "actors[1].flag",
            "--export is an option of keel sketch",
        ),
    ];
    let dir = "tests/sketch-files/bad";
    let mut files: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    files.sort();
    let mut named: Vec<String> = CASES.iter().map(|c| format!("{}.json", c.0)).collect();
    named.sort();
    assert_eq!(
        files, named,
        "every bad file has a case, and every case a file"
    );
    for (name, path, reason) in CASES {
        let file = format!("{dir}/{name}.json");
        let (ok, out) = keel_check(&file);
        assert!(!ok, "{name} passed: {out}");
        assert!(
            out.lines()
                .any(|l| l.contains(&format!(": {path}: ")) && l.contains(reason)),
            "{name}: no line with {path} and '{reason}':\n{out}"
        );
    }
    // The empty program names the design that has it.
    let (_, out) = keel_check(&format!("{dir}/empty-program.json"));
    assert!(out.contains("the design as built"), "{out}");
}

#[test]
fn both_sketch_files_pass_check() {
    let (ok, out) = keel_check(PRESENCE);
    assert!(ok, "{out}");
    assert!(
        out.contains("ok (48 designs, 33 kinds of step, 2 hypotheses)"),
        "{out}"
    );
    let (ok, out) = keel_check(CACHE_ASIDE);
    assert!(ok, "{out}");
    assert!(out.contains("ok (9 designs, "), "{out}");
}

#[test]
fn the_tiny_sketch_passes_check() {
    let (ok, out) = keel_check("tests/sketch-files/tiny.sketch.json");
    assert!(ok, "{out}");
    assert!(
        out.contains("ok (2 designs, 4 kinds of step, 1 hypotheses)"),
        "{out}"
    );
}

#[test]
fn presence_kinds_follow_the_file_order() {
    let sk = keel::sketch_file::load(PRESENCE).unwrap();
    let kinds: Vec<String> = sk.kinds().into_iter().map(|(k, _)| k).collect();
    assert_eq!(kinds.len(), 33);
    assert_eq!(kinds[0], "open.entry");
    assert_eq!(kinds.last().unwrap(), "fault.crash");
    let mut native: Vec<&str> = keel::sketch_presence::STEPS.iter().map(|s| s.key).collect();
    let mut file: Vec<&str> = kinds.iter().map(String::as_str).collect();
    native.sort();
    file.sort();
    assert_eq!(file, native);
    assert_eq!(
        sk.hypotheses(),
        vec!["heartbeat_write_before_close", "heartbeat_before_close"]
    );
    assert_eq!(sk.properties(), vec!["converge", "manual"]);
}
