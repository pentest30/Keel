//! The run report of the presence sketch (`keel sketch --presence --report <file>`).

use super::{
    Bound, Cell, Citation, Combined, HypothesisEntry, Identity, Kind, Minimal, Property, Report,
    ReportCounterexample, Role, Row, SCHEMA_VERSION, Scenario, SourcesIdentity, StepRole, ValueSet,
    Verdict, citations, combine, set_id, support_of, text_digest,
};
use crate::sketch_presence::{self as p, Design, Fault, HYPOTHESES, Matrix, Prop, STEPS, Values};
use crate::sourcing::{HypothesisUse, Sources, Use};
use std::collections::BTreeMap;

/// Who takes a kind of step of the presence: the clients, the cache and the user are its
/// environment; the handlers, the heartbeat and the reconciler its runs.
fn role(kind: &str) -> StepRole {
    match kind.split_once('.').map_or(kind, |(actor, _)| actor) {
        "client" | "cache" | "user" => StepRole::Environment,
        "fault" => StepRole::Fault,
        _ => StepRole::Run,
    }
}

/// The sketch's definition, for the report's digest.
const DEFINITION: &str = include_str!("../sketch_presence.rs");

/// What a run of the matrix was given.
pub struct Run<'a> {
    pub connections: usize,
    pub max_states: usize,
    pub uses: &'a [HypothesisUse<'a>],
    /// The sources and the bytes of their file.
    pub sources: Option<(&'a Sources, &'a [u8])>,
    /// The arguments after `keel`.
    pub command: Vec<String>,
}

/// The values of the hypotheses to run and the role of each, weakest first: those in
/// play (`runs`), then with `every_value` the values the sources or the command line rule
/// out, for comparison.
pub fn sets_to_run(
    uses: &[HypothesisUse],
    every_value: bool,
) -> Result<Vec<(Values, Role)>, String> {
    let in_play = p::runs(uses)?;
    let settled = uses.iter().all(|u| u.how != Use::BothWays);
    let role = if settled {
        Role::Reference
    } else {
        Role::InPlay
    };
    let mut out: Vec<(Values, Role)> = in_play.iter().map(|v| (*v, role)).collect();
    if every_value {
        let every: Vec<HypothesisUse> = uses
            .iter()
            .map(|u| HypothesisUse {
                how: Use::BothWays,
                ..u.clone()
            })
            .collect();
        for v in p::runs(&every)? {
            if !in_play.contains(&v) {
                out.push((v, Role::Compared));
            }
        }
    }
    out.sort_by_key(|(v, _)| {
        u8::from(v.heartbeat_write_before_close) + u8::from(v.heartbeat_before_close)
    });
    Ok(out)
}

/// A column's name: `conv/<faults>` (`none`, `lapse`, `crash`, `lapse+crash`) or `manual`.
pub fn scenario_name(prop: Prop, faults: &[Fault]) -> String {
    match prop {
        Prop::Manual => "manual".into(),
        Prop::Converge if faults.is_empty() => "conv/none".into(),
        Prop::Converge => format!(
            "conv/{}",
            faults
                .iter()
                .map(|f| f.name())
                .collect::<Vec<_>>()
                .join("+")
        ),
    }
}

fn scenarios() -> Vec<Scenario> {
    let mut out: Vec<Scenario> = p::fault_sets()
        .iter()
        .map(|f| Scenario {
            name: scenario_name(Prop::Converge, f),
            property: "converge".into(),
            faults: f.iter().map(|x| x.name().to_string()).collect(),
            actors: Vec::new(),
        })
        .collect();
    out.push(Scenario {
        name: "manual".into(),
        property: "manual".into(),
        faults: Vec::new(),
        actors: vec!["user".into()],
    });
    out
}

fn values_map(v: Values) -> BTreeMap<String, bool> {
    let v = v.effective();
    BTreeMap::from([
        (
            "heartbeat_write_before_close".to_string(),
            v.heartbeat_write_before_close,
        ),
        (
            "heartbeat_before_close".to_string(),
            v.heartbeat_before_close,
        ),
    ])
}

fn matrix_values(m: &Matrix) -> Values {
    Values {
        heartbeat_write_before_close: m.heartbeat_write_before_close,
        heartbeat_before_close: m.heartbeat_before_close,
    }
}

fn verdict(v: p::Verdict) -> Verdict {
    match v {
        p::Verdict::Holds => Verdict::Holds,
        p::Verdict::Fails => Verdict::Fails,
        p::Verdict::Inconclusive => Verdict::Inconclusive,
    }
}

/// The designs that hold with no smaller design holding, among `holding`.
fn minimal_of(holding: &[String]) -> Vec<String> {
    let ds: Vec<(String, Design)> = holding
        .iter()
        .filter_map(|c| Design::parse(c).map(|d| (c.clone(), d)))
        .collect();
    ds.iter()
        .filter(|(_, d)| !ds.iter().any(|(_, e)| e != d && e.within(d)))
        .map(|(c, _)| c.clone())
        .collect()
}

