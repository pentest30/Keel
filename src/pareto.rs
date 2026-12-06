//! Multi-objective comparison (FR-07): Pareto dominance with noise-aware and
//! missing-data-aware comparisons, optional disclosed weighted ranking, and sensitivity.

use crate::sim::stats::{MetricId, Obs, Stat};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Minimize,
    Maximize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Objective {
    pub metric: MetricId,
    pub direction: Direction,
}

impl Objective {
    pub fn natural(metric: MetricId) -> Objective {
        Objective {
            metric,
            direction: if metric.higher_is_better() {
                Direction::Maximize
            } else {
                Direction::Minimize
            },
        }
    }
}

pub fn default_objectives() -> Vec<Objective> {
    [
        MetricId::AcceptanceRate,
        MetricId::AcceptanceLatencyP99,
        MetricId::ConvergenceLatencyP99,
        MetricId::PeakBacklog,
        MetricId::PeakStorage,
        MetricId::RecoveryTime,
        MetricId::DuplicateEffects,
        MetricId::Cost,
    ]
    .into_iter()
    .map(Objective::natural)
    .collect()
}

/// Parses `metric[:min|:max],...`; the direction defaults to the metric's natural one.
pub fn parse_objectives(s: &str) -> Result<Vec<Objective>, String> {
    s.split(',')
        .filter(|x| !x.trim().is_empty())
        .map(|item| {
            let (name, dir) = match item.trim().split_once(':') {
                Some((n, d)) => (n, Some(d)),
                None => (item.trim(), None),
            };
            let metric = MetricId::parse(name).ok_or_else(|| {
                let all: Vec<&str> = MetricId::ALL.iter().map(|m| m.key()).collect();
                format!("unknown metric '{name}'; known: {}", all.join(", "))
            })?;
            let direction = match dir {
                None => Objective::natural(metric).direction,
                Some("min") => Direction::Minimize,
                Some("max") => Direction::Maximize,
                Some(d) => return Err(format!("direction must be min or max, got '{d}'")),
            };
            Ok(Objective { metric, direction })
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Cmp {
    Better,
    Worse,
    /// Equal, or the difference is within the noise of the repetitions.
    Tie,
    Incomparable(String),
}

/// Compares `a` to `b` on one objective. With repetitions, a difference counts only
/// beyond twice the combined standard error of the two means.
pub fn compare_stat(a: &Stat, b: &Stat, dir: Direction) -> Cmp {
    let sign = |better: bool| if better { Cmp::Better } else { Cmp::Worse };
    match (a.summary_obs(), b.summary_obs()) {
        (Obs::Missing(r), _) | (_, Obs::Missing(r)) => Cmp::Incomparable(r),
        (Obs::Infinite, Obs::Infinite) => Cmp::Tie,
        (Obs::Infinite, Obs::Value(_)) => sign(dir == Direction::Maximize),
        (Obs::Value(_), Obs::Infinite) => sign(dir == Direction::Minimize),
        (Obs::Value(x), Obs::Value(y)) => {
            let noise = 2.0 * (a.std_error().powi(2) + b.std_error().powi(2)).sqrt();
            let tol = noise.max(1e-9 * x.abs().max(y.abs()).max(1.0));
            let diff = match dir {
                Direction::Maximize => x - y,
                Direction::Minimize => y - x,
            };
            if diff > tol {
                Cmp::Better
            } else if diff < -tol {
                Cmp::Worse
            } else {
                Cmp::Tie
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Dominated {
    pub id: String,
    pub dominated_by: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Incomparability {
    pub a: String,
    pub b: String,
    pub metric: MetricId,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ParetoResult {
    /// Objectives actually compared.
    pub objectives: Vec<Objective>,
    /// Selected objectives missing for every design (not applicable to this workload),
    /// with the reason; they are left out of the comparison and reported, not fabricated.
    pub not_applicable: Vec<(MetricId, String)>,
    /// Designs no other design dominates (inspect all of them).
    pub frontier: Vec<String>,
    /// Dominated designs remain inspectable (AC-15).
    pub dominated: Vec<Dominated>,
    /// Pairs that could not be compared because a selected metric is missing.
    pub incomparable: Vec<Incomparability>,
}

pub type Summaries<'a> = Vec<(&'a str, &'a BTreeMap<MetricId, Stat>)>;

/// `a` dominates `b`: no objective incomparable, none worse, at least one better.
pub fn dominates(
    a: &BTreeMap<MetricId, Stat>,
    b: &BTreeMap<MetricId, Stat>,
    objs: &[Objective],
) -> bool {
    let mut better = false;
    for o in objs {
        match compare_stat(&a[&o.metric], &b[&o.metric], o.direction) {
            Cmp::Worse | Cmp::Incomparable(_) => return false,
            Cmp::Better => better = true,
            Cmp::Tie => {}
        }
    }
    better
}

pub fn pareto(designs: &Summaries, objs: &[Objective]) -> ParetoResult {
    let mut not_applicable = Vec::new();
    let mut active = Vec::new();
    for o in objs {
        let reasons: Vec<Option<String>> = designs
            .iter()
            .map(|(_, s)| match s[&o.metric].summary_obs() {
                Obs::Missing(r) => Some(r),
                _ => None,
            })
            .collect();
        if !designs.is_empty() && reasons.iter().all(Option::is_some) {
            not_applicable.push((o.metric, reasons[0].clone().unwrap()));
        } else {
            active.push(*o);
        }
    }
    let objs = &active[..];
    let mut frontier = Vec::new();
    let mut dominated = Vec::new();
    let mut incomparable = Vec::new();
    for (i, (a, sa)) in designs.iter().enumerate() {
        let by: Vec<String> = designs
            .iter()
            .filter(|(b, sb)| b != a && dominates(sb, sa, objs))
            .map(|(b, _)| b.to_string())
            .collect();
        if by.is_empty() {
            frontier.push(a.to_string());
        } else {
            dominated.push(Dominated {
                id: a.to_string(),
                dominated_by: by,
            });
        }
        for (b, sb) in designs.iter().skip(i + 1) {
            for o in objs {
                if let Cmp::Incomparable(reason) =
                    compare_stat(&sa[&o.metric], &sb[&o.metric], o.direction)
                {
                    incomparable.push(Incomparability {
                        a: a.to_string(),
                        b: b.to_string(),
                        metric: o.metric,
                        reason,
                    });
                }
            }
        }
    }
    ParetoResult {
        objectives: objs.to_vec(),
        not_applicable,
        frontier,
        dominated,
        incomparable,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Score {
    pub id: String,
    pub score: Option<f64>,
    pub excluded_reason: Option<String>,
    /// Normalized value in [0, 1] per objective (1 = best among the scored designs).
    pub normalized: Vec<(MetricId, f64)>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Ranking {
    pub weights: Vec<(MetricId, f64)>,
    pub normalization: String,
    pub scores: Vec<Score>,
}

impl Ranking {
    /// All designs sharing the best score (ties are reported, never broken arbitrarily).
    pub fn winners(&self) -> Vec<String> {
        let Some(best) = self.scores.first().and_then(|s| s.score) else {
            return Vec::new();
        };
        self.scores
            .iter()
            .filter(|s| s.score.is_some_and(|v| (best - v).abs() <= 1e-12))
            .map(|s| s.id.clone())
            .collect()
    }
}

/// Weighted score over `designs` (normally the frontier). Weights are normalized to sum
/// to 1. Each objective is min-max normalized across the scored designs so that 1 is
/// the best observed value; an infinite value scores 0; a design with a missing value
/// on a weighted objective is not scored (never treated as equivalent).
pub fn rank(designs: &Summaries, objs: &[Objective], weights: &[(MetricId, f64)]) -> Ranking {
    let total: f64 = weights.iter().map(|(_, w)| w).sum();
    let weights: Vec<(MetricId, f64)> = weights
        .iter()
        .filter(|(m, w)| *w > 0.0 && objs.iter().any(|o| o.metric == *m))
        .map(|(m, w)| (*m, w / total))
        .collect();
    let mut scores = Vec::new();
    let mut ranges: BTreeMap<MetricId, (f64, f64)> = BTreeMap::new();
    for (m, _) in &weights {
        let vals: Vec<f64> = designs
            .iter()
            .filter_map(|(_, s)| match s[m].summary_obs() {
                Obs::Value(v) => Some(v),
                _ => None,
            })
            .collect();
        if let (Some(lo), Some(hi)) = (
            vals.iter().copied().reduce(f64::min),
            vals.iter().copied().reduce(f64::max),
        ) {
            ranges.insert(*m, (lo, hi));
        }
    }
    for (id, s) in designs {
        let mut total = 0.0;
        let mut normalized = Vec::new();
        let mut excluded = None;
        for (m, w) in &weights {
            let dir = objs.iter().find(|o| o.metric == *m).unwrap().direction;
            let n = match s[m].summary_obs() {
                Obs::Missing(r) => {
                    excluded = Some(format!("{} missing: {r}", m.key()));
                    break;
                }
                Obs::Infinite => 0.0,
                Obs::Value(v) => {
                    let (lo, hi) = ranges[m];
                    if hi == lo {
                        1.0
                    } else if dir == Direction::Maximize {
                        (v - lo) / (hi - lo)
                    } else {
                        (hi - v) / (hi - lo)
                    }
                }
            };
            normalized.push((*m, n));
            total += w * n;
        }
        scores.push(Score {
            id: id.to_string(),
            score: excluded.is_none().then_some(total),
            excluded_reason: excluded,
            normalized,
        });
    }
    scores.sort_by(|a, b| {
        b.score
            .unwrap_or(f64::NEG_INFINITY)
            .total_cmp(&a.score.unwrap_or(f64::NEG_INFINITY))
            .then(a.id.cmp(&b.id))
    });
    Ranking {
        weights,
        normalization:
            "min-max across the scored designs per objective (1 = best observed, 0 = worst; \
                        infinite = 0); weighted sum with weights normalized to 1"
                .into(),
        scores,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PrioritySensitivity {
    pub emphasis: String,
    /// Best-scoring designs; more than one means a tie.
    pub winners: Vec<String>,
}

/// Winner under equal weights, and with half of the weight on each objective in turn.
pub fn priority_sensitivity(designs: &Summaries, objs: &[Objective]) -> Vec<PrioritySensitivity> {
    let n = objs.len() as f64;
    let mut out = vec![PrioritySensitivity {
        emphasis: "equal weights".into(),
        winners: rank(
            designs,
            objs,
            &objs.iter().map(|o| (o.metric, 1.0)).collect::<Vec<_>>(),
        )
        .winners(),
    }];
    if objs.len() > 1 {
        for o in objs {
            let w: Vec<(MetricId, f64)> = objs
                .iter()
                .map(|x| {
                    (
                        x.metric,
                        if x.metric == o.metric {
                            0.5
                        } else {
                            0.5 / (n - 1.0)
                        },
                    )
                })
                .collect();
            out.push(PrioritySensitivity {
                emphasis: format!("50% on {}", o.metric.key()),
                winners: rank(designs, objs, &w).winners(),
            });
        }
    }
    out
}
