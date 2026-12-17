//! The presence sketch (`keel sketch --presence`): the decision to show a user offline
//! reads a connection registry in a cache and writes a database row. Two connections,
//! as in the matrix docs/presence-sketch.md reports.

use keel::sketch_presence::{Check, Config, Design, Fault, Prop, Verdict, check};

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
    assert_eq!(all.len(), 40);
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
