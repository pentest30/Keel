//! The Keel tools: their MCP definitions and implementations.
//!
//! Inputs are the documents the CLI reads (problem, protocol, workload), given inline
//! as JSON objects or as file paths. Outputs are structured JSON summaries of the
//! engine's reports. A modelling error (invalid JSON, unknown primitive, invalid
//! problem) is a tool error the caller can correct, never a protocol failure.

use super::{RpcError, schema};
use crate::ENGINE_VERSION;
use crate::ablation::{Cause, JudgedProperty, Judgement, Premise, Support};
use crate::catalog;
use crate::compare::{ComparisonReport, ComparisonRequest, compare_designs, validate_request};
use crate::control::Control;
use crate::engine::{Design, Outcome, SynthesisReport, find_candidate, synthesize_ctl};
use crate::migrate::{MigrationOutcome, MigrationReport, SCOPE, closest_repair, migrate};
use crate::protocol::{Dedup, Protocol, Step, Worker};
use crate::recognize::recognize;
use crate::repair::{Edit, Repair, RepairOutcome, RepairReport, repair_ctl};
use crate::sim::config::{PRESETS, Workload, preset};
use crate::sim::stats::MetricId;
use crate::spec::{
    Authority, Capability, Domain, FailureModel, Limits, PROBLEM_SCHEMA, Problem, Requirements, Tri,
};
use crate::unknowns::{Decision, Fact, UnknownsOutcome, UnknownsReport, all_facts, unknowns};
use crate::verify::{CandidateReport, CapabilityFinding, Counterexample, Verdict, short_reasons};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// A tool's structured result, or a message explaining what to correct.
type ToolResult = Result<Value, String>;

const PROBLEM_HINT: &str = "Call keel_schema with part \"problem\" for the expected shape.";
const PROTOCOL_HINT: &str = "Call keel_schema with part \"protocol\" for the expected shape.";

pub(super) fn call(
    name: &str,
    args: &Map<String, Value>,
    ctl: &Control,
) -> Result<ToolResult, RpcError> {
    let a = Args {
        tool: name,
        map: args,
    };
    Ok(match name {
        "keel_verify" => verify_tool(&a),
        "keel_synthesize" => synthesize_tool(&a, ctl),
        "keel_repair" => repair_tool(&a, ctl),
        "keel_migrate" => migrate_tool(&a, ctl),
        "keel_unknowns" => unknowns_tool(&a),
        "keel_ablate" => ablate_tool(&a),
        "keel_catalog" => catalog_tool(&a),
        "keel_compare" => compare_tool(&a, ctl),
        "keel_schema" => schema_tool(&a),
        _ => {
            return Err(RpcError::invalid_params(format!("Unknown tool: {name}")));
        }
    })
}

// --------------------------------------------------------------------------- definitions

fn problem_inputs() -> Vec<(&'static str, Value)> {
    vec![
        (
            "problem",
            json!({"type": "object", "description": "Inline problem (keel.problem/0.1). Shape: keel_schema part=problem. Give exactly one of problem, problem_file, scenario."}),
        ),
        (
            "problem_file",
            json!({"type": "string", "description": "Path to a problem JSON file (absolute, or relative to the server's working directory)."}),
        ),
        (
            "scenario",
            json!({"type": "string", "enum": catalog::SCENARIOS, "description": "A built-in scenario problem (see keel_catalog)."}),
        ),
    ]
}

