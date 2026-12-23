//! Predictions on a sketch file: the names they use, checked before they are frozen, and the
//! verdicts they are compared with. Freezing and the comparison's text are in
//! `predictions.rs`, shared with the native presence sketch.

use crate::predictions::{Computed, Expected, Prediction, Predictions, Row, outcome};
use crate::sketch_file::{Design, Sketch};
use crate::sketch_interp::{RunConfig, Verdict, check, config, property};
use crate::sketch_ways::{Overall, Ways, hypotheses, overall, use_line, ways};
use crate::sourcing::{HypothesisUse, Sources, resolve};
use std::collections::BTreeMap;

/// What the command line adds to the predictions.
#[derive(Clone, Debug, Default)]
pub struct Given {
    pub params: Vec<(String, usize)>,
    pub chosen: BTreeMap<String, bool>,
    pub sources: Sources,
    pub max_states: Option<usize>,
}

/// The verdicts the predictions are compared with, and what they were computed with.
#[derive(Clone, Debug)]
pub struct Compared {
    /// How each hypothesis is run and why, one line each.
    pub hypotheses: Vec<String>,
    /// The size of every parameter.
    pub sizes: BTreeMap<String, usize>,
    pub rows: Vec<Row>,
}

/// One prediction, read against the sketch.
struct Asked<'a> {
    prediction: &'a Prediction,
    design: Design,
    cfg: RunConfig,
}

/// Everything the predictions ask, read against the sketch.
struct Read<'a> {
    asked: Vec<Asked<'a>>,
    uses: Vec<HypothesisUse<'a>>,
    ways: Ways,
}

/// Input errors: a name the sketch does not have, a size out of its range, hypotheses that
/// contradict each other, and a conditional verdict expected with every hypothesis settled.
/// Freezing checks them first, since frozen predictions cannot be corrected.
pub fn validate(sk: &Sketch, p: &Predictions) -> Result<(), String> {
    read(sk, p, &Given::default()).map(|_| ())
}

/// The sizes the predictions give, by parameter: `params`, and `connections`.
fn sizes(p: &Predictions) -> Result<BTreeMap<String, usize>, String> {
    let mut out = p.params.clone();
    if let Some(n) = p.connections
        && out.insert("connections".into(), n).is_some()
    {
        return Err("connections is given twice: by its name and in params".into());
    }
    Ok(out)
}

fn read<'a>(sk: &'a Sketch, p: &'a Predictions, given: &Given) -> Result<Read<'a>, String> {
    if p.sketch != sk.name() {
        return Err(format!(
            "predictions for the {} sketch, not {}",
            p.sketch,
            sk.name()
        ));
    }
    // The predictions say what they are made with; the command line may not say otherwise.
    let mut params = sizes(p)?;
    for (name, n) in &given.params {
        let said = *params.entry(name.clone()).or_insert(*n);
        if said != *n {
            return Err(format!(
                "the predictions are made with {name} {said}, the command line says {n}"
            ));
        }
    }
    let params: Vec<(String, usize)> = params.into_iter().collect();
    let base = config(sk, &params, &[], &[], &[], &[], given.max_states)?;
    let keys = sk.hypotheses();
    let mut chosen = given.chosen.clone();
    for (k, v) in &p.hypotheses {
        if !keys.contains(&k.as_str()) {
            return Err(format!(
                "hypotheses: unknown hypothesis '{k}': {}",
                keys.join(", ")
            ));
        }
        if chosen.insert(k.clone(), *v).is_some_and(|c| c != *v) {
            return Err(format!(
                "the predictions are made with {k} {}, the command line says otherwise",
                assumed(*v)
            ));
        }
    }
    let uses = resolve(&hypotheses(sk), &given.sources, &chosen);
    let ways = ways(sk, &uses)?;
    let mut asked = Vec::new();
    for (k, x) in p.predictions.iter().enumerate() {
        let of = |field: &str, e: String| format!("predictions[{k}].{field}: {e}");
        let design = sk
            .parse_code(&x.design)
            .ok_or_else(|| of("design", format!("unknown design '{}'", x.design)))?;
        let faults: Vec<String> = x
            .faults
            .split('+')
            .filter(|f| *f != "none" && !f.is_empty())
            .map(str::to_string)
            .collect();
        let faults = config(sk, &params, &faults, &[], &[], &[], None)
            .map_err(|e| of("faults", e))?
            .faults;
        // The property is checked with the optional actors it needs.
        let actors = property(sk, &x.property)
            .map_err(|e| of("property", e))?
            .needs
            .clone();
        if x.verdict == Expected::Conditional && ways.unsettled.is_empty() {
            let lines: Vec<String> = (0..uses.len()).map(|k| use_line(sk, &uses, k)).collect();
            return Err(of(
                "verdict",
                format!(
                    "expects conditional, but the hypotheses are settled ({}): conditional needs one explored every way",
                    lines.join("; ")
                ),
            ));
        }
        asked.push(Asked {
            prediction: x,
            design,
            cfg: RunConfig {
                faults,
                actors,
                ..base.clone()
            },
        });
    }
    Ok(Read { asked, uses, ways })
}

fn assumed(v: bool) -> &'static str {
    if v { "assumed" } else { "withdrawn" }
}

/// Computes the verdict of each prediction, every way when a hypothesis is not settled.
pub fn compare(sk: &Sketch, p: &Predictions, given: &Given) -> Result<Compared, String> {
    let r = read(sk, p, given)?;
    let mut rows = Vec::new();
    for a in &r.asked {
        let mut verdicts: Vec<Verdict> = Vec::new();
        let mut states = 0;
        for way in &r.ways.each {
            let cfg = RunConfig {
                hypotheses: way.clone(),
                ..a.cfg.clone()
            };
            let c = check(sk, &a.design, &cfg, &a.prediction.property)?;
            verdicts.push(c.verdict);
            states += c.states;
        }
        let computed = match overall(&verdicts) {
            Overall::Holds => Computed::Holds,
            Overall::Fails => Computed::Fails,
            Overall::Conditional => Computed::Conditional,
            Overall::Inconclusive => Computed::Inconclusive,
        };
        rows.push(Row {
            prediction: a.prediction.clone(),
            computed,
            outcome: outcome(a.prediction.verdict, computed),
            states,
        });
    }
    let line = |k: usize| match p.hypotheses.get(r.uses[k].key) {
        Some(v) => format!(
            "{}: {} (as the predictions say)",
            r.uses[k].key,
            assumed(*v)
        ),
        None => use_line(sk, &r.uses, k),
    };
    let mut all = sizes(p)?;
    all.extend(given.params.iter().cloned());
    for x in sk.params() {
        all.entry(x.name.clone()).or_insert(x.default);
    }
    Ok(Compared {
        hypotheses: (0..r.uses.len()).map(line).collect(),
        sizes: all,
        rows,
    })
}