/// Builds the report from the matrices of a run, each with its role, in the order run.
pub fn build(run: &Run, matrices: &[(&Matrix, Role)]) -> Report {
    let sources = run.sources.map(|(s, _)| s);
    let keys: Vec<&str> = HYPOTHESES.iter().map(|h| h.key).collect();
    let mut counterexamples: Vec<ReportCounterexample> = Vec::new();
    let mut sets: Vec<ValueSet> = Vec::new();
    for (m, role) in matrices {
        let v = matrix_values(m);
        let values = values_map(v);
        let id = set_id(&keys, &values);
        let mut cells = Vec::new();
        for c in &m.checks {
            let scenario = scenario_name(c.prop, &c.faults);
            let mut cell = Cell {
                design: c.design.clone(),
                scenario: scenario.clone(),
                verdict: verdict(c.verdict),
                states: c.states as u64,
                counterexample: None,
                steps: None,
                cycle: None,
            };
            if let (Some(cx), Some(export)) = (&c.counterexample, p::export(c, sources)) {
                let cid = format!("cx{}", counterexamples.len() + 1);
                cell.counterexample = Some(cid.clone());
                cell.steps = Some(cx.prefix.len() as u32);
                cell.cycle = Some(cx.cycle.len() as u32);
                counterexamples.push(ReportCounterexample {
                    id: cid,
                    set: id.clone(),
                    design: c.design.clone(),
                    scenario,
                    expected: cx.expected.clone(),
                    export,
                });
            }
            cells.push(cell);
        }
        let minimal = m
            .minimal
            .iter()
            .map(|(f, ds)| Minimal {
                scenario: scenario_name(Prop::Converge, f),
                designs: ds.clone(),
            })
            .collect();
        sets.push(ValueSet {
            id,
            label: v.label().to_string(),
            values,
            role: *role,
            cells,
            minimal,
        });
    }
    let in_play: Vec<&ValueSet> = sets.iter().filter(|s| s.role != Role::Compared).collect();
    let all: Vec<&ValueSet> = sets.iter().collect();
    let verdicts = combine(&in_play);
    let combined = combine(&all);
    let reference = sets
        .iter()
        .find(|s| s.role == Role::Reference)
        .map(|s| s.id.clone());
    let minimal = minimal_over(&verdicts);
    let hypotheses = run
        .uses
        .iter()
        .map(|u| {
            let (support, cited) = support_of(sources, u.key);
            HypothesisEntry {
                key: u.key.to_string(),
                statement: u.statement.to_string(),
                how: u.how,
                chosen: u.chosen,
                support,
                citations: cited,
                implies: if u.key == "heartbeat_before_close" {
                    vec!["heartbeat_write_before_close".to_string()]
                } else {
                    Vec::new()
                },
            }
        })
        .collect();
    let all_citations: Vec<Citation> = sources.map(citations).unwrap_or_default();
    Report {
        schema: SCHEMA_VERSION,
        identity: Identity {
            sketch: "presence".into(),
            sketch_digest: text_digest(DEFINITION),
            as_built: Design::AS_BUILT.code(),
            bounds: vec![
                Bound {
                    name: "connections".into(),
                    value: run.connections as u64,
                    text: "connections opened over a run, each at most once".into(),
                },
                Bound {
                    name: "faults".into(),
                    value: 1,
                    text: "each fault (lapse, crash) at most once".into(),
                },
                Bound {
                    name: "busy".into(),
                    value: 1,
                    text: "the user sets busy at most once (manual)".into(),
                },
                Bound {
                    name: "reconcilers".into(),
                    value: 1,
                    text: "one reconciler, in the designs that have one (rec)".into(),
                },
            ],
            max_states: run.max_states as u64,
            keel_version: env!("CARGO_PKG_VERSION").into(),
            keel_commit: option_env!("KEEL_COMMIT").unwrap_or("unknown").into(),
            created_at: crate::predictions::utc_now(),
            command: run.command.clone(),
            sources: run.sources.map(|(s, bytes)| SourcesIdentity {
                digest: super::digest(bytes),
                about: s.about.clone(),
                commit: s.commit.clone(),
            }),
        },
        properties: vec![
            Property {
                name: "converge".into(),
                statement: "once clients and faults stop, the status ends right and stays right: busy if the user set it, otherwise online if and only if a connection is live".into(),
            },
            Property {
                name: "manual".into(),
                statement: "once the user's busy status is saved, the row stays busy".into(),
            },
        ],
        scenarios: scenarios(),
        designs: Design::all()
            .iter()
            .map(|d| Row {
                code: d.code(),
                changes: d.changes() as u32,
                as_built: *d == Design::AS_BUILT,
            })
            .collect(),
        step_kinds: STEPS
            .iter()
            .map(|k| Kind {
                key: k.key.into(),
                text: k.text.into(),
                role: role(k.key),
            })
            .collect(),
        unsourced_kinds: sources.map(|s| {
            s.unsourced_steps(&STEPS)
                .into_iter()
                .map(String::from)
                .collect()
        }),
        hypotheses,
        citations: all_citations,
        sets,
        reference,
        verdicts,
        combined,
        minimal,
        counterexamples,
    }
}

/// Per converge scenario, the minimal designs among those whose verdict holds.
fn minimal_over(verdicts: &[Combined]) -> Vec<Minimal> {
    p::fault_sets()
        .iter()
        .map(|f| {
            let scenario = scenario_name(Prop::Converge, f);
            let holding: Vec<String> = verdicts
                .iter()
                .filter(|c| c.scenario == scenario && c.verdict == super::Overall::Holds)
                .map(|c| c.design.clone())
                .collect();
            Minimal {
                designs: minimal_of(&holding),
                scenario,
            }
        })
        .collect()
}
