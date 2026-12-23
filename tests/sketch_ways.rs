//! Hypotheses of a sketch file that no source settles, its sources, its export and its
//! frozen predictions (M4). The presence file is compared with the native presence sketch,
//! run by the same command; what presence does not have uses the tiny sketch.

use keel::sketch_interp::Verdict;
use keel::sketch_presence as native;
use keel::sketch_ways::{Overall, ways};
use keel::sourcing::{Sources, resolve};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const PRESENCE: &str = "docs/sketches/presence.sketch.json";
const TINY: &str = "tests/sketch-files/tiny.sketch.json";
const WRITE: &str = "heartbeat_write_before_close";
const DONE: &str = "heartbeat_before_close";
/// Cites most kinds of step, and no hypothesis.
const STEPS_ONLY: &str = "tests/fixtures/report/presence-demo-steps.sources.json";
/// Supports `WRITE` and contradicts `DONE`.
const SETTLED: &str = "tests/fixtures/report/presence-demo.sources.json";

fn keel(args: &[&str]) -> (bool, String, String) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_keel"))
        .args(args)
        .output()
        .unwrap();
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    (out.status.success(), text(&out.stdout), text(&out.stderr))
}

fn succeeds(args: &[&str]) -> String {
    let (ok, out, err) = keel(args);
    assert!(ok, "{args:?}: {out}{err}");
    out
}

fn refused(args: &[&str], why: &str) {
    let (ok, out, err) = keel(args);
    assert!(!ok, "{args:?} passed: {out}");
    assert!(err.contains(why), "{args:?}: {err}");
}

/// The output of one command on the presence file, then on the native sketch.
fn both(args: &[&str]) -> (String, String) {
    let on = |what: &'static str| succeeds(&[&["sketch", what], args].concat());
    (on(PRESENCE), on("--presence"))
}

fn both_json(args: &[&str]) -> (Value, Value) {
    let (f, n) = both(args);
    let read = |t: &str| serde_json::from_str(t).unwrap_or_else(|e| panic!("{e}: {t}"));
    (read(&f), read(&n))
}

/// A new directory for one test.
fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("keel-ways-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn write(dir: &Path, name: &str, text: &str) -> String {
    let p = dir.join(name);
    std::fs::write(&p, text).unwrap();
    p.to_str().unwrap().to_string()
}

// ---------------------------------------------------------------- the ways to run

/// The nine uses of the two presence hypotheses: the native values, in the native order, and
/// the native refusal.
#[test]
fn the_ways_are_the_native_runs() {
    let sk = keel::sketch_file::load(PRESENCE).unwrap();
    let hyps = keel::sketch_ways::hypotheses(&sk);
    assert_eq!(hyps.len(), native::HYPOTHESES.len());
    let mut refusals = 0;
    for write in [None, Some(true), Some(false)] {
        for done in [None, Some(true), Some(false)] {
            let mut chosen = BTreeMap::new();
            for (key, v) in [(WRITE, write), (DONE, done)] {
                chosen.extend(v.map(|v| (key.to_string(), v)));
            }
            let none = Sources::default();
            let f = ways(&sk, &resolve(&hyps, &none, &chosen));
            let n = native::runs(&resolve(&native::HYPOTHESES, &none, &chosen));
            match (f, n) {
                (Ok(f), Ok(n)) => {
                    let n: Vec<Vec<bool>> = n
                        .iter()
                        .map(|v| vec![v.heartbeat_write_before_close, v.heartbeat_before_close])
                        .collect();
                    assert_eq!(f.each, n, "{chosen:?}");
                    assert_eq!(f.unsettled.is_empty(), n.len() == 1, "{chosen:?}");
                }
                (Err(f), Err(n)) => {
                    assert_eq!(f, n);
                    refusals += 1;
                }
                (f, n) => panic!("{chosen:?}: {f:?} {n:?}"),
            }
        }
    }
    assert_eq!(refusals, 1);
}

/// The tiny sketch with these hypotheses: a key, and those it implies.
fn tiny_with(hyps: &[(&str, &[&str])]) -> keel::sketch_file::Sketch {
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(TINY).unwrap()).unwrap();
    v["hypotheses"] = hyps
        .iter()
        .map(|(key, implies)| {
            json!({"key": key, "statement": "never blocks", "blocks": "r", "while": "false",
                "implies": implies})
        })
        .collect();
    keel::sketch_file::compile(&v.to_string()).unwrap_or_else(|e| panic!("{e:?}"))
}

