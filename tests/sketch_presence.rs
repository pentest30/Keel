//! The presence sketch (`keel sketch --presence`): the decision to show a user offline
//! reads a connection registry in a cache and writes a database row. Two connections,
//! as in the matrix docs/presence-sketch.md reports.

use keel::sketch_presence::{
    Check, Config, Design, Fault, HYPOTHESES, Overall, Prop, STEPS, Values, Verdict, check, cite,
    export, overall, overall_checks, runs, wrong_ends,
};
use keel::sourcing::{Sources, resolve};
use std::collections::BTreeMap;

fn cfg(faults: &[Fault]) -> Config {
    Config {
        faults: faults.to_vec(),
        ..Config::default()
    }
}

fn design(code: &str) -> Design {
    Design::parse(code).unwrap_or_else(|| panic!("no design {code}"))
}

fn actions(c: &Check) -> Vec<String> {
    let cx = c.counterexample.as_ref().expect("a counterexample");
    cx.prefix
        .iter()
        .chain(&cx.cycle)
        .map(|s| s.action.clone())
        .collect()
}

fn position(a: &[String], text: &str) -> usize {
    a.iter()
        .position(|s| s.contains(text))
        .unwrap_or_else(|| panic!("no step '{text}' in {a:#?}"))
}

/// As built, with one connection and no fault: a heartbeat sent just before the close
/// writes the entry back after the close handler removed it, so the close handler reads
/// its own connection as fresh and never saves offline.
#[test]
fn a_late_heartbeat_keeps_a_closed_user_online() {
    let c = check(&Design::AS_BUILT, &cfg(&[]), Prop::Converge);
    assert_eq!(c.verdict, Verdict::Fails);
    let a = actions(&c);
    let removed = position(&a, "c1 close handler removes its entry");
    let rewritten = position(&a, "c1 heartbeat writes its entry (fresh)");
    let read = position(&a, "c1 close handler reads the registry: fresh {c1}");
    assert!(removed < rewritten && rewritten < read, "{a:#?}");
    assert!(
        !a.iter().any(|s| s.starts_with("c2")),
        "one connection: {a:#?}"
    );
}

/// Even if a heartbeat were always done before its connection's close handler: the close
/// handler reads "no connection", a new connection saves nothing because it loaded
/// online, then the close handler saves offline.
#[test]
fn the_close_handler_decides_on_a_stale_read() {
    let mut cfg = cfg(&[]);
    cfg.heartbeat_before_close = true;
    let c = check(&Design::AS_BUILT, &cfg, Prop::Converge);
    assert_eq!(c.verdict, Verdict::Fails);
    let a = actions(&c);
    let read = position(&a, "c1 close handler reads the registry: fresh {}");
    let opened = position(&a, "c2 open handler loads the row (online)");
    let saved = position(&a, "c1 close handler saves offline");
    assert!(read < opened && opened < saved, "{a:#?}");
    assert!(a.contains(&"c2 open handler saves nothing (online loaded, unchanged)".to_string()));
}

/// A versioned conditional update orders the decisions, but the late heartbeat still
/// leaves an entry for a closed connection; marking the connection closed fixes it.
#[test]
fn versions_alone_keep_the_late_heartbeats_entry() {
    let c = check(&design("atomic+versioned"), &cfg(&[]), Prop::Converge);
    assert_eq!(c.verdict, Verdict::Fails);
    let a = actions(&c);
    // Some connection's heartbeat writes its entry after its own close handler removed it.
    let ghost = (1..=2).any(|k| {
        let removed = a
            .iter()
            .position(|s| s.starts_with(&format!("c{k} close handler runs the script: removes")));
        let written = a
            .iter()
            .position(|s| s == &format!("c{k} heartbeat writes its entry (fresh)"));
        matches!((removed, written), (Some(r), Some(w)) if r < w)
    });
    assert!(ghost, "{a:#?}");

    let mut assumed = cfg(&[]);
    assumed.heartbeat_before_close = true;
    let c = check(&design("atomic+versioned"), &assumed, Prop::Converge);
    assert_eq!(c.verdict, Verdict::Holds);

    let c = check(&design("atomic+versioned+tomb"), &cfg(&[]), Prop::Converge);
    assert_eq!(c.verdict, Verdict::Holds);
    // A lapse still leaves a wrong status that nothing recomputes.
    let c = check(
        &design("atomic+versioned+tomb"),
        &cfg(&[Fault::Lapse]),
        Prop::Converge,
    );
    assert_eq!(c.verdict, Verdict::Fails);
}