fn input_schema(props: Vec<(&'static str, Value)>) -> Value {
    let properties: Map<String, Value> = props.into_iter().map(|(k, v)| (k.into(), v)).collect();
    json!({"type": "object", "properties": properties, "additionalProperties": false})
}

fn output_schema(props: &[(&str, &str)], optional: &[(&str, &str)]) -> Value {
    let mut properties = Map::new();
    for (k, t) in props.iter().chain(optional) {
        properties.insert((*k).into(), json!({"type": t}));
    }
    let required: Vec<&str> = props.iter().map(|(k, _)| *k).collect();
    json!({"type": "object", "properties": properties, "required": required})
}

fn read_only() -> Value {
    json!({"readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false})
}

pub(super) fn definitions() -> Vec<Value> {
    let max_steps = json!({"type": "integer", "minimum": 1, "maximum": 4, "description": "Override limits.max_steps: request-path steps per synthesized candidate. 1 or 2 is fast; 3 (the default) can take tens of seconds."});
    let mut verify_in = problem_inputs();
    verify_in.extend([
        ("protocol", json!({"type": "object", "description": "Inline protocol (design). Shape: keel_schema part=protocol; id, name and description may be omitted. Give exactly one of protocol, protocol_file, protocol_id."})),
        ("protocol_file", json!({"type": "string", "description": "Path to a protocol JSON file."})),
        ("protocol_id", json!({"type": "string", "description": "A catalog id (keel_catalog, e.g. \"outbox\") or a synthesized candidate id (keel_synthesize, e.g. \"db:C.ceo|orelay|dedup\")."})),
        ("traces", json!({"type": "boolean", "default": true, "description": "Include the counterexample trace of each violated property."})),
    ]);
    let mut synth_in = problem_inputs();
    synth_in.extend([
        ("max_steps", max_steps.clone()),
        ("verbose", json!({"type": "boolean", "default": false, "description": "Also return the pruning rules applied during enumeration, with counts and examples."})),
        ("traces", json!({"type": "boolean", "default": false, "description": "Include the counterexample trace of each rejection group's example."})),
    ]);
    let design_in = |keys: [&'static str; 3], what: &str, rule: &str| {
        let [inline, file, id] = keys;
        vec![
            (
                inline,
                json!({"type": "object", "description": format!("{what}, inline (keel_schema part=protocol; id, name and description may be omitted). {rule}")}),
            ),
            (
                file,
                json!({"type": "string", "description": format!("{what}: path to a protocol JSON file.")}),
            ),
            (
                id,
                json!({"type": "string", "description": format!("{what}: a catalog id (keel_catalog, e.g. \"outbox\") or a synthesized candidate id (keel_synthesize).")}),
            ),
        ]
    };
    let current = ["protocol", "protocol_file", "protocol_id"];
    let one_current = "Give exactly one of protocol, protocol_file, protocol_id.";
    let mut repair_in = problem_inputs();
    repair_in.extend(design_in(current, "The current design", one_current));
    repair_in.extend([
        ("max_steps", max_steps.clone()),
        ("slack", json!({"type": "integer", "minimum": 0, "maximum": 3, "default": 0, "description": "Also keep the repairs up to this many changes beyond the closest one of each verdict."})),
    ]);
    let mut migrate_in = problem_inputs();
    migrate_in.extend(design_in(current, "The current design", one_current));
    migrate_in.extend(design_in(
        ["target", "target_file", "target_id"],
        "The target design",
        "Give at most one of target, target_file, target_id; with none, the target is the closest repair (as keel_repair finds it).",
    ));
    migrate_in.extend([
        ("order", json!({"type": "array", "items": {"type": "integer", "minimum": 1}, "description": "A plan to check instead of searching one: every change number of changes[] exactly once, e.g. [2, 1, 3]."})),
        ("max_steps", max_steps.clone()),
    ]);
    let fact_ids: Vec<String> = all_facts().into_iter().map(Fact::id).collect();
    let mut unknowns_in = problem_inputs();
    unknowns_in.extend(design_in(current, "The design", one_current));
    unknowns_in.extend([
        ("unknowns", json!({"type": "array", "items": {"type": "string", "enum": fact_ids}, "description": "Facts nobody knows yet, named as in the JSON: design.dedup (does the consumer deduplicate), design.acks_failures (does it acknowledge a delivery whose handler failed), failures.<name> (failures.max_crashes: \"yes\" is the declared bound, at least 1) and capability.<name>. Capabilities the problem declares unknown and the design needs are added automatically."})),
        ("combinations", json!({"type": "boolean", "default": false, "description": "Also return the verdict and reasons of every combination of answers."})),
    ]);
    let mut ablate_in = problem_inputs();
    ablate_in.extend(design_in(current, "The design", one_current));
    ablate_in.push((
        "pairs",
        json!({"type": "boolean", "default": true, "description": "Also withdraw every pair of modeled hypotheses, to find the violations that need two exclusions lifted together (a commit whose response is lost and that a retry commits again). Up to 36 more verifications."}),
    ));
    let metric_keys: Vec<&str> = MetricId::ALL.iter().map(|m| m.key()).collect();
    let mut compare_in = problem_inputs();
    compare_in.extend([
        ("max_steps", max_steps),
        ("workload", json!({"type": ["string", "object"], "description": format!("A preset name ({}; default outage-benchmark) or an inline keel.workload/0.1 object (keel_schema part=workload).", PRESETS.join(", "))})),
        ("workload_file", json!({"type": "string", "description": "Path to a workload JSON file (instead of workload)."})),
        ("objectives", json!({"type": "array", "items": {"type": "string"}, "description": format!("Pareto objectives as \"metric\" or \"metric:min|max\"; default: the standard set. Metrics: {}.", metric_keys.join(", "))})),
        ("weights", json!({"type": "object", "additionalProperties": {"type": "number", "minimum": 0}, "description": "Optional priorities {metric: weight} on selected objectives, for a disclosed weighted ranking of the frontier."})),
        ("workload_sensitivity", json!({"type": "boolean", "default": false, "description": "Re-run under scaled arrival rates and outage durations and report whether the frontier changes."})),
        ("include", json!({"type": "array", "items": {"type": "string"}, "description": "Catalog protocol ids to add to the comparison (they must verify)."})),
    ]);

    vec![
        json!({
            "name": "keel_verify",
            "title": "Verify one design",
            "description": "Model-check ONE design (protocol) against a problem, exploring every interleaving of a finite model with crashes, retries, rollbacks and lost acknowledgements. The verdict comes from a hypothesis ablation: the design is verified with every hypothesis asserted, then with each one withdrawn, and each pair of modeled ones; a hypothesis a property may need is a premise, supported by a source (problem evidence['assumes.<name>']), contradicted (problem contradicted_by) or neither. Verdicts: VERIFIED (every checked property holds and each of its premises has a source), CONDITIONAL (holds, but conditional[] lists premises without a source, or a capability in unknown_capabilities is declared 'unknown'), REJECTED (violated[] names the property, e.g. INV-04, with its counterexample: it fails with every hypothesis, or it needs one the sources contradict; or a needed capability is declared 'no', or the authority is not allowed), UNKNOWN (unknown[]: a mechanism declared outside_model, or a contradicted hypothesis Keel does not model) or INCONCLUSIVE (state budget reached). worst_case gives the verdict with every hypothesis withdrawn, as information. Each verified property gives depends_on: its sourced premises, capabilities and turned-off failures. Also returns every property's verdict, the capabilities the design needs, exploration statistics and the modelling assumptions. Problem: one of problem / problem_file / scenario. Design: one of protocol / protocol_file / protocol_id. JSON shapes: keel_schema.",
            "inputSchema": input_schema(verify_in),
            "outputSchema": output_schema(
                &[("engine_version", "string"), ("problem", "string"), ("summary", "string"), ("verdict", "string"), ("reasons", "array"), ("candidate", "object"), ("violated", "array"), ("unknown_capabilities", "array"), ("unavailable_capabilities", "array"), ("inconclusive", "array"), ("properties", "array"), ("conditional", "array"), ("depends_on", "array"), ("worst_case", "object"), ("capabilities", "array"), ("exploration", "object"), ("ablation_runs", "integer"), ("assumptions", "array")],
                &[],
            ),
            "annotations": read_only(),
        }),
        json!({
            "name": "keel_synthesize",
            "title": "Synthesize designs",
            "description": "Derive designs from the problem alone: compose every request path of up to max_steps primitives with every worker set and dedup tactic, verify each candidate, merge identical models, and return the minimal VERIFIED designs, the minimal CONDITIONAL designs with the unknown capabilities they depend on, and the rejected designs grouped by the first property they violate (count and an example). When no design is admissible, relaxations lists the minimal sets of constraints to drop or capabilities to make available that would admit one. Each design includes its protocol JSON and id, usable with keel_verify. Pruning-rule statistics only with verbose=true.",
            "inputSchema": input_schema(synth_in),
            "outputSchema": output_schema(
                &[("engine_version", "string"), ("problem", "string"), ("outcome", "string"), ("summary", "string"), ("counts", "object"), ("search", "object"), ("minimal_verified", "array"), ("minimal_conditional", "array"), ("relaxations", "array"), ("relaxations_bounded", "boolean"), ("rejections", "array")],
                &[("pruning", "array")],
            ),
            "annotations": read_only(),
        }),
        json!({
            "name": "keel_repair",
            "title": "Repair an existing design",
            "description": "Find the smallest changes that make an existing design admissible. Verifies the current design, enumerates the same candidate space as keel_synthesize (request paths up to max_steps, extended to the current design's length up to 4), verifies every candidate and ranks the admissible ones by edit distance from the current design: one change per inserted, removed or replaced request-path step, per added, removed or changed worker, for the dedup tactic and for the authority. Returns the closest VERIFIED repairs and, unless the current design is already CONDITIONAL, the closest CONDITIONAL ones with the unknown capabilities they depend on; each with its changes in plain words, its recognized pattern and its protocol JSON (usable with keel_verify, or as the target of keel_migrate). The distance only orders the results: every verdict comes from the verifier. Takes about as long as a synthesis at the same max_steps; a cancelled call stops at the next candidate.",
            "inputSchema": input_schema(repair_in),
            "outputSchema": output_schema(
                &[("engine_version", "string"), ("problem", "string"), ("summary", "string"), ("outcome", "string"), ("current", "object"), ("verified_repairs", "array"), ("conditional_repairs", "array"), ("search", "object")],
                &[],
            ),
            "annotations": read_only(),
        }),
        json!({
            "name": "keel_migrate",
            "title": "Order a migration between two designs",
            "description": "Order the changes from the current design to a target so that no intermediate design breaks what held before it: a migration is deployed one change at a time and each intermediate design runs for a while. Verifies the design for every combination of the changes (at most 10 changes, 1024 designs) and searches the orders for one without regression. A property holds when VERIFIED or CONDITIONAL; a capability declared unavailable or an authority the problem forbids counts as broken. Ties go to the order that fixes earliest, then to expand, switch, contract (additions first, removals last). Without a target, the closest repair is used. With order, checks that plan instead: it is rejected at its first regressing step, with what breaks, the verifier's evidence and a safe order when one exists. Each intermediate design is verified on its own: records still pending at a switch are not modeled.",
            "inputSchema": input_schema(migrate_in),
            "outputSchema": output_schema(
                &[("engine_version", "string"), ("problem", "string"), ("summary", "string"), ("outcome", "string"), ("start", "object"), ("target", "object"), ("target_source", "string"), ("changes", "array"), ("order", "array"), ("regressions", "integer"), ("steps", "array"), ("unsafe_first", "array"), ("designs_verified", "integer"), ("scope", "string")],
                &[("safe_order", "array")],
            ),
            "annotations": read_only(),
        }),
        json!({
            "name": "keel_unknowns",
            "title": "Find which unknown facts decide the verdict",
            "description": "Verify one design under every combination of answers to facts nobody knows yet (does the consumer deduplicate, can an acknowledgement be lost, can the application crash, is a capability available) and return the shortest tree of questions that settles the verdict, each leaf with its verdict and reasons, plus the questions that never change it (not worth asking). Keel never invents an answer: use it when a verdict is CONDITIONAL, or when a model of a running system mixes checked facts with guesses, to know which facts to establish first. Capabilities the problem declares unknown are asked automatically when the design needs them. At most 256 combinations, each fully verified.",
            "inputSchema": input_schema(unknowns_in),
            "outputSchema": output_schema(
                &[("engine_version", "string"), ("problem", "string"), ("design", "string"), ("summary", "string"), ("outcome", "string"), ("decision", "object"), ("decisive", "array"), ("not_worth_asking", "array"), ("questions", "array"), ("counts", "object")],
                &[("combinations", "array")],
            ),
            "annotations": read_only(),
        }),
        json!({
            "name": "keel_ablate",
            "title": "Find which hypotheses each property needs",
            "description": "Verify one design with every hypothesis asserted, then once with each applicable hypothesis withdrawn (the others asserted) and, by default, once with each pair of modeled hypotheses withdrawn. Returns a table property x hypothesis: needed (REJECTED without it, with the counterexample: the trace the hypothesis excluded), not_needed (still VERIFIED), inconclusive (budget reached), unmodeled (UNKNOWN: Keel does not model the hypothesis, so it cannot tell), fails_anyway (the property fails even with every hypothesis). joint lists the violations that need a pair withdrawn, neither alone. The problem's own assumes is ignored; its bounds, failures and capabilities are kept. Use it on a VERIFIED design to see which hypotheses the verdict really rests on, and which deserve evidence.",
            "inputSchema": input_schema(ablate_in),
            "outputSchema": output_schema(
                &[("engine_version", "string"), ("problem", "string"), ("design", "string"), ("summary", "string"), ("hypotheses", "array"), ("not_applicable", "array"), ("rows", "array"), ("pairs_checked", "boolean"), ("joint", "array"), ("runs", "array")],
                &[],
            ),
            "annotations": read_only(),
        }),
        json!({
            "name": "keel_catalog",
            "title": "Reference designs and scenarios",
            "description": "List Keel's reference protocols: known patterns (Transactional Outbox, CDC with event reconstruction, Listen to Yourself, Commit-Gated Messaging, event sourcing on a journal) and unsafe variants kept as negative controls, each with its structure (authority, steps, workers, dedup), recognized pattern, tactics and required capabilities; and the built-in scenario problems. Pass id for a single protocol. A catalog protocol can be verified with keel_verify protocol_id, or copied and modified as an inline protocol.",
            "inputSchema": input_schema(vec![(
                "id",
                json!({"type": "string", "description": "A catalog protocol id; omit to list everything."}),
            )]),
            "outputSchema": output_schema(&[("protocols", "array")], &[("scenarios", "array")]),
            "annotations": read_only(),
        }),
        json!({
            "name": "keel_compare",
            "title": "Simulate and compare verified designs",
            "description": "Synthesize the problem, then simulate its minimal VERIFIED designs (with their bounded-retention variants and any included catalog designs) under one workload with common random numbers, and compare them: per-design metrics (mean, std dev, min, max over repetitions), Pareto frontier over the objectives (dominated designs stay listed), optional weighted ranking, sensitivity to priorities and, on request, to arrival rate and outage durations. CONDITIONAL designs are listed in skipped, never ranked. Results are modelled estimates under the declared workload, not production benchmarks. Use max_steps to bound the synthesis.",
            "inputSchema": input_schema(compare_in),
            "outputSchema": output_schema(
                &[("engine_version", "string"), ("problem", "string"), ("workload", "string"), ("synthesis_outcome", "string"), ("summary", "string"), ("designs", "array"), ("skipped", "array"), ("pareto", "object"), ("priority_sensitivity", "array"), ("workload_sensitivity", "array"), ("metric_units", "object"), ("note", "string")],
                &[("ranking", "object")],
            ),
            "annotations": read_only(),
        }),
        json!({
            "name": "keel_schema",
            "title": "Describe Keel's JSON",
            "description": "Describe the JSON Keel reads, so a valid model can be written without the source code: the problem document (authorities, capabilities yes/no/unknown, requirements, domain, failures, limits), the protocol document (authority, request-path primitives, workers, dedup, with an example of each), the properties INV-xx and LIV-xx with the requirement that enables each, what each verdict means, the codes in synthesized candidate ids, and the workload and metrics used by keel_compare.",
            "inputSchema": input_schema(vec![(
                "part",
                json!({"type": "string", "enum": schema::PARTS, "default": "all", "description": "Restrict the answer to one part."}),
            )]),
            "outputSchema": {"type": "object"},
            "annotations": read_only(),
        }),
    ]
}

// ----------------------------------------------------------------------------- arguments

struct Args<'a> {
    tool: &'a str,
    map: &'a Map<String, Value>,
}

impl Args<'_> {
    /// Rejects arguments the tool does not know, so a misspelt option is not ignored.
    fn only(&self, allowed: &[&str]) -> Result<(), String> {
        match self.map.keys().find(|k| !allowed.contains(&k.as_str())) {
            Some(k) => Err(format!(
                "{}: unknown argument '{k}'; accepted: {}",
                self.tool,
                allowed.join(", ")
            )),
            None => Ok(()),
        }
    }

    /// A present, non-null argument.
    fn get(&self, k: &str) -> Option<&Value> {
        self.map.get(k).filter(|v| !v.is_null())
    }

    fn flag(&self, k: &str, default: bool) -> Result<bool, String> {
        match self.get(k) {
            None => Ok(default),
            Some(Value::Bool(b)) => Ok(*b),
            Some(v) => Err(format!("argument '{k}' must be true or false, found {v}")),
        }
    }

    fn text(&self, k: &str) -> Result<Option<&str>, String> {
        match self.get(k) {
            None => Ok(None),
            Some(Value::String(s)) => Ok(Some(s)),
            Some(v) => Err(format!("argument '{k}' must be a string, found {v}")),
        }
    }

    fn int(&self, k: &str, min: u64, max: u64) -> Result<Option<usize>, String> {
        match self.get(k) {
            None => Ok(None),
            Some(v) => match v.as_u64() {
                Some(n) if (min..=max).contains(&n) => Ok(Some(n as usize)),
                _ => Err(format!(
                    "argument '{k}' must be an integer from {min} to {max}, found {v}"
                )),
            },
        }
    }

    fn strings(&self, k: &str) -> Result<Vec<String>, String> {
        match self.get(k) {
            None => Ok(Vec::new()),
            Some(Value::Array(items)) => items
                .iter()
                .map(|x| {
                    x.as_str()
                        .map(String::from)
                        .ok_or_else(|| format!("argument '{k}' must be an array of strings"))
                })
                .collect(),
            Some(v) => Err(format!(
                "argument '{k}' must be an array of strings, found {v}"
            )),
        }
    }

    /// An array of change numbers (1, 2, ...).
    fn numbers(&self, k: &str) -> Result<Option<Vec<usize>>, String> {
        let bad = |v: &Value| {
            format!("argument '{k}' must be an array of change numbers (1, 2, ...), found {v}")
        };
        match self.get(k) {
            None => Ok(None),
            Some(Value::Array(items)) => items
                .iter()
                .map(|x| {
                    x.as_u64()
                        .filter(|n| *n >= 1)
                        .map(|n| n as usize)
                        .ok_or_else(|| bad(x))
                })
                .collect::<Result<Vec<_>, _>>()
                .map(Some),
            Some(v) => Err(bad(v)),
        }
    }

    /// An inline JSON document. A string holding a JSON object is accepted as well.
    fn document(&self, k: &str) -> Result<Option<Value>, String> {
        match self.get(k) {
            None => Ok(None),
            Some(v @ Value::Object(_)) => Ok(Some(v.clone())),
            Some(Value::String(s)) => match serde_json::from_str::<Value>(s) {
                Ok(v @ Value::Object(_)) => Ok(Some(v)),
                Ok(_) => Err(format!("argument '{k}' must be a JSON object")),
                Err(e) => Err(format!("argument '{k}' is not valid JSON: {e}")),
            },
            Some(v) => Err(format!("argument '{k}' must be a JSON object, found {v}")),
        }
    }

    /// Exactly one of `keys` must be present.
    fn one_of<'k>(&self, keys: &[&'k str], explain: &str) -> Result<&'k str, String> {
        let given: Vec<&str> = keys
            .iter()
            .copied()
            .filter(|k| self.get(k).is_some())
            .collect();
        match given.as_slice() {
            [one] => Ok(*one),
            [] => Err(format!("give one of {explain}")),
            many => Err(format!(
                "give only one of {explain}; found {}",
                many.join(" and ")
            )),
        }
    }
}

