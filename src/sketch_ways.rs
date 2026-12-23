//! Sketch files: the hypotheses no source settles. Each is explored both ways, and a verdict
//! that holds one way and fails another is CONDITIONAL: it rests on them. Also what a run
//! rests on (its hypotheses and its sources), the code each step models, and the export.
//!
//! The rules and the outputs are those of the native presence sketch, for any number of
//! hypotheses. `tests/sketch_ways.rs` compares the two.

use crate::sketch_file::Sketch;
use crate::sketch_interp::{
    FileCheck, FileMatrix, Step, Verdict, hypothesis_values, implied, size_text, strongest, table,
    verdict_name,
};
use crate::sourcing::{Export, ExportStep, Hypothesis, HypothesisUse, KindOfStep, Sources, Use};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// With more unsettled hypotheses than this, a run is refused: each one doubles the ways to
/// explore, and each way is a whole matrix.
pub const MAX_UNSETTLED: usize = 6;

/// The values of the hypotheses to run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ways {
    /// The value of every hypothesis, way by way, the weakest way first.
    pub each: Vec<Vec<bool>>,
    /// The hypotheses whose value changes from one way to another, in file order.
    pub unsettled: Vec<usize>,
}

/// The hypotheses of the file, for `sourcing::resolve` and `Sources::validate`.
pub fn hypotheses(sk: &Sketch) -> Vec<Hypothesis<'_>> {
    let all = sk.program.hypotheses.iter();
    all.map(|h| Hypothesis {
        key: &h.key,
        statement: &h.statement,
    })
    .collect()
}

/// The kinds of step of the file, for `Sources::validate`.
pub fn steps(sk: &Sketch) -> Vec<KindOfStep<'_>> {
    let all = sk.program.kinds.iter();
    all.map(|(key, text)| KindOfStep { key, text }).collect()
}

/// Why a hypothesis that no source settles has one value all the same.
enum Decided {
    /// An assumed hypothesis implies it.
    By(usize),
    /// It implies a withdrawn hypothesis.
    Against(usize),
}

fn decided(sk: &Sketch, uses: &[HypothesisUse], k: usize) -> Option<Decided> {
    if uses[k].how != Use::BothWays {
        return None;
    }
    let assumed = |&a: &usize| uses[a].how == Use::Assumed && implied(sk, a).contains(&k);
    if let Some(a) = (0..uses.len()).find(assumed) {
        return Some(Decided::By(a));
    }
    let mut below = implied(sk, k).into_iter();
    below
        .find(|&b| uses[b].how == Use::Withdrawn)
        .map(Decided::Against)
}

/// The ways to run, from how each hypothesis is used (`uses`, in file order): the product of
/// their values, closed under `implies`, each way once, the weakest first. A way that makes a
/// withdrawn hypothesis true is not one. An error when an assumed hypothesis implies a
/// withdrawn one, or when too many are not settled.
pub fn ways(sk: &Sketch, uses: &[HypothesisUse]) -> Result<Ways, String> {
    let mut assumed = vec![false; uses.len()];
    for a in (0..uses.len()).filter(|&k| uses[k].how == Use::Assumed) {
        assumed[a] = true;
        for b in implied(sk, a) {
            if uses[b].how == Use::Withdrawn {
                return Err(format!(
                    "{} is assumed but {} withdrawn: the first implies the second",
                    uses[a].key, uses[b].key
                ));
            }
            assumed[b] = true;
        }
    }
    let free = |&k: &usize| uses[k].how == Use::BothWays && decided(sk, uses, k).is_none();
    let unsettled: Vec<usize> = (0..uses.len()).filter(free).collect();
    if unsettled.len() > MAX_UNSETTLED {
        let keys: Vec<&str> = unsettled.iter().map(|&k| uses[k].key).collect();
        return Err(format!(
            "{} hypotheses are not settled ({}), at most {MAX_UNSETTLED} are explored both ways: settle some with a source, --assume or --withdraw",
            keys.len(),
            keys.join(", ")
        ));
    }
    let mut each = vec![assumed];
    for &k in &unsettled {
        // The first declared changes slowest: the native order of the product.
        let with = |v: &Vec<bool>| {
            let mut v = v.clone();
            v[k] = true;
            for b in implied(sk, k) {
                v[b] = true;
            }
            v
        };
        each = each.iter().flat_map(|v| [v.clone(), with(v)]).collect();
    }
    let mut once: Vec<Vec<bool>> = Vec::new();
    for v in each {
        if !once.contains(&v) {
            once.push(v);
        }
    }
    once.sort_by_key(|v| v.iter().filter(|on| **on).count());
    Ok(Ways {
        each: once,
        unsettled,
    })
}

