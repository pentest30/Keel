//! Cache-aside, the first case written only as a sketch file: the predictions frozen before
//! its first run, and the guide that quotes it (docs/writing-a-sketch.md).

use serde_json::Value;

const SKETCH: &str = "docs/sketches/cache-aside.sketch.json";
const GUIDE: &str = "docs/writing-a-sketch.md";
const PREDICTED: &str = "validation/sketch/cache-aside/predictions-";

fn keel(args: &[&str]) -> String {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_keel"))
        .args(["sketch", SKETCH])
        .args(args)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let errors = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{args:?}: {text}{errors}");
    text
}

/// The 54 predictions are never edited: a verdict that no longer agrees is a change of the
/// interpreter to explain.
#[test]
fn the_frozen_predictions_still_agree() {
    for name in ["1x1", "2x2-withdrawn", "2x2-assumed"] {
        let out = keel(&["--predictions", &format!("{PREDICTED}{name}.json")]);
        assert!(
            out.contains("the one the predictions were frozen with"),
            "{name}: {out}"
        );
        assert!(
            out.contains("Hits: 18; misses: 0; without a verdict: 0; of 18 predictions."),
            "{name}: {out}"
        );
    }
}

/// What the frozen format could not say, as README.md predicted it beside them.
#[test]
fn the_other_predictions_still_agree() {
    for size in ["1", "2"] {
        let out = keel(&["--readers", size, "--writers", size, "--json"]);
        let v: Value = serde_json::from_str(&out).unwrap();
        let runs = v["runs"].as_array().unwrap();
        assert_eq!(runs.len(), 2);
        for run in runs {
            let smallest = match run["fills_before_invalidation"].as_bool().unwrap() {
                true => "after+plain",
                false => "after+lease",
            };
            assert_eq!(
                run["minimal"],
                serde_json::json!([[[], [smallest]], [["crash"], []]])
            );
            for check in run["checks"].as_array().unwrap() {
                let Some(steps) = check["counterexample"]["prefix"].as_array() else {
                    assert_eq!(check["verdict"], "HOLDS", "{check}");
                    continue;
                };
                let double = check["design"].as_str().unwrap().starts_with("double");
                assert_eq!(steps.len(), if double { 8 } else { 7 }, "{check}");
            }
        }
    }
}

/// The guide quotes the sketch and a run word for word: an example that no longer exists
/// would teach a format that is not the one read.
#[test]
fn the_guide_quotes_what_exists() {
    let sketch = std::fs::read_to_string(SKETCH).unwrap();
    let run = keel(&["--withdraw", "fills_before_invalidation"]);
    let guide = std::fs::read_to_string(GUIDE).unwrap();
    let lines = |text: &str| -> Vec<String> { text.lines().map(|l| l.trim().into()).collect() };
    let (sketch, run) = (lines(&sketch), lines(&run));
    let (mut source, mut quoted) = (None, [0, 0]);
    for line in guide.lines() {
        source = match (line, source) {
            ("```json", _) => Some(0),
            ("```text", _) => Some(1),
            (l, _) if l.starts_with("```") => None,
            (l, Some(k)) => {
                let known = [&sketch, &run][k].iter().any(|x| x == l.trim());
                assert!(known, "{GUIDE} quotes a line that does not exist: {l}");
                quoted[k] += 1;
                source
            }
            (_, None) => None,
        };
    }
    assert!(quoted[0] >= 8 && quoted[1] >= 8, "{quoted:?}");
}