fn read_json(path: &str, what: &str) -> Result<Value, String> {
    let text =
        std::fs::read_to_string(path).map_err(|e| format!("cannot read {what} '{path}': {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("{what} '{path}' is not valid JSON: {e}"))
}

/// The first section of `v` that fails to parse as `T`, with the error.
fn section<T: DeserializeOwned>(v: &Value, key: &str) -> Option<String> {
    let x = v.get(key)?;
    serde_json::from_value::<T>(x.clone())
        .err()
        .map(|e| format!("{key}: {e}"))
}

// ------------------------------------------------------------------------------ problems

fn load_problem(a: &Args) -> Result<Problem, String> {
    let source = a.one_of(
        &["problem", "problem_file", "scenario"],
        &format!(
            "problem (an inline keel.problem/0.1 object), problem_file (a path) or scenario ({})",
            catalog::SCENARIOS.join(", ")
        ),
    )?;
    let mut p = match source {
        "scenario" => {
            let name = a.text("scenario")?.unwrap_or_default();
            catalog::scenario(name).ok_or_else(|| {
                format!(
                    "unknown scenario '{name}'; available: {}",
                    catalog::SCENARIOS.join(", ")
                )
            })?
        }
        "problem_file" => {
            let path = a.text("problem_file")?.unwrap_or_default();
            parse_problem(read_json(path, "problem_file")?)?
        }
        _ => parse_problem(a.document("problem")?.unwrap_or_default())?,
    };
    if let Some(n) = a.int("max_steps", 1, 4)? {
        p.limits.max_steps = n;
    }
    p.validate()
        .map_err(|e| format!("invalid problem: {}. {PROBLEM_HINT}", e.join("; ")))?;
    Ok(p)
}

/// Parses a problem; `schema` and `name` are filled in when absent.
fn parse_problem(mut v: Value) -> Result<Problem, String> {
    let Some(obj) = v.as_object_mut() else {
        return Err(format!("a problem must be a JSON object. {PROBLEM_HINT}"));
    };
    obj.entry("schema").or_insert_with(|| json!(PROBLEM_SCHEMA));
    obj.entry("name")
        .or_insert_with(|| json!("unnamed problem"));
    serde_json::from_value::<Problem>(v.clone()).map_err(|e| {
        let at = section::<Vec<Authority>>(&v, "allowed_authorities")
            .or_else(|| section::<BTreeMap<Capability, Tri>>(&v, "capabilities"))
            .or_else(|| section::<Requirements>(&v, "requirements"))
            .or_else(|| section::<Domain>(&v, "domain"))
            .or_else(|| section::<FailureModel>(&v, "failures"))
            .or_else(|| section::<Limits>(&v, "limits"))
            .or_else(|| section::<crate::evidence::EvidenceMap>(&v, "evidence"))
            .unwrap_or_else(|| e.to_string());
        format!("invalid problem: {at}. {PROBLEM_HINT}")
    })
}

// ----------------------------------------------------------------------------- protocols

fn load_protocol(a: &Args, problem: &Problem) -> Result<Protocol, String> {
    let source = a.one_of(
        &["protocol", "protocol_file", "protocol_id"],
        "protocol (an inline object), protocol_file (a path) or protocol_id (a catalog or candidate id)",
    )?;
    design_at(a, problem, source)
}

/// The design under `key`: an id (`*_id`: catalog or synthesized), a path (`*_file`) or
/// an inline object.
fn design_at(a: &Args, problem: &Problem, key: &str) -> Result<Protocol, String> {
    if key.ends_with("_id") {
        let id = a.text(key)?.unwrap_or_default();
        catalog::get(id)
            .or_else(|| id.contains(':').then(|| find_candidate(problem, id)).flatten())
            .ok_or_else(|| {
                let ids: Vec<String> = catalog::all().into_iter().map(|p| p.id).collect();
                format!(
                    "unknown {key} '{id}': neither a catalog id ({}) nor a candidate id of the synthesis space within limits.max_steps = {} (ids look like \"db:C.ceo|orelay|dedup\"; see keel_schema part=candidate_ids)",
                    ids.join(", "),
                    problem.limits.max_steps
                )
            })
    } else if key.ends_with("_file") {
        let path = a.text(key)?.unwrap_or_default();
        parse_protocol(read_json(path, key)?)
    } else {
        parse_protocol(a.document(key)?.unwrap_or_default())
    }
}

/// The design under at most one of `keys` (inline, file, id), with the key it came from.
fn optional_design(
    a: &Args,
    problem: &Problem,
    keys: [&'static str; 3],
) -> Result<Option<(Protocol, &'static str)>, String> {
    let given: Vec<&'static str> = keys.into_iter().filter(|k| a.get(k).is_some()).collect();
    match given.as_slice() {
        [] => Ok(None),
        [key] => Ok(Some((design_at(a, problem, key)?, *key))),
        many => Err(format!(
            "give only one of {}; found {}",
            keys.join(", "),
            many.join(" and ")
        )),
    }
}

/// Parses and validates a protocol; `id`, `name` and `description` are filled in when absent.
fn parse_protocol(mut v: Value) -> Result<Protocol, String> {
    let Some(obj) = v.as_object_mut() else {
        return Err(format!("a protocol must be a JSON object. {PROTOCOL_HINT}"));
    };
    obj.entry("id").or_insert_with(|| json!("custom"));
    let id = obj["id"].clone();
    obj.entry("name").or_insert(id);
    obj.entry("description").or_insert_with(|| json!(""));
    let p = serde_json::from_value::<Protocol>(v.clone()).map_err(|e| {
        let item = |key: &str, check: &dyn Fn(&Value) -> Option<String>| {
            v.get(key)?
                .as_array()?
                .iter()
                .enumerate()
                .find_map(|(i, x)| check(x).map(|e| format!("{key}[{i}]: {e}")))
        };
        let at = section::<Authority>(&v, "authority")
            .or_else(|| {
                item("steps", &|x| {
                    serde_json::from_value::<Step>(x.clone())
                        .err()
                        .map(|e| e.to_string())
                })
            })
            .or_else(|| {
                item("workers", &|x| {
                    serde_json::from_value::<Worker>(x.clone())
                        .err()
                        .map(|e| e.to_string())
                })
            })
            .or_else(|| section::<Dedup>(&v, "dedup"))
            .or_else(|| section::<crate::evidence::EvidenceMap>(&v, "evidence"))
            .unwrap_or_else(|| e.to_string());
        format!("invalid protocol: {at}. {PROTOCOL_HINT}")
    })?;
    p.validate()
        .map_err(|e| format!("invalid protocol: {e}. {PROTOCOL_HINT}"))?;
    Ok(p)
}

// -------------------------------------------------------------------------------- verify

fn verify_tool(a: &Args) -> ToolResult {
    a.only(&[
        "problem",
        "problem_file",
        "scenario",
        "protocol",
        "protocol_file",
        "protocol_id",
        "traces",
    ])?;
    let traces = a.flag("traces", true)?;
    let problem = load_problem(a)?;
    let proto = load_protocol(a, &problem)?;
    let j = crate::ablation::judge(&problem, &proto);
    let evidence = crate::evidence::summarize(&problem, &proto);
    Ok(verify_view(&problem, &proto, &j, evidence, traces))
}

fn trace_length(cx: &Counterexample) -> usize {
    match cx {
        Counterexample::Safety { trace, .. } => trace.len(),
        Counterexample::Liveness { prefix, cycle, .. } => prefix.len() + cycle.len(),
    }
}

fn capability(c: &CapabilityFinding) -> Value {
    json!({
        "capability": c.capability,
        "label": c.capability.label(),
        "needed_for": c.needed_for,
        "declared": c.declared,
    })
}

fn capabilities_declared(r: &CandidateReport, t: Tri) -> Vec<Value> {
    r.capabilities
        .iter()
        .filter(|c| c.declared == t)
        .map(capability)
        .collect()
}

fn verify_summary(j: &Judgement, evidence: &Option<crate::evidence::EvidenceSummary>) -> String {
    let mut s = match j.verdict {
        Verdict::Verified => format!(
            "VERIFIED (model scope): every checked property holds with every hypothesis, and each hypothesis it may need has a source; depending on: {}",
            j.depends_on.join(", ")
        ),
        v => format!("{}: {}", v.label(), j.reasons.join("; ")),
    };
    let rejected: Vec<&str> = j.worst_case.rejected.iter().map(|id| id.code()).collect();
    s.push_str(&format!(
        ". Worst case, every hypothesis withdrawn (information): {}{}",
        j.worst_case.verdict.label(),
        if rejected.is_empty() {
            String::new()
        } else {
            format!(" on {}", rejected.join(", "))
        }
    ));
    if let Some(e) = evidence {
        s.push_str(&format!(
            ". Evidence: {} fact(s) cited, {} claim(s) without evidence",
            e.supported.len(),
            e.unsupported.len()
        ));
    }
    s
}

fn premise(m: &Premise, traces: bool) -> Value {
    let mut v = json!({
        "hypotheses": m.hypotheses.iter().map(|h| h.key()).collect::<Vec<_>>(),
        "need": m.need,
        "support": m.support,
    });
    if !m.evidence.is_empty() {
        v["evidence"] = json!(m.evidence);
    }
    if !m.contradicted.is_empty() {
        v["pair_contradicted"] = json!(m.contradicted.iter().map(|h| h.key()).collect::<Vec<_>>());
    }
    if let Some(x) = &m.violation {
        v["violation_without_it"] = json!(x);
    }
    if traces && let Some(cx) = &m.counterexample {
        v["counterexample"] = serde_json::to_value(cx).expect("traces serialize");
    }
    v
}

fn judged_violation(x: &JudgedProperty, traces: bool) -> Value {
    let mut v =
        json!({"property": x.property, "title": x.title, "cause": x.cause, "detail": x.detail});
    if let Some(cx) = &x.counterexample {
        v["trace_length"] = json!(trace_length(cx));
        if traces {
            v["counterexample"] = serde_json::to_value(cx).expect("traces serialize");
        }
    }
    v
}

fn verify_view(
    p: &Problem,
    proto: &Protocol,
    j: &Judgement,
    evidence: Option<crate::evidence::EvidenceSummary>,
    traces: bool,
) -> Value {
    let rec = recognize(proto);
    let with = |v: Verdict| j.properties.iter().filter(move |x| x.verdict == v);
    let brief = |x: &JudgedProperty| {
        let mut v =
            json!({"property": x.property, "title": x.title, "cause": x.cause, "detail": x.detail});
        if x.cause == Cause::ContradictedPremise {
            v["contradicted_premises"] = json!(
                x.premises
                    .iter()
                    .filter(|m| m.support == Support::Contradicted)
                    .map(|m| json!({
                        "hypotheses": m.hypotheses.iter().map(|h| h.key()).collect::<Vec<_>>(),
                        "contradicted_by": m.evidence,
                    }))
                    .collect::<Vec<_>>()
            );
        }
        v
    };
    let declared = |t: Tri| {
        j.capabilities
            .iter()
            .filter(|c| c.declared == t)
            .map(capability)
            .collect::<Vec<_>>()
    };
    json!({
        "engine_version": ENGINE_VERSION,
        "problem": p.name,
        "summary": verify_summary(j, &evidence),
        "verdict": j.verdict,
        "reasons": j.reasons,
        "candidate": {
            "id": proto.id,
            "name": proto.name,
            "pattern": proto.pattern,
            "signature": proto.signature(),
            "recognized": rec.label(),
            "tactics": rec.tactics,
        },
        "violated": with(Verdict::Rejected).map(|x| judged_violation(x, traces)).collect::<Vec<_>>(),
        "conditional": with(Verdict::Conditional)
            .map(|x| json!({
                "property": x.property,
                "title": x.title,
                "without_source": x.premises.iter()
                    .filter(|m| m.support == Support::Unsourced)
                    .map(Premise::name)
                    .collect::<Vec<_>>(),
            }))
            .collect::<Vec<_>>(),
        "unknown_capabilities": declared(Tri::Unknown),
        "unavailable_capabilities": declared(Tri::No),
        "inconclusive": with(Verdict::Inconclusive).map(brief).collect::<Vec<_>>(),
        "unknown": with(Verdict::Unknown).map(brief).collect::<Vec<_>>(),
        "properties": j.properties.iter()
            .map(|x| {
                let mut v = json!({
                    "property": x.property,
                    "title": x.title,
                    "verdict": x.verdict,
                    "cause": x.cause,
                    "detail": x.detail,
                    "premises": x.premises.iter().map(|m| premise(m, traces)).collect::<Vec<_>>(),
                });
                if x.verdict == Verdict::Verified {
                    v["depends_on"] = json!(x.depends_on);
                }
                v
            })
            .collect::<Vec<_>>(),
        "depends_on": j.depends_on,
        "worst_case": j.worst_case,
        "capabilities": j.capabilities.iter().map(capability).collect::<Vec<_>>(),
        "exploration": j.exploration,
        "ablation_runs": j.ablation.runs.len(),
        "assumptions": j.assumptions,
        "evidence": evidence,
    })
}

// ---------------------------------------------------------------------------- synthesize

fn synthesize_tool(a: &Args, ctl: &Control) -> ToolResult {
    a.only(&[
        "problem",
        "problem_file",
        "scenario",
        "max_steps",
        "verbose",
        "traces",
    ])?;
    let verbose = a.flag("verbose", false)?;
    let traces = a.flag("traces", false)?;
    let problem = load_problem(a)?;
    let r = synthesize_ctl(&problem, ctl);
    if r.search.cancelled {
        return Err("synthesis cancelled".into());
    }
    Ok(synthesis_view(&r, verbose, traces))
}

fn design(d: &Design) -> Value {
    let r = &d.report;
    let mut v = json!({
        "id": r.protocol.id,
        "signature": r.signature,
        "recognized": d.recognition.label(),
        "tactics": d.recognition.tactics,
        "verdict": r.verdict,
        "states": r.exploration.states,
        "transitions": r.exploration.transitions,
        "extensions": d.extensions,
        "equivalents": d.equivalents,
        "protocol": r.protocol,
        "depends_on": r.depends_on,
    });
    if r.verdict == Verdict::Conditional {
        v["conditions"] = json!(r.reasons);
        v["unknown_capabilities"] = json!(capabilities_declared(r, Tri::Unknown));
    }
    v
}

fn synthesis_summary(r: &SynthesisReport) -> String {
    let ids = |ds: &[Design]| -> String {
        ds.iter()
            .map(|d| format!("{} ({})", d.report.protocol.id, d.recognition.label()))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let c = &r.counts;
    let tally = format!(
        "{} candidates verified, {} distinct models: {} verified, {} conditional, {} inconclusive, {} rejected",
        r.search.verified_models,
        r.search.distinct_models,
        c.verified,
        c.conditional,
        c.inconclusive,
        c.rejected
    );
    match r.outcome {
        Outcome::Solutions => format!(
            "{} minimal verified design(s): {}. {tally}.",
            r.minimal_verified.len(),
            ids(&r.minimal_verified)
        ),
        Outcome::ConditionalOnly => {
            let mut unknown: Vec<&str> = r
                .minimal_conditional
                .iter()
                .flat_map(|d| &d.report.capabilities)
                .filter(|f| f.declared == Tri::Unknown)
                .map(|f| f.capability.label())
                .collect();
            unknown.sort_unstable();
            unknown.dedup();
            format!(
                "No design is verified outright. {} minimal conditional design(s), valid if confirmed: {}: {}. {tally}.",
                r.minimal_conditional.len(),
                unknown.join(", "),
                ids(&r.minimal_conditional)
            )
        }
        Outcome::NoValidSolution => {
            let relax: Vec<String> = r
                .conflicts
                .iter()
                .map(|x| format!("[{}]", x.relax.join(" AND ")))
                .collect();
            format!(
                "No valid solution. Minimal relaxations that would admit a design: {}. {tally}.",
                if relax.is_empty() {
                    "none found".into()
                } else {
                    relax.join(" or ")
                }
            )
        }
        Outcome::Inconclusive => format!(
            "Inconclusive: a state or candidate budget was reached before a conclusion{}. {tally}.",
            if r.search.truncated {
                " (enumeration truncated at limits.max_candidates)"
            } else {
                ""
            }
        ),
    }
}

fn synthesis_view(r: &SynthesisReport, verbose: bool, traces: bool) -> Value {
    let rejections: Vec<Value> = r
        .rejections
        .iter()
        .map(|g| {
            let ex = &g.example;
            let prop = ex.properties.iter().find(|x| x.id.code() == g.property);
            let mut v = json!({
                "property": g.property,
                "title": g.title,
                "count": g.count,
                "example": ex.protocol.id,
                "example_signature": ex.signature,
                "example_detail": prop.map(|x| x.detail.clone()),
            });
            if traces && let Some(cx) = prop.and_then(|x| x.counterexample.as_ref()) {
                v["counterexample"] = serde_json::to_value(cx).expect("traces serialize");
            }
            v
        })
        .collect();
    let mut v = json!({
        "engine_version": ENGINE_VERSION,
        "problem": r.problem.name,
        "outcome": r.outcome,
        "summary": synthesis_summary(r),
        "counts": r.counts,
        "search": r.search,
        "minimal_verified": r.minimal_verified.iter().map(design).collect::<Vec<_>>(),
        "minimal_conditional": r.minimal_conditional.iter().map(design).collect::<Vec<_>>(),
        "relaxations": r.conflicts,
        "relaxations_bounded": r.conflicts_bounded,
        "rejections": rejections,
    });
    if verbose {
        v["pruning"] = json!(r.pruning);
    }
    v
}

// ------------------------------------------------------------------------------- catalog

fn catalog_tool(a: &Args) -> ToolResult {
    a.only(&["id"])?;
    let protocols = match a.text("id")? {
        Some(id) => vec![catalog::get(id).ok_or_else(|| {
            let ids: Vec<String> = catalog::all().into_iter().map(|p| p.id).collect();
            format!("unknown catalog id '{id}'; available: {}", ids.join(", "))
        })?],
        None => catalog::all(),
    };
    let entries: Vec<Value> = protocols
        .iter()
        .map(|p| {
            let rec = recognize(p);
            let requires: Vec<Value> = p
                .required_capabilities()
                .into_iter()
                .map(|(c, why)| json!({"capability": c, "label": c.label(), "needed_for": why}))
                .collect();
            json!({
                "id": p.id,
                "name": p.name,
                "pattern": p.pattern,
                "description": p.description,
                "signature": p.signature(),
                "recognized": rec.label(),
                "tactics": rec.tactics,
                "requires": requires,
                "protocol": p,
            })
        })
        .collect();
    let mut v = json!({ "protocols": entries });
    if a.get("id").is_none() {
        let scenarios: Vec<Value> = catalog::SCENARIOS
            .iter()
            .map(|n| {
                let p = catalog::scenario(n).expect("listed scenarios exist");
                json!({
                    "name": n,
                    "title": p.name,
                    "allowed_authorities": p.allowed_authorities,
                    "requirements": p.requirements,
                    "max_steps": p.limits.max_steps,
                })
            })
            .collect();
        v["scenarios"] = json!(scenarios);
    }
    Ok(v)
}

// ------------------------------------------------------------------------------- compare

fn load_workload(a: &Args) -> Result<Workload, String> {
    let parse = |v: Value| {
        serde_json::from_value::<Workload>(v).map_err(|e| {
            format!("invalid workload: {e}. Call keel_schema with part \"workload\" for the expected shape.")
        })
    };
    if a.get("workload").is_some() && a.get("workload_file").is_some() {
        return Err("give only one of workload and workload_file".into());
    }
    if let Some(path) = a.text("workload_file")? {
        return parse(read_json(path, "workload_file")?);
    }
    match a.get("workload") {
        None => Ok(preset("outage-benchmark").expect("default preset exists")),
        Some(Value::String(name)) if !name.trim_start().starts_with('{') => preset(name)
            .ok_or_else(|| {
                format!(
                    "unknown workload preset '{name}'; available: {}",
                    PRESETS.join(", ")
                )
            }),
        Some(_) => parse(a.document("workload")?.unwrap_or_default()),
    }
}

fn load_weights(a: &Args) -> Result<Vec<(String, f64)>, String> {
    match a.get("weights") {
        None => Ok(Vec::new()),
        Some(Value::Object(m)) => m
            .iter()
            .map(|(k, w)| {
                w.as_f64()
                    .map(|w| (k.clone(), w))
                    .ok_or_else(|| format!("weight for '{k}' must be a number"))
            })
            .collect(),
        Some(v) => Err(format!(
            "argument 'weights' must be an object {{metric: weight}}, found {v}"
        )),
    }
}

fn compare_tool(a: &Args, ctl: &Control) -> ToolResult {
    a.only(&[
        "problem",
        "problem_file",
        "scenario",
        "max_steps",
        "workload",
        "workload_file",
        "objectives",
        "weights",
        "workload_sensitivity",
        "include",
    ])?;
    let req = ComparisonRequest {
        problem: load_problem(a)?,
        workload: load_workload(a)?,
        objectives: a.strings("objectives")?,
        weights: load_weights(a)?,
        workload_sensitivity: a.flag("workload_sensitivity", false)?,
        extra_protocols: a.strings("include")?,
    };
    validate_request(&req).map_err(|e| format!("invalid comparison request: {}", e.join("; ")))?;
    let syn = synthesize_ctl(&req.problem, ctl);
    if syn.search.cancelled {
        return Err("comparison cancelled".into());
    }
    let r = compare_designs(&req, &syn, ctl)
        .map_err(|e| format!("comparison failed: {}", e.join("; ")))?;
    Ok(comparison_view(&r))
}

fn comparison_view(r: &ComparisonReport) -> Value {
    let designs: Vec<Value> = r
        .designs
        .iter()
        .map(|d| {
            json!({
                "id": d.id,
                "role": d.role,
                "label": d.label,
                "tactics": d.tactics,
                "signature": d.signature,
                "repetitions": d.simulation.repetitions,
                "metrics": d.simulation.summary,
                "analytic": d.simulation.analytic,
            })
        })
        .collect();
    let units: Map<String, Value> = MetricId::ALL
        .iter()
        .map(|m| {
            (
                m.key().to_string(),
                json!({"unit": m.unit(), "higher_is_better": m.higher_is_better()}),
            )
        })
        .collect();
    let summary = if r.designs.is_empty() {
        format!(
            "No design was simulated (synthesis outcome: {}).",
            serde_json::to_value(r.synthesis_outcome).expect("outcomes serialize")
        )
    } else {
        format!(
            "{} design(s) simulated; Pareto frontier: {}{}.",
            r.designs.len(),
            r.pareto.frontier.join(", "),
            if r.pareto.dominated.is_empty() {
                String::new()
            } else {
                format!("; {} dominated", r.pareto.dominated.len())
            }
        )
    };
    let mut v = json!({
        "engine_version": r.engine_version,
        "problem": r.request.problem.name,
        "workload": r.request.workload.name,
        "synthesis_outcome": r.synthesis_outcome,
        "summary": summary,
        "designs": designs,
        "skipped": r.skipped,
        "pareto": r.pareto,
        "priority_sensitivity": r.priority_sensitivity,
        "workload_sensitivity": r.workload_sensitivity,
        "metric_units": units,
        "note": "Modelled estimates under the declared workload, not production benchmarks. The full per-repetition metrics and time series are in `keel simulate --json`.",
    });
    if let Some(rk) = &r.ranking {
        v["ranking"] = json!(rk);
    }
    v
}

// -------------------------------------------------------------------------------- repair

fn repair_tool(a: &Args, ctl: &Control) -> ToolResult {
    a.only(&[
        "problem",
        "problem_file",
        "scenario",
        "protocol",
        "protocol_file",
        "protocol_id",
        "max_steps",
        "slack",
    ])?;
    let slack = a.int("slack", 0, 3)?.unwrap_or(0);
    let problem = load_problem(a)?;
    let current = load_protocol(a, &problem)?;
    let r = repair_ctl(&problem, &current, slack, ctl).ok_or("repair cancelled")?;
    Ok(repair_view(&r))
}

/// A verdict with its short reasons, e.g. "REJECTED (INV-04)".
fn verdict_with_reasons(p: &Problem, r: &CandidateReport) -> String {
    let reasons = short_reasons(p, r);
    if reasons.is_empty() {
        r.verdict.label().to_string()
    } else {
        format!("{} ({})", r.verdict.label(), reasons.join(", "))
    }
}

fn repair_item(x: &Repair) -> Value {
    let r = &x.report;
    let mut v = json!({
        "distance": x.distance,
        "changes": x.edits.iter().map(Edit::describe).collect::<Vec<_>>(),
        "edits": x.edits,
        "id": r.protocol.id,
        "signature": r.signature,
        "verdict": r.verdict,
        "recognized": x.recognition.label(),
        "tactics": x.recognition.tactics,
        "equivalents": x.equivalents,
        "protocol": r.protocol,
    });
    if r.verdict == Verdict::Conditional {
        v["conditions"] = json!(r.reasons);
        v["unknown_capabilities"] = json!(capabilities_declared(r, Tri::Unknown));
    }
    v
}

fn repair_summary(r: &RepairReport) -> String {
    let current = format!(
        "current design {}",
        verdict_with_reasons(&r.problem, &r.current)
    );
    let closest = |xs: &[Repair], kind: &str| -> String {
        let Some(first) = xs.first() else {
            return format!("no {kind} repair");
        };
        let tied = xs.iter().filter(|x| x.distance == first.distance).count();
        format!(
            "closest {kind} repair: {} change(s) ({}), giving {} ({}){}",
            first.distance,
            first
                .edits
                .iter()
                .map(Edit::describe)
                .collect::<Vec<_>>()
                .join("; "),
            first.report.protocol.id,
            first.recognition.label(),
            if tied > 1 {
                format!("; {tied} repairs at that distance")
            } else {
                String::new()
            }
        )
    };
    match r.outcome {
        RepairOutcome::AlreadyVerified => {
            "the current design is VERIFIED (model scope): nothing to repair".into()
        }
        RepairOutcome::VerifiedRepair => format!("{current}; {}", closest(&r.verified, "VERIFIED")),
        RepairOutcome::ConditionalRepairOnly => format!(
            "{current}; no VERIFIED repair within max_steps = {}; {}, which holds only if its unknown capabilities are confirmed",
            r.max_steps,
            closest(&r.conditional, "CONDITIONAL")
        ),
        RepairOutcome::NoRepair if r.current.verdict == Verdict::Conditional => format!(
            "{current}; no VERIFIED design within max_steps = {}: confirming the unknown capabilities is what remains",
            r.max_steps
        ),
        RepairOutcome::NoRepair => format!(
            "{current}; no admissible design within max_steps = {}: no repair found{}",
            r.max_steps,
            if r.current_longer_than_search {
                " (the current design is longer than the searched space)"
            } else {
                ""
            }
        ),
    }
}

fn repair_view(r: &RepairReport) -> Value {
    json!({
        "engine_version": r.engine_version,
        "problem": r.problem.name,
        "summary": repair_summary(r),
        "outcome": r.outcome,
        "current": {
            "id": r.current.protocol.id,
            "signature": r.current.signature,
            "recognized": recognize(&r.current.protocol).label(),
            "verdict": r.current.verdict,
            "reasons": short_reasons(&r.problem, &r.current),
        },
        "verified_repairs": r.verified.iter().map(repair_item).collect::<Vec<_>>(),
        "conditional_repairs": r.conditional.iter().map(repair_item).collect::<Vec<_>>(),
        "search": {
            "max_steps": r.max_steps,
            "current_longer_than_search": r.current_longer_than_search,
            "candidates_verified": r.candidates_verified,
            "admissible": r.admissible,
            "slack": r.slack,
            "truncated": r.search_truncated,
        },
    })
}

// ------------------------------------------------------------------------------- migrate

fn migrate_tool(a: &Args, ctl: &Control) -> ToolResult {
    a.only(&[
        "problem",
        "problem_file",
        "scenario",
        "protocol",
        "protocol_file",
        "protocol_id",
        "target",
        "target_file",
        "target_id",
        "order",
        "max_steps",
    ])?;
    let order = a.numbers("order")?;
    let problem = load_problem(a)?;
    let from = load_protocol(a, &problem)?;
    let (to, source) = match optional_design(a, &problem, ["target", "target_file", "target_id"])? {
        Some((d, key)) => (d, format!("given with {key}")),
        None => {
            let (d, note) = closest_repair(&problem, &from, ctl).map_err(|e| {
                format!("{e}: give the target with target, target_file or target_id")
            })?;
            (
                d,
                format!("{note}; choose another with target, target_file or target_id"),
            )
        }
    };
    let r = migrate(&problem, &from, &to, &source, order.as_deref())?;
    Ok(migrate_view(&r))
}

fn numbers(xs: &[usize]) -> String {
    xs.iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

fn migrate_summary(r: &MigrationReport) -> String {
    let order: Vec<usize> = r.steps.iter().map(|s| s.change).collect();
    let order = numbers(&order);
    let mut target = format!("target {}", r.target.verdict.label());
    if !r.target.broken.is_empty() {
        target += &format!(" (broken: {})", r.target.broken.join(", "));
    }
    match r.outcome {
        MigrationOutcome::NothingToMigrate => {
            "the two designs are identical: nothing to migrate".into()
        }
        MigrationOutcome::SafeOrder => {
            format!("safe order: {order} (no step breaks what held before it); {target}")
        }
        MigrationOutcome::OnlyWithRegressions => format!(
            "no safe order: every order breaks something on the way; least harmful: {order} ({} regression(s)); {target}",
            r.regressions
        ),
        MigrationOutcome::GivenOrderSafe => {
            format!("the given order {order} is safe: no step breaks what held before it; {target}")
        }
        MigrationOutcome::GivenOrderRejected => {
            let first = r
                .steps
                .iter()
                .enumerate()
                .find(|(_, s)| !s.breaks.is_empty())
                .map(|(i, s)| {
                    format!(
                        " breaks {} at step {} (change {}: {})",
                        s.breaks.join(", "),
                        i + 1,
                        s.change,
                        s.edit.describe()
                    )
                })
                .unwrap_or_default();
            let safe = match &r.safe_order {
                Some(o) => format!("safe order: {}", numbers(o)),
                None => "no order is safe".into(),
            };
            format!("the given order {order}{first}; {safe}; {target}")
        }
    }
}

fn migrate_view(r: &MigrationReport) -> Value {
    let mut v = json!({
        "engine_version": r.engine_version,
        "problem": r.problem.name,
        "summary": migrate_summary(r),
        "outcome": r.outcome,
        "start": r.start,
        "target": r.target,
        "target_source": r.target_source,
        "changes": r.changes.iter().enumerate()
            .map(|(i, e)| json!({"change": i + 1, "description": e.describe(), "edit": e}))
            .collect::<Vec<_>>(),
        "order": r.steps.iter().map(|s| s.change).collect::<Vec<_>>(),
        "regressions": r.regressions,
        "steps": r.steps.iter().map(|s| json!({
            "change": s.change,
            "description": s.edit.describe(),
            "verdict": s.state.verdict,
            "broken": s.state.broken,
            "unknown": s.state.unknown,
            "fixes": s.fixes,
            "breaks": s.breaks,
            "evidence": s.evidence,
            "signature": s.state.signature,
        })).collect::<Vec<_>>(),
        "unsafe_first": r.unsafe_first.iter()
            .map(|u| json!({"change": u.change, "description": u.edit.describe(), "breaks": u.breaks}))
            .collect::<Vec<_>>(),
        "designs_verified": r.designs_verified,
        "scope": SCOPE,
    });
    if let Some(o) = &r.safe_order {
        v["safe_order"] = json!(o);
    }
    v
}

// ------------------------------------------------------------------------------ unknowns

fn ablate_tool(a: &Args) -> ToolResult {
    a.only(&[
        "problem",
        "problem_file",
        "scenario",
        "protocol",
        "protocol_file",
        "protocol_id",
        "pairs",
    ])?;
    let pairs = a.flag("pairs", true)?;
    let problem = load_problem(a)?;
    let design = load_protocol(a, &problem)?;
    let r = crate::ablation::ablate(&problem, &design, pairs);
    let needed: usize = r
        .rows
        .iter()
        .flat_map(|x| &x.cells)
        .filter(|c| c.need == crate::ablation::Need::Needed)
        .count();
    let summary = format!(
        "{} hypothesis(es) apply; {} property x hypothesis cell(s) needed, {} violation(s) need a pair withdrawn{}",
        r.hypotheses.len(),
        needed,
        r.joint.len(),
        if r.pairs_checked {
            ""
        } else {
            " (pairs not checked)"
        }
    );
    let mut v = serde_json::to_value(&r).map_err(|e| e.to_string())?;
    let o = v.as_object_mut().expect("object");
    o.insert("engine_version".into(), json!(ENGINE_VERSION));
    o.insert("summary".into(), json!(summary));
    Ok(v)
}

fn unknowns_tool(a: &Args) -> ToolResult {
    a.only(&[
        "problem",
        "problem_file",
        "scenario",
        "protocol",
        "protocol_file",
        "protocol_id",
        "unknowns",
        "combinations",
    ])?;
    let facts = a
        .strings("unknowns")?
        .iter()
        .map(|f| Fact::parse(f))
        .collect::<Result<Vec<_>, _>>()?;
    let combinations = a.flag("combinations", false)?;
    let problem = load_problem(a)?;
    let design = load_protocol(a, &problem)?;
    let r = unknowns(&problem, &design, &facts)?;
    Ok(unknowns_view(&r, combinations))
}

/// The decision tree, with each question's text and fact and one branch per answer.
fn decision_view(r: &UnknownsReport, d: &Decision) -> Value {
    match d {
        Decision::Verdict {
            verdict,
            reasons,
            combinations,
        } => json!({"verdict": verdict, "reasons": reasons, "combinations": combinations}),
        Decision::Ask { question, branches } => {
            let q = &r.questions[*question];
            let answers: Map<String, Value> = q
                .answers
                .iter()
                .zip(branches)
                .map(|(answer, b)| (answer.clone(), decision_view(r, b)))
                .collect();
            json!({"ask": format!("{}. {}", q.letter, q.question), "fact": q.fact, "answers": answers})
        }
    }
}

fn unknowns_summary(r: &UnknownsReport) -> String {
    let facts = |decisive: bool| -> Vec<&str> {
        r.questions
            .iter()
            .filter(|q| (q.flips > 0) == decisive)
            .map(|q| q.fact.as_str())
            .collect()
    };
    let (decisive, idle) = (facts(true), facts(false));
    let n = r.questions.len();
    match (&r.decision, r.outcome) {
        (
            Decision::Verdict {
                verdict, reasons, ..
            },
            _,
        ) => {
            let v = if reasons.is_empty() {
                verdict.label().to_string()
            } else {
                format!("{}: {}", verdict.label(), reasons.join(", "))
            };
            format!(
                "{v}, whatever the answers to the {n} unknown(s): no question changes the verdict"
            )
        }
        (Decision::Ask { .. }, UnknownsOutcome::NeverVerified) => format!(
            "verified under no combination of answers; {} of {n} unknown(s) still change the verdict: {}",
            decisive.len(),
            decisive.join(", ")
        ),
        (Decision::Ask { .. }, _) => format!(
            "the answers decide: {} of {n} unknown(s) change the verdict ({}); not worth asking: {}",
            decisive.len(),
            decisive.join(", "),
            if idle.is_empty() {
                "none".to_string()
            } else {
                idle.join(", ")
            }
        ),
    }
}

fn unknowns_view(r: &UnknownsReport, combinations: bool) -> Value {
    let count = |v: Verdict| r.combinations.iter().filter(|c| c.verdict == v).count();
    let facts = |decisive: bool| -> Vec<&str> {
        r.questions
            .iter()
            .filter(|q| (q.flips > 0) == decisive)
            .map(|q| q.fact.as_str())
            .collect()
    };
    let mut v = json!({
        "engine_version": r.engine_version,
        "problem": r.problem.name,
        "design": r.design,
        "summary": unknowns_summary(r),
        "outcome": r.outcome,
        "decision": decision_view(r, &r.decision),
        "decisive": facts(true),
        "not_worth_asking": facts(false),
        "questions": r.questions,
        "counts": {
            "combinations": r.combinations.len(),
            "verified": count(Verdict::Verified),
            "rejected": count(Verdict::Rejected),
            "conditional": count(Verdict::Conditional),
            "inconclusive": count(Verdict::Inconclusive),
            "unknown": count(Verdict::Unknown),
        },
    });
    if combinations {
        v["combinations"] = r
            .combinations
            .iter()
            .map(|c| {
                let answers: Map<String, Value> = r
                    .questions
                    .iter()
                    .zip(&c.answers)
                    .map(|(q, a)| (q.fact.clone(), json!(q.answers[*a])))
                    .collect();
                json!({"answers": answers, "verdict": c.verdict, "reasons": c.reasons})
            })
            .collect();
    }
    v
}

// -------------------------------------------------------------------------------- schema

fn schema_tool(a: &Args) -> ToolResult {
    a.only(&["part"])?;
    schema::describe(a.text("part")?.unwrap_or("all"))
}

#[cfg(test)]
mod unit {
    use super::*;

    fn args(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    fn run(tool: &str, v: Value) -> ToolResult {
        call(tool, &args(v), &Control::default()).unwrap()
    }

    #[test]
    fn model_errors_point_at_the_faulty_element() {
        let e = run(
            "keel_verify",
            json!({"scenario": "db-first", "protocol": {
                "authority": "database",
                "steps": [{"primitive": "db_commit", "check": true, "effect": true, "outbox": true, "history": false},
                          {"primitive": "teleport"}],
                "workers": [], "dedup": "atomic"}}),
        )
        .unwrap_err();
        assert!(e.contains("steps[1]") && e.contains("teleport"), "{e}");

        let e = run(
            "keel_verify",
            json!({"problem": {"allowed_authorities": ["database"],
                               "requirements": {"db_first_visibility": true},
                               "domain": {"stock": 1, "quantities": [1]}},
                   "protocol_id": "outbox"}),
        )
        .unwrap_err();
        assert!(e.starts_with("invalid problem: requirements:"), "{e}");
    }

    #[test]
    fn misspelt_and_conflicting_arguments_are_reported() {
        let e = run(
            "keel_verify",
            json!({"scenario": "db-first", "protocol_id": "outbox", "trace": false}),
        )
        .unwrap_err();
        assert!(e.contains("unknown argument 'trace'"), "{e}");
        let e = run(
            "keel_verify",
            json!({"scenario": "db-first", "problem_file": "x.json", "protocol_id": "outbox"}),
        )
        .unwrap_err();
        assert!(e.contains("give only one of"), "{e}");
        assert!(call("keel_nope", &Map::new(), &Control::default()).is_err());
    }

    #[test]
    fn synthesized_ids_are_accepted_as_protocol_ids() {
        let v = run(
            "keel_verify",
            json!({"scenario": "db-first", "protocol_id": "db:C.ceo|orelay|dedup", "traces": false}),
        )
        .unwrap();
        // The scenario asserts its hypotheses without sources: CONDITIONAL on them.
        assert_eq!(v["verdict"], "CONDITIONAL");
        assert!(v["violated"].as_array().unwrap().is_empty());
    }

    #[test]
    fn repair_migrate_and_unknowns_check_their_arguments() {
        let e = run(
            "keel_migrate",
            json!({"scenario": "db-first", "protocol_id": "outbox", "order": [0]}),
        )
        .unwrap_err();
        assert!(e.contains("change numbers"), "{e}");
        let e = run(
            "keel_repair",
            json!({"scenario": "db-first", "protocol_id": "outbox", "slack": 9}),
        )
        .unwrap_err();
        assert!(e.contains("'slack'"), "{e}");
        let e = run(
            "keel_unknowns",
            json!({"scenario": "db-first", "protocol_id": "outbox", "unknown": ["design.dedup"]}),
        )
        .unwrap_err();
        assert!(e.contains("unknown argument 'unknown'"), "{e}");
        let v = run(
            "keel_repair",
            json!({"scenario": "db-first", "protocol_id": "outbox"}),
        )
        .unwrap();
        assert_eq!(v["outcome"], "already_verified");
        // Every fact the unknowns tool accepts is listed in its input schema.
        let unknowns = definitions()
            .into_iter()
            .find(|t| t["name"] == "keel_unknowns")
            .unwrap();
        let listed = &unknowns["inputSchema"]["properties"]["unknowns"]["items"]["enum"];
        assert_eq!(listed.as_array().unwrap().len(), all_facts().len());
        assert!(
            listed
                .as_array()
                .unwrap()
                .contains(&json!("capability.atomic_deduplication"))
        );
    }

    #[test]
    fn every_tool_definition_is_well_formed() {
        for t in definitions() {
            let name = t["name"].as_str().unwrap();
            assert!(name.starts_with("keel_"));
            assert_eq!(t["inputSchema"]["type"], "object", "{name}");
            assert!(t["description"].as_str().unwrap().len() > 80, "{name}");
        }
    }
}