impl Ways {
    /// The keys of the unsettled hypotheses.
    pub fn keys<'a>(&self, sk: &'a Sketch) -> Vec<&'a str> {
        let keys = sk.hypotheses();
        self.unsettled.iter().map(|&k| keys[k]).collect()
    }

    /// How a line names a way: by its strongest unsettled hypotheses.
    fn label(&self, sk: &Sketch, way: &[bool]) -> String {
        let keys = sk.hypotheses();
        let on: Vec<bool> = (0..way.len())
            .map(|k| way[k] && self.unsettled.contains(&k))
            .collect();
        let on: Vec<&str> = strongest(sk, &on).into_iter().map(|k| keys[k]).collect();
        match (&on[..], &self.unsettled[..]) {
            ([], [one]) => format!("without {}", keys[*one]),
            ([], [_, _]) => "with neither".into(),
            ([], _) => "with none of them".into(),
            _ => format!("with {}", on.join(" and ")),
        }
    }
}

// ---------------------------------------------------------------- the verdict over the ways

/// The verdict over every way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Overall {
    Holds,
    Fails,
    /// It holds one way and fails another: it rests on a hypothesis no source settles.
    Conditional,
    /// The state budget ran out first one way, and the other ways do not decide.
    Inconclusive,
}

/// The verdict over every way, from the verdict of each.
pub fn overall(each: &[Verdict]) -> Overall {
    match each.first() {
        None => Overall::Inconclusive,
        Some(v) if each.iter().all(|x| x == v) => match v {
            Verdict::Holds => Overall::Holds,
            Verdict::Fails => Overall::Fails,
            Verdict::Inconclusive => Overall::Inconclusive,
        },
        _ if each.contains(&Verdict::Inconclusive) => Overall::Inconclusive,
        _ => Overall::Conditional,
    }
}

fn overall_name(o: Overall) -> &'static str {
    match o {
        Overall::Holds => "holds",
        Overall::Fails => "FAILS",
        Overall::Conditional => "CONDITIONAL",
        Overall::Inconclusive => "inconclusive",
    }
}

/// One way: the values of the hypotheses and the verdict under them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Way {
    #[serde(flatten)]
    pub values: BTreeMap<String, bool>,
    pub verdict: Verdict,
}

/// One verdict over every way, with the verdict of each.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OverallCheck {
    pub design: String,
    pub prop: String,
    pub faults: Vec<String>,
    pub verdict: Overall,
    pub each: Vec<Way>,
}

impl OverallCheck {
    fn same_every_way(&self) -> bool {
        self.each.iter().all(|w| w.verdict == self.each[0].verdict)
    }
}

/// The checks of each way, put together. Every way runs the same checks in the same order,
/// so they go by position: two scenarios may share a property and its faults.
pub fn overall_checks(sk: &Sketch, ways: &Ways, runs: &[&[FileCheck]]) -> Vec<OverallCheck> {
    let Some(first) = runs.first() else {
        return Vec::new();
    };
    let one = |(k, a): (usize, &FileCheck)| {
        let verdicts: Vec<Verdict> = runs.iter().map(|r| r[k].verdict).collect();
        let way = |(on, &verdict): (&Vec<bool>, &Verdict)| Way {
            values: hypothesis_values(sk, on),
            verdict,
        };
        OverallCheck {
            design: a.design.clone(),
            prop: a.prop.clone(),
            faults: a.faults.clone(),
            verdict: overall(&verdicts),
            each: ways.each.iter().zip(&verdicts).map(way).collect(),
        }
    };
    first.iter().enumerate().map(one).collect()
}

// ---------------------------------------------------------------- text

/// Each way's verdict: `FAILS with neither, holds with h`.
fn each_way(sk: &Sketch, ways: &Ways, o: &OverallCheck) -> String {
    let one =
        |(w, on): (&Way, &Vec<bool>)| format!("{} {}", verdict_name(w.verdict), ways.label(sk, on));
    let all: Vec<String> = o.each.iter().zip(&ways.each).map(one).collect();
    all.join(", ")
}

/// One line for a property checked every way: its verdict, and why.
pub fn render_overall_line(sk: &Sketch, ways: &Ways, o: &OverallCheck) -> String {
    let keys = ways.keys(sk).join(" and ");
    let verdict = overall_name(o.verdict);
    if o.same_every_way() {
        format!(
            "{}: {verdict}, the same every way: it does not rest on {keys}",
            o.prop
        )
    } else {
        format!(
            "{}: {verdict}: {}; no source settles {keys}",
            o.prop,
            each_way(sk, ways, o)
        )
    }
}

/// The matrix over every way: each verdict is the same every way, or CONDITIONAL.
pub fn render_overall_matrix(sk: &Sketch, ways: &Ways, ms: &[FileMatrix]) -> String {
    let runs: Vec<&[FileCheck]> = ms.iter().map(|m| m.checks.as_slice()).collect();
    let all = overall_checks(sk, ways, &runs);
    let keys = ways.keys(sk).join(" and ");
    let size = ms.first().map(|m| size_text(sk, &m.params));
    let mut out = format!(
        "{}, {}, {keys} explored every way (no source either way): a verdict that holds one way and fails another is CONDITIONAL, it rests on {keys}. {}\n\n",
        sk.report.title,
        size.unwrap_or_default(),
        sk.report.columns
    );
    let cells: Vec<&str> = all.iter().map(|o| overall_name(o.verdict)).collect();
    out.push_str(&table(sk, &cells));
    let conditional = all
        .iter()
        .filter(|o| o.verdict == Overall::Conditional)
        .count();
    let _ = writeln!(
        out,
        "\nCONDITIONAL: {conditional} of {} verdicts. Each way, for information, below.",
        all.len()
    );
    out
}