/// A periodic reconciler on the design as built converges under every fault: the
/// version is not what convergence needs.
#[test]
fn a_reconciler_converges_under_every_fault() {
    let c = check(
        &design("separate+loaded+rec"),
        &cfg(&[Fault::Lapse, Fault::Crash]),
        Prop::Converge,
    );
    assert_eq!(c.verdict, Verdict::Holds, "{c:#?}");
    // Without it, a connection that dies with no close handler stays online.
    let c = check(
        &design("atomic+versioned+tomb"),
        &cfg(&[Fault::Crash]),
        Prop::Converge,
    );
    assert_eq!(c.verdict, Verdict::Fails);
    assert!(actions(&c).iter().any(|s| s.starts_with("FAULT crash")));
}

/// A status the user sets: a save judged on the value loaded overwrites it, the
/// reconciler's included; an update guarded by the row's status keeps it, with no version.
#[test]
fn a_guard_in_the_update_keeps_the_users_status() {
    let mut manual = cfg(&[]);
    manual.manual = true;
    let c = check(&design("separate+loaded+rec"), &manual, Prop::Manual);
    assert_eq!(c.verdict, Verdict::Fails);
    let a = actions(&c);
    assert!(
        position(&a, "the user saves busy") < position(&a, "open handler saves online"),
        "{a:#?}"
    );
    let c = check(&design("separate+guarded+rec"), &manual, Prop::Manual);
    assert_eq!(c.verdict, Verdict::Holds);
    let c = check(&design("atomic+versioned+rec"), &manual, Prop::Manual);
    assert_eq!(c.verdict, Verdict::Holds);
}

/// The guarded update with a reconciler, on the design as built otherwise (no script, no
/// version), ends right under both faults; without the reconciler it does not.
#[test]
fn a_guarded_update_and_a_reconciler_converge_without_versions() {
    let c = check(
        &design("separate+guarded+rec"),
        &cfg(&[Fault::Lapse, Fault::Crash]),
        Prop::Converge,
    );
    assert_eq!(c.verdict, Verdict::Holds, "{c:#?}");
    let c = check(&design("separate+guarded"), &cfg(&[]), Prop::Converge);
    assert_eq!(c.verdict, Verdict::Fails);
}

/// A graph cut at the state budget is never read as a counterexample: states that lost
/// successors could look like the end of a run.
/// The close handler leaves its own connection out of its read (`excl`). With one
/// connection, the late heartbeat no longer keeps a closed user online; a connection that
/// dies with no close handler still does.
#[test]
fn leaving_its_own_connection_out_removes_the_one_connection_trace() {
    let one = |faults: &[Fault]| Config {
        connections: 1,
        ..cfg(faults)
    };
    let verdict =
        |code: &str, faults: &[Fault]| check(&design(code), &one(faults), Prop::Converge).verdict;
    assert_eq!(verdict("separate+loaded", &[]), Verdict::Fails);
    assert_eq!(verdict("separate+loaded+excl", &[]), Verdict::Holds);
    assert_eq!(
        verdict("separate+loaded+excl", &[Fault::Lapse]),
        Verdict::Holds
    );
    assert_eq!(
        verdict("separate+loaded+excl", &[Fault::Crash]),
        Verdict::Fails
    );
    assert!(wrong_ends(&design("separate+loaded+excl"), &one(&[])).is_empty());
}