fn ways_of(
    hyps: &[(&str, &[&str])],
    chosen: &[(&str, bool)],
) -> Result<keel::sketch_ways::Ways, String> {
    let sk = tiny_with(hyps);
    let chosen = chosen.iter().map(|(k, v)| (k.to_string(), *v)).collect();
    let uses = resolve(
        &keel::sketch_ways::hypotheses(&sk),
        &Sources::default(),
        &chosen,
    );
    ways(&sk, &uses)
}

/// What native has no case of: a chain of implications, and a hypothesis apart from it.
#[test]
fn three_hypotheses_run_each_possible_combination_once() {
    // c implies b, which implies a; d is apart.
    let hyps: &[(&str, &[&str])] = &[("a", &[]), ("b", &["a"]), ("c", &["b"]), ("d", &[])];
    let text = |w: &keel::sketch_ways::Ways| -> Vec<String> {
        let one = |v: &Vec<bool>| {
            let on = ["a", "b", "c", "d"].iter().zip(v).filter(|(_, on)| **on);
            on.map(|(k, _)| *k).collect::<String>()
        };
        w.each.iter().map(one).collect()
    };
    let w = ways_of(hyps, &[]).unwrap();
    assert_eq!(text(&w), ["", "d", "a", "ab", "ad", "abc", "abd", "abcd"]);
    assert_eq!(w.unsettled, [0, 1, 2, 3]);
    // Assuming c settles b and a, though a is implied through b only.
    let w = ways_of(hyps, &[("c", true)]).unwrap();
    assert_eq!(text(&w), ["abc", "abcd"]);
    assert_eq!(w.unsettled, [3]);
    // Withdrawing a settles b and c.
    let w = ways_of(hyps, &[("a", false)]).unwrap();
    assert_eq!(text(&w), ["", "d"]);
    let e = ways_of(hyps, &[("c", true), ("a", false)]).unwrap_err();
    assert_eq!(
        e,
        "c is assumed but a withdrawn: the first implies the second"
    );
}

#[test]
fn too_many_unsettled_hypotheses_are_refused() {
    let hyps: Vec<(&str, &[&str])> = ["h1", "h2", "h3", "h4", "h5", "h6", "h7"]
        .into_iter()
        .map(|k| (k, &[][..]))
        .collect();
    let e = ways_of(&hyps, &[]).unwrap_err();
    assert!(e.starts_with("7 hypotheses are not settled"), "{e}");
    let w = ways_of(&hyps, &[("h1", false)]).unwrap();
    assert_eq!(w.each.len(), 64);
}

/// On every list of one to three verdicts, and on none.
#[test]
fn the_verdict_over_the_ways_is_the_native_one() {
    let v = [
        (Verdict::Holds, native::Verdict::Holds),
        (Verdict::Fails, native::Verdict::Fails),
        (Verdict::Inconclusive, native::Verdict::Inconclusive),
    ];
    let mut lists: Vec<Vec<usize>> = vec![vec![]];
    let mut from = 0;
    for _ in 0..3 {
        let to = lists.len();
        for k in from..to {
            for x in 0..3 {
                lists.push([&lists[k][..], &[x]].concat());
            }
        }
        from = to;
    }
    assert_eq!(lists.len(), 1 + 3 + 9 + 27);
    for l in lists {
        let f: Vec<Verdict> = l.iter().map(|&k| v[k].0).collect();
        let n: Vec<native::Verdict> = l.iter().map(|&k| v[k].1).collect();
        let (f, n): (Overall, native::Overall) =
            (keel::sketch_ways::overall(&f), native::overall(&n));
        assert_eq!(
            serde_json::to_value(f).unwrap(),
            serde_json::to_value(n).unwrap(),
            "{l:?}"
        );
    }
}

// ---------------------------------------------------------------- both ways

#[test]
fn nothing_settled_the_matrix_is_the_native_one() {
    let (f, n) = both_json(&["--connections", "1", "--json"]);
    assert_eq!(f["unsettled"], json!([WRITE, DONE]));
    assert_eq!(f["unsettled"], n["unsettled"]);
    assert_eq!(f["verdicts"].as_array().unwrap().len(), 240);
    let conditional = |v: &Value| {
        let all = v["verdicts"].as_array().unwrap();
        all.iter().filter(|o| o["verdict"] == "CONDITIONAL").count()
    };
    assert!(conditional(&f) > 0);
    assert_eq!(f["verdicts"], n["verdicts"]);
    assert_eq!(f["runs"], n["runs"]);
}

