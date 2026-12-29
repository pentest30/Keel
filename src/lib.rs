//! Keel — Architecture Synthesis & Trade-off Engine.
//!
//! The core has no dependency on UI, HTTP or persistence.

pub mod ablation;
pub mod bundle;
pub mod catalog;
pub mod compare;
pub mod control;
pub mod dossier;
pub mod effect_order;
pub mod effects;
pub mod engine;
pub mod evidence;
pub mod exceptions;
pub mod explore;
pub mod hypotheses;
pub mod library;
pub mod liveness;
pub mod mcp;
pub mod migrate;
pub mod model;
pub mod pareto;
pub mod predictions;
pub mod protocol;
pub mod recognize;
pub mod reconstruction;
pub mod repair;
pub mod report;
pub mod server;
pub mod sim;
pub mod sketch;
pub mod sketch_file;
pub mod sketch_interp;
pub mod sketch_lang;
pub mod sketch_predictions;
pub mod sketch_presence;
pub mod sketch_replay;
pub mod sketch_report;
pub mod sketch_saga;
pub mod sketch_ways;
pub mod sourcing;
pub mod spec;
pub mod synthesis;
pub mod unknowns;
pub mod verify;
pub mod web;

/// Engine and model version: results are reproducible for identical inputs and version.
pub const ENGINE_VERSION: &str = concat!("keel-core/", env!("CARGO_PKG_VERSION"), " model/5");

use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RunReport {
    pub engine_version: String,
    pub problem: spec::Problem,
    pub candidates: Vec<verify::CandidateReport>,
    /// Candidates whose verdict is VERIFIED; empty means "no valid solution" in this set.
    pub admissible: Vec<String>,
}

pub fn run(problem: &spec::Problem, protocols: &[protocol::Protocol]) -> RunReport {
    let candidates: Vec<verify::CandidateReport> = protocols
        .iter()
        .map(|p| {
            let mut report = verify::verify(problem, p);
            report.evidence = evidence::summarize(problem, p);
            report
        })
        .collect();
    let admissible = candidates
        .iter()
        .filter(|c| c.verdict == verify::Verdict::Verified)
        .map(|c| c.protocol.id.clone())
        .collect();
    RunReport {
        engine_version: ENGINE_VERSION.into(),
        problem: problem.clone(),
        candidates,
        admissible,
    }
}