/// With two connections, leaving its own connection out leaves two kinds of wrong end:
/// the stale read (offline while a connection is live), and the late heartbeat's entry,
/// written back after its own close handler read, which the other connection's close
/// handler counts (online with no connection). The check shows only the shorter.
#[test]
fn leaving_its_own_connection_out_keeps_the_entry_another_close_counts() {
    let ends = wrong_ends(&design("separate+loaded+excl"), &cfg(&[]));
    let kinds: Vec<(&str, &str)> = ends.iter().map(|e| (e.row, e.expected)).collect();
    assert_eq!(kinds, [("offline", "online"), ("online", "offline")]);
    let ghost = actions(&ends[1].check);
    let beat = position(&ghost, "c1 heartbeat writes its entry (fresh)");
    assert!(position(&ghost, "c1 close handler reads the registry") < beat);
    assert!(beat < position(&ghost, "c2 close handler reads the registry: fresh {c1}"));
    assert_eq!(
        check(&design("separate+loaded+excl"), &cfg(&[]), Prop::Converge).verdict,
        Verdict::Fails
    );
    // A reconciler still makes it converge.
    assert_eq!(
        check(
            &design("separate+loaded+rec+excl"),
            &cfg(&[Fault::Lapse, Fault::Crash]),
            Prop::Converge
        )
        .verdict,
        Verdict::Holds
    );
}

/// Where the close handler cannot see its own entry (one script removes it and reads, or
/// the connection is marked closed), leaving it out changes nothing: the same graph.
#[test]
fn leaving_its_own_connection_out_changes_nothing_elsewhere() {
    for code in ["atomic+loaded", "atomic+versioned", "separate+loaded+tomb"] {
        let a = check(&design(code), &cfg(&[]), Prop::Converge);
        let b = check(&design(&format!("{code}+excl")), &cfg(&[]), Prop::Converge);
        assert_eq!((a.verdict, a.states), (b.verdict, b.states), "{code}");
    }
}

#[test]
fn a_truncated_graph_is_inconclusive() {
    let mut small = cfg(&[Fault::Lapse, Fault::Crash]);
    small.max_states = 1_000;
    let c = check(&design("separate+loaded+rec"), &small, Prop::Converge);
    assert_eq!(c.verdict, Verdict::Inconclusive);
}

#[test]
fn designs_are_named_by_their_changes() {
    let all = Design::all();
    assert_eq!(all.len(), 48);
    assert_eq!(all[0], Design::AS_BUILT);
    for d in &all {
        assert_eq!(Design::parse(&d.code()), Some(*d));
    }
    assert_eq!(Design::parse("separate+versioned"), None);
    assert!(design("separate+guarded+rec").within(&design("atomic+versioned+rec")));
    assert!(!design("atomic+versioned").within(&design("atomic+guarded+rec")));
    assert!(design("separate+loaded").within(&design("atomic+versioned+rec")));
    assert!(!design("atomic+loaded+hb").within(&design("atomic+versioned+rec")));
}

fn sources(json: &str) -> Sources {
    serde_json::from_str(json).expect("a sources file")
}

/// Every step of a counterexample has a kind the sketch declares, and the kinds a sources
/// file cites are the ones its steps cite; the others are listed as unsourced.
#[test]
fn each_step_cites_the_code_of_its_kind() {
    let src = sources(
        r#"{"about": "a code base",
            "evidence": {
              "step.client.open": [{"source": "hub.cs", "line": 10}],
              "step.close.read": [{"source": "registry.cs", "line": 20, "end_line": 31}]
            }}"#,
    );
    assert!(
        src.validate(&STEPS, &keel::sketch_presence::HYPOTHESES)
            .is_empty()
    );
    let mut c = check(&Design::AS_BUILT, &cfg(&[]), Prop::Converge);
    cite(&mut c, &src);
    let cx = c.counterexample.as_ref().expect("a counterexample");
    for s in cx.prefix.iter().chain(&cx.cycle) {
        assert!(
            STEPS.iter().any(|k| k.key == s.kind),
            "undeclared kind {}",
            s.kind
        );
        let want: Vec<String> = match s.kind {
            "client.open" => vec!["hub.cs:10".into()],
            "close.read" => vec!["registry.cs:20-31".into()],
            _ => vec![],
        };
        assert_eq!(s.sources, want, "step {} ({})", s.action, s.kind);
    }
    let ex = export(&c, Some(&src)).expect("an export");
    assert_eq!(ex.sources_about, "a code base");
    assert_eq!(
        ex.withdrawn,
        vec!["heartbeat_write_before_close", "heartbeat_before_close"]
    );
    assert!(ex.actors.contains(&"c1 client".to_string()));
    assert!(ex.unsourced.contains(&"open.entry".to_string()));
    assert!(!ex.unsourced.contains(&"client.open".to_string()));
    assert!(ex.steps.iter().all(|s| !s.fault));
}