#[test]
fn nothing_settled_a_design_is_the_native_one() {
    for design in [
        "separate+loaded",
        "separate+loaded+excl",
        "separate+loaded+hb",
    ] {
        let (f, n) = both_json(&[
            "--connections",
            "1",
            "--design",
            design,
            "--manual",
            "--json",
        ]);
        assert_eq!(f, n, "{design}");
    }
}

/// One hypothesis settled, the other explored, or both settled: the native JSON, in the
/// shape of several runs or of one.
#[test]
fn a_hypothesis_settled_on_the_command_line_leaves_the_other() {
    for (args, runs) in [
        (vec!["--assume", WRITE], 2),
        (vec!["--withdraw", WRITE], 1),
        (vec!["--assume", DONE], 1),
        (vec!["--withdraw", DONE], 2),
        (vec!["--assume", WRITE, "--withdraw", DONE], 1),
    ] {
        let base = [
            "--connections",
            "1",
            "--design",
            "separate+loaded",
            "--json",
        ];
        let (f, n) = both_json(&[&base[..], &args[..]].concat());
        assert_eq!(f, n, "{args:?}");
        let checks = if runs == 1 { &f } else { &f["checks"] };
        assert_eq!(checks.as_array().unwrap().len(), runs, "{args:?}");
    }
}

#[test]
fn the_text_says_what_a_verdict_rests_on() {
    let out = succeeds(&[
        "sketch",
        PRESENCE,
        "--connections",
        "1",
        "--design",
        "separate+loaded",
    ]);
    assert!(
        out.starts_with(&format!(
            "Hypotheses:\n  {WRITE}: explored both ways (no source either way)\n"
        )),
        "{out}"
    );
    let line = format!(
        "converge: CONDITIONAL: FAILS with neither, holds with {WRITE}, holds with {DONE}; no source settles {WRITE} and {DONE}\n"
    );
    assert!(out.ends_with(&line), "{out}");

    // One left: with it, or without it.
    let out = succeeds(&[
        "sketch",
        PRESENCE,
        "--connections",
        "1",
        "--design",
        "separate+loaded",
        "--withdraw",
        DONE,
    ]);
    let line = format!(
        "converge: CONDITIONAL: FAILS without {WRITE}, holds with {WRITE}; no source settles {WRITE}\n"
    );
    assert!(out.ends_with(&line), "{out}");

    let out = succeeds(&[
        "sketch",
        PRESENCE,
        "--connections",
        "1",
        "--design",
        "separate+loaded+excl",
    ]);
    let line =
        format!("converge: holds, the same every way: it does not rest on {WRITE} and {DONE}\n");
    assert!(out.ends_with(&line), "{out}");
}

/// A hypothesis that another one decides runs one way, and its line says which.
#[test]
fn a_hypothesis_another_one_decides_is_not_said_to_be_explored() {
    let of = |choice: &str, key: &str| {
        succeeds(&[
            "sketch",
            PRESENCE,
            "--connections",
            "1",
            "--design",
            "separate+loaded",
            choice,
            key,
        ])
    };
    let out = of("--assume", DONE);
    assert!(
        out.contains(&format!("  {WRITE}: assumed ({DONE} implies it)\n")),
        "{out}"
    );
    let out = of("--withdraw", WRITE);
    assert!(
        out.contains(&format!(
            "  {DONE}: withdrawn (it implies {WRITE}, which is withdrawn)\n"
        )),
        "{out}"
    );
}