/// The verdicts that change from one way to another, with the verdict of each.
pub fn render_dependence(sk: &Sketch, ways: &Ways, ms: &[FileMatrix]) -> String {
    let runs: Vec<&[FileCheck]> = ms.iter().map(|m| m.checks.as_slice()).collect();
    let mut out = format!(
        "Verdicts that rest on {} (CONDITIONAL or inconclusive):\n",
        ways.keys(sk).join(" and ")
    );
    let designs = sk.designs().len();
    let mut any = false;
    for (k, o) in overall_checks(sk, ways, &runs).iter().enumerate() {
        if o.same_every_way() {
            continue;
        }
        any = true;
        let _ = writeln!(
            out,
            "  {} {}: {}",
            crate::predictions::design_name(&o.design),
            sk.scenarios[k / designs].name,
            each_way(sk, ways, o)
        );
    }
    if !any {
        out.push_str("  none: every verdict is the same every way\n");
    }
    out
}

/// How a hypothesis is run and why, on one line.
pub fn use_line(sk: &Sketch, uses: &[HypothesisUse], k: usize) -> String {
    let key = uses[k].key;
    match decided(sk, uses, k) {
        None => uses[k].line(),
        Some(Decided::By(a)) => format!("{key}: assumed ({} implies it)", uses[a].key),
        Some(Decided::Against(b)) => format!(
            "{key}: withdrawn (it implies {}, which is withdrawn)",
            uses[b].key
        ),
    }
}

/// What a run rests on: how each hypothesis is run and, with sources, the kinds of step
/// they do not cite. Empty for a sketch with neither.
pub fn render_basis(sk: &Sketch, uses: &[HypothesisUse], sources: Option<&Sources>) -> String {
    let mut out = String::new();
    if !uses.is_empty() {
        out.push_str("Hypotheses:\n");
        for k in 0..uses.len() {
            let _ = writeln!(out, "  {}", use_line(sk, uses, k));
        }
    }
    if let Some(s) = sources {
        if !s.about.is_empty() {
            let _ = writeln!(out, "Sources: {}", s.about);
        }
        let all = steps(sk);
        let missing = s.unsourced_steps(&all);
        if missing.is_empty() {
            out.push_str("Every kind of step cites its code.\n");
        } else {
            let _ = writeln!(
                out,
                "Kinds of step with no source ({} of {}): {}",
                missing.len(),
                all.len(),
                missing.join(", ")
            );
        }
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

// ---------------------------------------------------------------- the code of the steps

/// Fills the sources of each counterexample step, from its kind.
pub fn cite(c: &mut FileCheck, sources: &Sources) {
    if let Some(cx) = &mut c.counterexample {
        for s in cx.prefix.iter_mut().chain(cx.cycle.iter_mut()) {
            s.sources = sources.step(&s.kind);
        }
    }
}

/// A failing check's counterexample, structured, with the code each step models when there
/// are sources; `None` when the check has none. A sketch file describes a state with one
/// text, so the steps have no `fields`.
pub fn export(sk: &Sketch, c: &FileCheck, sources: Option<&Sources>) -> Option<Export> {
    let cx = c.counterexample.as_ref()?;
    let p = &sk.program;
    let is_fault = |key: &str| p.faults.iter().any(|f| p.kinds[f.kind].0 == key);
    let step = |s: &Step| ExportStep {
        actor: s.actor.clone(),
        kind: s.kind.clone(),
        text: s.action.clone(),
        state: s.state.clone(),
        fields: Vec::new(),
        fault: is_fault(&s.kind),
        sources: sources.map(|x| x.step(&s.kind)).unwrap_or_default(),
    };
    let having = |value: bool| -> Vec<String> {
        let keys = sk.hypotheses().into_iter();
        keys.filter(|k| c.hypotheses.get(*k) == Some(&value))
            .map(str::to_string)
            .collect()
    };
    Some(
        Export {
            sketch: sk.name().into(),
            design: c.design.clone(),
            property: c.prop.clone(),
            faults: c.faults.clone(),
            verdict: verdict_name(c.verdict).into(),
            assumed: having(true),
            withdrawn: having(false),
            sources_about: sources.map(|x| x.about.clone()).unwrap_or_default(),
            actors: Vec::new(),
            steps: cx.prefix.iter().map(step).collect(),
            cycle: cx.cycle.iter().map(step).collect(),
            unsourced: Vec::new(),
        }
        .complete(),
    )
}