/// A fault step is marked as one in the export: a tombstone keeps a versioned write
/// right with no fault, not when an entry lapses.
#[test]
fn the_export_marks_the_faults() {
    let c = check(
        &design("atomic+versioned+tomb"),
        &cfg(&[Fault::Lapse]),
        Prop::Converge,
    );
    let ex = export(&c, None).expect("a counterexample");
    let steps: Vec<_> = ex.steps.iter().chain(&ex.cycle).collect();
    assert!(steps.iter().any(|s| s.fault), "no fault in {steps:#?}");
    for s in steps {
        assert_eq!(s.fault, s.kind.starts_with("fault."), "{}", s.text);
        assert!(s.sources.is_empty());
    }
}

/// A sources file that names a kind of step the sketch does not have is refused.
#[test]
fn a_source_for_an_unknown_step_is_an_error() {
    let src = sources(r#"{"evidence": {"step.open.nothing": [{"source": "x.cs", "line": 1}]}}"#);
    let errors = src.validate(&STEPS, &keel::sketch_presence::HYPOTHESES);
    assert_eq!(errors.len(), 1, "{errors:?}");
}

/// Predictions are compared only once frozen, and refused when changed since.
#[test]
fn predictions_are_frozen_before_the_calculation() {
    let keel = env!("CARGO_BIN_EXE_keel");
    let dir = std::env::temp_dir().join(format!("keel-predictions-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("p.json");
    let _ = std::fs::remove_file(dir.join("p.json.sha256"));
    let text = r#"{"sketch": "presence", "connections": 1,
        "hypotheses": {"heartbeat_write_before_close": false, "heartbeat_before_close": false},
        "predictions": [
          {"design": "separate+loaded", "faults": "none", "property": "converge",
           "verdict": "fails", "confidence": 90, "why": "a late heartbeat"},
          {"design": "separate+loaded", "faults": "none", "property": "manual",
           "verdict": "holds", "confidence": 55, "why": "a guess"}
        ]}"#;
    std::fs::write(&file, text).unwrap();
    let run = |args: &[&str]| {
        std::process::Command::new(keel)
            .args(args)
            .output()
            .unwrap()
    };
    let f = file.to_str().unwrap();
    assert!(
        !run(&["sketch", "--presence", "--predictions", f])
            .status
            .success()
    );
    assert!(run(&["predictions", "freeze", f]).status.success());
    assert!(!run(&["predictions", "freeze", f]).status.success());
    let out = run(&["sketch", "--presence", "--predictions", f]);
    assert!(out.status.success());
    let text_out = String::from_utf8_lossy(&out.stdout);
    assert!(text_out.contains("Hits: 1; misses: 1;"), "{text_out}");
    assert!(text_out.contains("computed by Keel "), "{text_out}");
    let conflict = run(&[
        "sketch",
        "--presence",
        "--assume",
        "heartbeat_before_close",
        "--predictions",
        f,
    ]);
    assert!(!conflict.status.success());
    std::fs::write(&file, text.replace("90", "91")).unwrap();
    assert!(
        !run(&["sketch", "--presence", "--predictions", f])
            .status
            .success()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A connection count from frozen predictions is checked as `--connections` is: out of
/// 1 to 3, it is an input error, not a panic or a model with no connection.
#[test]
fn predictions_with_a_connection_count_out_of_range_are_an_input_error() {
    let keel = env!("CARGO_BIN_EXE_keel");
    let dir = std::env::temp_dir().join(format!("keel-predictions-range-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for n in [0, 4] {
        let file = dir.join(format!("p{n}.json"));
        let _ = std::fs::remove_file(dir.join(format!("p{n}.json.sha256")));
        let text = format!(
            r#"{{"sketch": "presence", "connections": {n},
            "hypotheses": {{"heartbeat_write_before_close": false, "heartbeat_before_close": false}},
            "predictions": [
              {{"design": "separate+loaded", "faults": "none", "property": "converge",
               "verdict": "fails", "confidence": 90, "why": "a late heartbeat"}}
            ]}}"#
        );
        std::fs::write(&file, text).unwrap();
        let f = file.to_str().unwrap();
        let freeze = std::process::Command::new(keel)
            .args(["predictions", "freeze", f])
            .output()
            .unwrap();
        assert!(freeze.status.success());
        let out = std::process::Command::new(keel)
            .args(["sketch", "--presence", "--predictions", f])
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{n} connections: {err}");
        assert!(err.contains("connections must be 1, 2 or 3"), "{err}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A verdict that holds one way and fails the other, over a hypothesis no source settles,
/// is CONDITIONAL: it rests on the hypothesis. The same verdict both ways does not.
#[test]
fn a_verdict_that_rests_on_an_unsettled_hypothesis_is_conditional() {
    let one = |code: &str, hbc: bool| {
        check(
            &design(code),
            &Config {
                connections: 1,
                heartbeat_before_close: hbc,
                ..Config::default()
            },
            Prop::Converge,
        )
    };
    let (without, with) = (one("separate+loaded", false), one("separate+loaded", true));
    assert_eq!(
        (without.verdict, with.verdict),
        (Verdict::Fails, Verdict::Holds)
    );
    let (no, yes) = (
        Values::default(),
        Values {
            heartbeat_before_close: true,
            ..Values::default()
        },
    );
    let both = overall_checks(&[(no, &[without][..]), (yes, &[with][..])]);
    assert_eq!(both.len(), 1);
    assert_eq!(both[0].verdict, Overall::Conditional);
    let (without, with) = (
        one("separate+loaded+excl", false),
        one("separate+loaded+excl", true),
    );
    assert_eq!(overall(&[without.verdict, with.verdict]), Overall::Holds);
    assert_eq!(overall(&[Verdict::Fails, Verdict::Fails]), Overall::Fails);
    assert_eq!(
        overall(&[Verdict::Fails, Verdict::Holds, Verdict::Holds]),
        Overall::Conditional
    );
    assert_eq!(
        overall(&[Verdict::Inconclusive, Verdict::Holds]),
        Overall::Inconclusive
    );
}

/// With no source either way, the matrix first shows each verdict over both values of
/// the hypothesis, and frozen predictions may expect CONDITIONAL; they may not once the
/// hypothesis is settled.
#[test]
fn an_unsettled_hypothesis_gives_conditional_verdicts_and_predictions() {
    let keel = env!("CARGO_BIN_EXE_keel");
    let run = |args: &[&str]| {
        std::process::Command::new(keel)
            .args(args)
            .output()
            .unwrap()
    };
    let out = run(&["sketch", "--presence", "--connections", "1"]);
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    let row = text
        .lines()
        .find(|l| l.starts_with("separate+loaded "))
        .expect("an as-built row");
    assert_eq!(row.split_whitespace().nth(1), Some("CONDITIONAL"), "{row}");
    assert!(text.contains("\nCONDITIONAL: "), "{text}");

    let dir = std::env::temp_dir().join(format!("keel-conditional-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("p.json");
    let _ = std::fs::remove_file(dir.join("p.json.sha256"));
    std::fs::write(
        &file,
        r#"{"sketch": "presence", "connections": 1,
        "predictions": [
          {"design": "separate+loaded", "faults": "none", "property": "converge",
           "verdict": "conditional", "confidence": 90, "why": "a late heartbeat"},
          {"design": "separate+loaded+excl", "faults": "none", "property": "converge",
           "verdict": "holds", "confidence": 80, "why": "its own entry is left out"}
        ]}"#,
    )
    .unwrap();
    let f = file.to_str().unwrap();
    assert!(run(&["predictions", "freeze", f]).status.success());
    let out = run(&["sketch", "--presence", "--predictions", f]);
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("Hits: 2; misses: 0;"), "{text}");
    let settled = run(&[
        "sketch",
        "--presence",
        "--withdraw",
        "heartbeat_write_before_close",
        "--predictions",
        f,
    ]);
    assert!(!settled.status.success());
    assert!(
        String::from_utf8_lossy(&settled.stderr)
            .contains("conditional needs one explored every way")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The hypothesis is split: the heartbeat's entry write before the close, and the whole
/// heartbeat before it. The first alone removes the late heartbeat's entry: as built, one
/// connection, nothing goes wrong. A heartbeat that recomputes still reads before the close
/// handler removes its entry and saves online after the close handler saved offline.
#[test]
fn the_entry_written_first_leaves_a_late_recompute() {
    let mut cfg = Config {
        connections: 1,
        heartbeat_write_before_close: true,
        ..Config::default()
    };
    let c = check(&Design::AS_BUILT, &cfg, Prop::Converge);
    assert_eq!(c.verdict, Verdict::Holds);
    let c = check(&design("separate+loaded+hb"), &cfg, Prop::Converge);
    assert_eq!(c.verdict, Verdict::Fails);
    let a = actions(&c);
    let read = position(&a, "c1 heartbeat reads the registry: fresh {c1}");
    let removed = position(&a, "c1 close handler removes its entry");
    let closed = position(&a, "c1 close handler saves offline");
    let late = position(&a, "c1 heartbeat saves online");
    assert!(read < removed && closed < late, "{a:#?}");
    cfg.heartbeat_before_close = true;
    let c = check(&design("separate+loaded+hb"), &cfg, Prop::Converge);
    assert_eq!(c.verdict, Verdict::Holds);
}

/// The runs the hypotheses ask for: every value of those no source settles, weakest first,
/// the whole heartbeat done first counting as its write done first; settled, one run.
#[test]
fn the_runs_follow_the_hypotheses() {
    let none = BTreeMap::new();
    let r = runs(&resolve(&HYPOTHESES, &Sources::default(), &none)).unwrap();
    let v = |w, d| Values {
        heartbeat_write_before_close: w,
        heartbeat_before_close: d,
    };
    assert_eq!(r, vec![v(false, false), v(true, false), v(true, true)]);
    let mut chosen = BTreeMap::new();
    chosen.insert("heartbeat_write_before_close".to_string(), true);
    chosen.insert("heartbeat_before_close".to_string(), false);
    let r = runs(&resolve(&HYPOTHESES, &Sources::default(), &chosen)).unwrap();
    assert_eq!(r, vec![v(true, false)]);
    chosen.insert("heartbeat_write_before_close".to_string(), false);
    chosen.insert("heartbeat_before_close".to_string(), true);
    assert!(runs(&resolve(&HYPOTHESES, &Sources::default(), &chosen)).is_err());
    let mut withdrawn = BTreeMap::new();
    withdrawn.insert("heartbeat_write_before_close".to_string(), false);
    let r = runs(&resolve(&HYPOTHESES, &Sources::default(), &withdrawn)).unwrap();
    assert_eq!(r, vec![v(false, false)]);
}

/// `keel sources check` reads each cited file at the sources' commit and fails when a
/// quote is not within its lines.
#[test]
fn sources_check_reads_each_citation_at_its_commit() {
    let keel = env!("CARGO_BIN_EXE_keel");
    let dir = std::env::temp_dir().join(format!("keel-sources-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(&repo)
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    git(&["init", "-q"]);
    std::fs::write(
        repo.join("Hub.cs"),
        "class Hub {\n    void Close() {\n        Remove();\n    }\n}\n",
    )
    .unwrap();
    git(&["add", "Hub.cs"]);
    git(&["commit", "-q", "-m", "hub"]);
    let commit = git(&["rev-parse", "HEAD"]);
    // A later change moves the line: the citation is read at its commit, not in the tree.
    std::fs::write(repo.join("Hub.cs"), "\n\nclass Hub {}\n").unwrap();
    let file = dir.join("sources.json");
    let write = |line: u32| {
        let text = format!(
            r#"{{"commit": "{commit}", "evidence": {{"step.close.entry": [{{"source": "Hub.cs", "line": {line}, "quote": "Remove();"}}]}}}}"#
        );
        std::fs::write(&file, text).unwrap();
    };
    let run = || {
        std::process::Command::new(keel)
            .args([
                "sources",
                "check",
                file.to_str().unwrap(),
                repo.to_str().unwrap(),
            ])
            .output()
            .unwrap()
    };
    write(3);
    let ok = run();
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stdout)
    );
    write(2);
    let moved = run();
    assert!(!moved.status.success());
    assert!(String::from_utf8_lossy(&moved.stdout).contains("starting at line 3"));
    let _ = std::fs::remove_dir_all(&dir);
}