/// The table over every way, then each way, then what the verdicts rest on.
#[test]
fn the_matrix_text_shows_the_table_over_every_way_first() {
    let (f, n) = both(&["--connections", "1"]);
    // The table of verdicts, from its header to the empty line.
    let table = |t: &str| -> Vec<String> {
        let from = t.find("\ndesign ").unwrap_or_else(|| panic!("{t}"));
        let lines = t[from + 1..].lines().take_while(|l| !l.is_empty());
        lines.map(str::to_string).collect()
    };
    assert_eq!(table(&f), table(&n));
    assert_eq!(table(&f).len(), 49);
    let conditional = |t: &str| {
        let l = t.lines().find(|l| l.starts_with("CONDITIONAL: "));
        l.unwrap_or_else(|| panic!("{t}")).to_string()
    };
    assert_eq!(conditional(&f), conditional(&n));
    assert_eq!(f.matches("Minimal designs that converge").count(), 3);
    let rests =
        format!("Verdicts that rest on {WRITE} and {DONE} (CONDITIONAL or inconclusive):\n");
    let (fr, nr) = (f.split(&rests).nth(1), n.split(&rests).nth(1));
    assert_eq!(fr.unwrap().lines().count(), nr.unwrap().lines().count());
    assert!(
        fr.unwrap().contains(&format!(
            "  separate+loaded conv/none: FAILS with neither, holds with {WRITE}, holds with {DONE}\n"
        )),
        "{f}"
    );
}

#[test]
fn a_replay_still_withdraws_what_is_not_given() {
    let out = succeeds(&["sketch", "check", PRESENCE]);
    assert!(out.contains("2 hypotheses"), "{out}");
    let sk = keel::sketch_file::load(PRESENCE).unwrap();
    let cfg = keel::sketch_interp::config(&sk, &[], &[], &[], &[], &[], None).unwrap();
    assert_eq!(cfg.hypotheses, [false, false]);
}

// ---------------------------------------------------------------- sources

#[test]
fn sources_settle_the_hypotheses_and_cite_the_steps() {
    // One supported, the other contradicted: one run.
    let args = [
        "--connections",
        "1",
        "--design",
        "separate+loaded+hb",
        "--sources",
        SETTLED,
    ];
    let (f, n) = both_json(&[&args[..], &["--json"]].concat());
    assert_eq!(f.as_array().unwrap().len(), 1);
    assert_eq!(f, n);
    assert!(f.to_string().contains("src/hub.ts:"), "{f}");
    // What the run rests on, in the native words. The kinds of step come in the order of
    // the file, not of the native list.
    let basis = |t: &str| {
        let head = t.split("\n\n").next().unwrap();
        let mut words: Vec<String> = head
            .split_whitespace()
            .map(|w| w.trim_end_matches(',').to_string())
            .collect();
        words.sort();
        words
    };
    let (f, n) = both(&args);
    assert_eq!(basis(&f), basis(&n));
    assert!(
        f.contains("assumed (supported by demo-framework@v2:src/"),
        "{f}"
    );
    assert!(f.contains("Kinds of step with no source ("), "{f}");
    assert!(f.contains("        source: src/hub.ts:"), "{f}");
    // The command line wins over the sources.
    let (f, n) = both_json(&[&args[..], &["--withdraw", WRITE, "--json"]].concat());
    assert_eq!(f, n);
    // Steps cited, no hypothesis settled: every way.
    let (f, n) = both_json(&["--connections", "1", "--sources", STEPS_ONLY, "--json"]);
    assert_eq!(f, n);
    assert_eq!(f["runs"].as_array().unwrap().len(), 3);
}

#[test]
fn sources_for_what_the_sketch_does_not_have_are_an_input_error() {
    let d = dir("sources");
    let one = |fact: &str| {
        let e = json!({"evidence": {(fact): [{"source": "a.ts", "line": 1, "quote": "x"}]}});
        write(&d, "s.json", &e.to_string())
    };
    let run = |file: &str, why: &str| {
        refused(
            &["sketch", PRESENCE, "--connections", "1", "--sources", file],
            why,
        );
    };
    run(&one("step.nope"), "unknown fact 'step.nope'");
    run(&one("assumes.nope"), "unknown fact 'assumes.nope'");
    // A fact of another sketch file is unknown here, and known there.
    let of_tiny = one("step.r.set");
    run(&of_tiny, "unknown fact 'step.r.set'");
    let out = succeeds(&["sketch", TINY, "--sources", &of_tiny]);
    assert!(
        out.contains("Kinds of step with no source (3 of 4)"),
        "{out}"
    );
    let _ = std::fs::remove_dir_all(&d);
}

// ---------------------------------------------------------------- export and wrong ends

/// A native export without the parts of each state, which a sketch file does not give.
fn without_fields(mut v: Value) -> Value {
    for e in v.as_array_mut().unwrap() {
        for part in ["steps", "cycle"] {
            for s in e
                .get_mut(part)
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                assert!(s.as_object_mut().unwrap().remove("fields").is_some());
            }
        }
    }
    v
}

