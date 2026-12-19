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
    assert!(errors(|v| v["constraints"] = json!(["cache == separate"])).is_empty());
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