#[test]
fn the_export_has_the_native_steps() {
    for extra in [
        &["--sources", SETTLED][..],
        &["--sources", STEPS_ONLY],
        &["--faults", "lapse,crash", "--manual"],
    ] {
        let args = [
            "--connections",
            "1",
            "--design",
            "atomic+loaded+hb",
            "--export",
        ];
        let (f, n) = both_json(&[&args[..], extra].concat());
        assert!(!f.as_array().unwrap().is_empty(), "{extra:?}");
        assert_eq!(f, without_fields(n), "{extra:?}");
    }
}

/// A step is a fault's because the file declares it so, whatever its key.
#[test]
fn the_export_knows_the_faults_by_their_declaration() {
    let d = dir("fault");
    let text = std::fs::read_to_string(PRESENCE).unwrap();
    let text = text.replace("\"fault.crash\"", "\"server.crash\"");
    let file = write(&d, "s.sketch.json", &text);
    // This design holds without the crash, so the counterexample has one.
    let settled = ["--assume", WRITE, "--withdraw", DONE, "--connections", "1"];
    let args = [
        "--design",
        "separate+loaded",
        "--faults",
        "crash",
        "--export",
    ];
    let out = succeeds(&[&["sketch", &file], &settled[..], &args[..]].concat());
    let v: Value = serde_json::from_str(&out).unwrap();
    let steps = v[0]["steps"].as_array().unwrap();
    let kinds = |of: &dyn Fn(&&Value) -> bool| -> Vec<&Value> {
        steps.iter().filter(of).map(|s| &s["kind"]).collect()
    };
    let faults = kinds(&|s| s["fault"] == true);
    assert!(!faults.is_empty(), "{out}");
    assert_eq!(faults, kinds(&|s| s["kind"] == "server.crash"));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn every_end_gives_one_counterexample_per_kind_of_wrong_end() {
    let settled = [
        "--withdraw",
        WRITE,
        "--withdraw",
        DONE,
        "--connections",
        "1",
    ];
    let mut kinds = 0;
    for (design, faults) in [
        ("separate+loaded+hb", "lapse,crash"),
        ("separate+loaded+excl", "crash"),
        ("separate+guarded+rec", "lapse,crash"),
    ] {
        let args = [
            "--design",
            design,
            "--faults",
            faults,
            "--every-end",
            "--manual",
        ];
        let args = [&settled[..], &args[..]].concat();
        let (f, n) = both_json(&[&args[..], &["--json"]].concat());
        assert_eq!(f, n, "{design}");
        let (f, n) = both(&args);
        let ends = |t: &str| -> Vec<String> {
            let all = t.lines().filter(|l| l.starts_with("wrong end: "));
            all.map(str::to_string).collect()
        };
        assert_eq!(ends(&f), ends(&n), "{design}");
        kinds = kinds.max(ends(&f).len());
    }
    assert!(kinds > 1, "a design with several kinds of wrong end");
}

#[test]
fn options_that_do_not_go_together_are_refused() {
    let on = |args: &[&str], why: &str| refused(&[&["sketch", PRESENCE], args].concat(), why);
    on(&["--export"], "--export needs --design");
    on(&["--every-end"], "--every-end needs --design");
    on(
        &["--design", "separate+loaded", "--every-end"],
        &format!("--every-end needs {WRITE} and {DONE} settled"),
    );
    on(&["--sources"], "--sources expects a file");
    on(&["--predictions"], "--predictions expects a file");
    for one in [
        &["--design", "separate+loaded"][..],
        &["--faults", "lapse"],
        &["--manual"],
        &["--json"],
    ] {
        on(
            &[&["--predictions", "p.json"][..], one].concat(),
            &format!("--predictions does not take {}", one[0]),
        );
    }
    on(
        &["--assume", WRITE, "--withdraw", WRITE],
        &format!("{WRITE} is assumed but {WRITE} withdrawn"),
    );
    refused(
        &[
            "sketch",
            "replay",
            "docs/sketches/account.sketch.json",
            "docs/sketches/account.map.json",
            "tests/fixtures/replay/cs.trace.json",
            "--sources",
            SETTLED,
        ],
        "unknown option '--sources'",
    );
}

// ---------------------------------------------------------------- predictions

const PREDICTED: &str = r#"{"sketch": "presence", "connections": 1,
  "predictions": [
    {"design": "separate+loaded", "faults": "none", "property": "converge",
     "verdict": "conditional", "confidence": 90, "why": "a late heartbeat"},
    {"design": "separate+loaded+excl", "faults": "none", "property": "converge",
     "verdict": "holds", "confidence": 80},
    {"design": "atomic+guarded+rec", "faults": "lapse+crash", "property": "converge",
     "verdict": "holds", "confidence": 60},
    {"design": "separate+loaded", "faults": "none", "property": "manual",
     "verdict": "holds", "confidence": 55, "why": "a guess"}
  ]}"#;

/// The rows and the counts of a comparison, without its header.
fn rows(text: &str) -> &str {
    &text[text.find("\ndesign ").unwrap_or_else(|| panic!("{text}"))..]
}

#[test]
fn predictions_are_compared_as_on_the_native_sketch() {
    let d = dir("predictions");
    let p = write(&d, "p.json", PREDICTED);
    refused(&["sketch", PRESENCE, "--predictions", &p], "is not frozen");
    succeeds(&["predictions", "freeze", &p]);
    let (f, n) = both(&["--predictions", &p]);
    assert_eq!(rows(&f), rows(&n));
    assert!(f.contains("of 4 predictions"), "{f}");
    assert!(f.contains("CONDITIONAL 90% CONDITIONAL   hit"), "{f}");
    // Frozen before there was a sketch file, or without it: compared, and it says so.
    assert!(
        f.contains("were frozen without the SHA-256 of a sketch file"),
        "{f}"
    );
    // A conditional verdict needs a hypothesis explored both ways.
    refused(
        &["sketch", PRESENCE, "--predictions", &p, "--withdraw", WRITE],
        "conditional needs one explored every way",
    );
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_changed_sketch_file_is_not_compared_with_what_was_predicted_on_it() {
    let d = dir("sketch-hash");
    let text = std::fs::read_to_string(PRESENCE).unwrap();
    let sketch = write(&d, "s.sketch.json", &text);
    let p = write(&d, "p.json", PREDICTED);
    let record = succeeds(&["predictions", "freeze", &p, "--sketch", &sketch]);
    let hash = keel::predictions::hex(&keel::predictions::sha256(text.as_bytes()));
    assert!(record.contains(&format!("\nsketch {hash}  ")), "{record}");
    let out = succeeds(&["sketch", &sketch, "--predictions", &p]);
    assert!(
        out.contains(&format!(
            "(SHA-256 {hash}), the one the predictions were frozen with"
        )),
        "{out}"
    );
    // The same file under another name is the same sketch.
    succeeds(&["sketch", PRESENCE, "--predictions", &p]);
    // Another space is another file: nothing is computed.
    write(&d, "s.sketch.json", &format!("{text} "));
    refused(
        &["sketch", &sketch, "--predictions", &p],
        "changed after the predictions were frozen at ",
    );
    // The native sketch is not that file.
    refused(
        &["sketch", "--presence", "--predictions", &p],
        "were frozen for a sketch file",
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// Only presence is also a native sketch. Elsewhere, predictions frozen without the sketch
/// file would never show that it changed, and they cannot be frozen again.
#[test]
fn predictions_on_a_sketch_file_are_frozen_with_it() {
    let d = dir("no-sketch");
    let v = json!({"sketch": "tiny", "predictions": [{"design": "", "faults": "none",
        "property": "on", "verdict": "fails", "confidence": 60}]});
    let p = write(&d, "p.json", &v.to_string());
    refused(
        &["predictions", "freeze", &p],
        "predictions for the tiny sketch need --sketch <its file>",
    );
    assert!(!d.join("p.json.sha256").exists());
    succeeds(&["predictions", "freeze", &p, "--sketch", TINY]);
    let _ = std::fs::remove_dir_all(&d);
}

/// A record that does not say what it should is an error, not predictions without a sketch.
#[test]
fn a_damaged_record_is_not_read_as_one_without_a_sketch_file() {
    let d = dir("record");
    let p = write(&d, "p.json", PREDICTED);
    succeeds(&["predictions", "freeze", &p, "--sketch", PRESENCE]);
    let record = d.join("p.json.sha256");
    let text = std::fs::read_to_string(&record).unwrap();
    std::fs::write(&record, text.replace("\nsketch ", "\nsketch x")).unwrap();
    refused(
        &["sketch", PRESENCE, "--predictions", &p],
        "no SHA-256 of a sketch file",
    );
    // An empty line at the end says nothing.
    std::fs::write(&record, format!("{text}\n")).unwrap();
    let out = succeeds(&["sketch", PRESENCE, "--predictions", &p]);
    assert!(
        out.contains("the one the predictions were frozen with"),
        "{out}"
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// A change of the predictions, for the test below.
type Change<'a> = &'a dyn Fn(&mut Value);

/// Once frozen, a typing error cannot be corrected: freezing with the sketch refuses names
/// the sketch does not have, and writes nothing.
#[test]
fn names_the_sketch_does_not_have_are_refused_before_freezing() {
    let d = dir("names");
    let edit = |f: &dyn Fn(&mut Value)| {
        let mut v: Value = serde_json::from_str(PREDICTED).unwrap();
        f(&mut v);
        write(&d, "p.json", &v.to_string())
    };
    let cases: [(Change, &str); 8] = [
        (
            &|v| v["sketch"] = json!("tiny"),
            "predictions for the tiny sketch, not presence",
        ),
        (
            &|v| v["predictions"][1]["design"] = json!("nope"),
            "predictions[1].design: unknown design 'nope'",
        ),
        (
            &|v| v["predictions"][2]["faults"] = json!("lapse+nope"),
            "predictions[2].faults: unknown fault 'nope'",
        ),
        (
            &|v| v["predictions"][0]["property"] = json!("nope"),
            "predictions[0].property: unknown property 'nope'",
        ),
        (
            &|v| v["hypotheses"] = json!({"nope": true}),
            "hypotheses: unknown hypothesis 'nope'",
        ),
        (
            &|v| v["connections"] = json!(4),
            "connections must be 1 to 3",
        ),
        (
            &|v| v["params"] = json!({"nope": 1}),
            "unknown parameter 'nope'",
        ),
        (
            &|v| v["params"] = json!({"connections": 2}),
            "connections is given twice",
        ),
    ];
    for (change, why) in cases {
        let p = edit(change);
        refused(&["predictions", "freeze", &p, "--sketch", PRESENCE], why);
        assert!(!d.join("p.json.sha256").exists(), "{why}");
    }
    // Frozen without the sketch, the same names stop the comparison.
    let p = edit(&|v| v["predictions"][1]["design"] = json!("nope"));
    succeeds(&["predictions", "freeze", &p]);
    refused(
        &["sketch", PRESENCE, "--predictions", &p],
        "unknown design 'nope'",
    );
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn predictions_give_the_sizes_and_the_hypotheses() {
    let d = dir("sizes");
    let on = |v: Value| {
        let _ = std::fs::remove_file(d.join("p.json.sha256"));
        let p = write(&d, "p.json", &v.to_string());
        succeeds(&["predictions", "freeze", &p, "--sketch", TINY]);
        p
    };
    let row = json!([{"design": "", "faults": "none", "property": "on",
        "verdict": "fails", "confidence": 60}]);
    let states = |p: &str, more: &[&str]| {
        let out = succeeds(&[&["sketch", TINY, "--predictions", p], more].concat());
        assert!(out.contains("(as built)"), "{out}");
        out
    };
    let p = on(
        json!({"sketch": "tiny", "params": {"n": 2}, "hypotheses": {"h": true},
        "predictions": row}),
    );
    let out = states(&p, &[]);
    assert!(
        out.starts_with("h: assumed (as the predictions say)\n"),
        "{out}"
    );
    assert!(out.contains("\nSizes: n 2.\n"), "{out}");
    states(&p, &["--n", "2", "--assume", "h"]);
    refused(
        &["sketch", TINY, "--predictions", &p, "--n", "1"],
        "the predictions are made with n 2, the command line says 1",
    );
    refused(
        &["sketch", TINY, "--predictions", &p, "--withdraw", "h"],
        "the predictions are made with h assumed, the command line says otherwise",
    );
    // `connections` names a parameter the tiny sketch does not have.
    let v = json!({"sketch": "tiny", "connections": 1, "predictions": row});
    let p = write(&d, "q.json", &v.to_string());
    refused(
        &["predictions", "freeze", &p, "--sketch", TINY],
        "unknown parameter 'connections'",
    );
    let _ = std::fs::remove_dir_all(&d);
}
