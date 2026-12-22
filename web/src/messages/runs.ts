// The labels of the runs' screens, in English (decision D4). Texts that come from Keel
// (properties, reasons, traces, pruning rules) are shown as Keel wrote them.
import type { EngineVerdict, Outcome, RunStatus } from "@/runs/types";

const plural = (n: number, one: string, many: string): string =>
  `${count(n)} ${n === 1 ? one : many}`;
const count = (n: number): string => n.toLocaleString("en");

const MS_PER_S = 1000;
const DATE = new Intl.DateTimeFormat("en", { dateStyle: "medium", timeStyle: "short" });

const STATUS: Readonly<Record<RunStatus, string>> = {
  queued: "Queued",
  running: "Running",
  completed: "Completed",
  cancelled: "Cancelled",
  failed: "Failed",
  interrupted: "Interrupted",
};

const OUTCOME: Readonly<Record<Outcome, string>> = {
  solutions: "Verified designs found",
  conditional_only: "Only conditional designs",
  no_valid_solution: "No valid design",
  inconclusive: "Inconclusive",
};

const OUTCOME_TEXT: Readonly<Record<Outcome, string>> = {
  solutions: "At least one design holds every property within the model's scope.",
  conditional_only:
    "No design is verified; some hold under an assumption not established, such as a capability declared unknown.",
  no_valid_solution: "No design holds every property under the stated constraints.",
  inconclusive: "No design is verified, and some candidates are not settled or not examined.",
};

const VERDICT_TEXT: Readonly<Record<EngineVerdict, string>> = {
  VERIFIED: "every property holds within the model's scope",
  REJECTED: "a property is violated, or a hard constraint is not met",
  CONDITIONAL: "holds under an assumption not established, such as a capability declared unknown",
  INCONCLUSIVE: "not settled: a budget was reached, or something is missing to conclude",
  UNKNOWN: "holds in the model, which leaves out traces the system may take",
  NOT_EVALUATED: "not checked: an earlier violation already rejects the design",
};

export const runsText = {
  title: "Runs",
  intro: "A run synthesizes, verifies and compares designs for a problem, up to a decision.",
  none: "No run yet.",
  new: "New run or import (previous interface)",
  run: "Run",
  problem: "Problem",
  status: "Status",
  outcome: "Outcome",
  workload: "Workload",
  created: "Created",
  decision: "Decision",
  bundle: "Bundle",
  noWorkload: "verification only",
  decided: (design: string) => `Decided: ${design}`,
  notDecided: "none",
  partial: "Partial results",
  statusOf: STATUS,
  outcomeOf: OUTCOME,
  outcomeText: OUTCOME_TEXT,
  verdictText: VERDICT_TEXT,
  legend: "Verdicts",
  notReady: (status: string) =>
    `The run is ${status.toLowerCase()}: its results appear here when it finishes.`,
  announce: (id: string, status: string) => `${id}: ${status.toLowerCase()}`,
  progress: "Progress",
  progressText: (phase: string, done: number, total: number) =>
    `${phase || "starting"}: ${count(done)} of ${count(total)}`,
  cancel: "Cancel the run",
  cancelling: "Cancellation requested: what is finished is kept as partial results.",
  cancelFailed: "Cannot cancel the run",
  inputHash: "Input hash",
  inputHashText: "FNV-1a of the canonical request and the engine version",
  engine: "Engine",
  took: "Took",
  seconds: (ms: number) => `${(ms / MS_PER_S).toFixed(1)} s`,
  date: (unix: number) => DATE.format(new Date(unix * MS_PER_S)),
  reproduction: "Reproduction of a bundle",
  pending: "Pending",
  identical: "Identical",
  differs: "Differs",
  reproductionOf: (hash: string, engine: string) => `Bundle ${hash}, made by ${engine}`,
  sections: {
    problem: "Problem",
    candidates: "Candidates",
    simulation: "Simulation",
    decision: "Decision",
    previous: "previous interface",
  },
  candidates: {
    title: "Candidates",
    checked: (models: number, distinct: number) =>
      `${plural(models, "candidate", "candidates")} checked. Those that behave alike are one model: ${plural(distinct, "distinct model", "distinct models")}, by verdict:`,
    byVerdict: "Candidates by verdict",
    search: (steps: number, variants: number) =>
      `Request paths up to ${steps} steps over ${variants} step variants.`,
    pruned: (seq: number, ofSeq: number, comb: number, ofComb: number) =>
      `${count(seq)} of ${count(ofSeq)} sequences and ${count(comb)} of ${count(ofComb)} combinations pruned by the rules below.`,
    truncated: "The enumeration stopped at the maximum number of candidates.",
    cancelled: "Cancelled: only part of the candidates were verified.",
    noResults: "No synthesis results.",
    minimal: "Minimal verified designs",
    minimalText:
      "Each holds every property within the model's scope; no smaller verified design is inside it.",
    conditional: "Conditional designs",
    conditionalText: "Each holds under the assumptions it lists, which are not established.",
    unnamed: "Unnamed composition",
    evidence: "Evidence and properties",
    evidenceOf: (id: string) => `Evidence and properties of ${id}`,
    states: (n: number) => plural(n, "state", "states"),
    extensions: (n: number) => plural(n, "verified extension", "verified extensions"),
    extensionsTip: "Verified candidates that add steps or workers to this design",
    identical: (n: number) => `${count(n)} behaviourally identical`,
    relaxations: "Minimal relaxations",
    relaxationsText: "Relaxing these constraints together would admit a verified design.",
    relaxationsBounded: "The analysis reached its budget: they may not be minimal.",
    relax: "Relax",
    admits: "admits",
    rejections: "Why candidates were rejected",
    rejectionsText:
      "Grouped by the first violated property, each with the shortest counterexample of one example.",
    rejected: (n: number) => plural(n, "candidate", "candidates"),
    example: "Example",
    pruning: "Pruning rules applied",
    rules: (n: number) => plural(n, "rule", "rules"),
    rule: "Rule",
    level: "Level",
    reason: "Reason",
    count: "Count",
    all: "All candidates",
    filterVerdict: "Verdict",
    anyVerdict: "All verdicts",
    filterText: "Filter by id, property or pattern",
    candidate: "Candidate",
    verdict: "Verdict",
    violated: "Violated",
    statesHead: "States",
    minimalHead: "Minimal",
    resembles: "Structure resembles",
    equivalent: "Same behaviour as",
    minimalMark: "minimal",
    matches: (total: number, from: number, to: number) =>
      total
        ? `${plural(total, "match", "matches")}, showing ${count(from)} to ${count(to)}`
        : "No candidate matches.",
    pastEnd: (total: number) => `${plural(total, "match", "matches")}, none on this page.`,
    previous: "Previous page",
    next: "Next page",
  },
  candidate: {
    verifying: (id: string) => `Verifying ${id} exhaustively…`,
    what: (id: string) => `the candidate ${id}`,
    back: "Back to the candidates",
    explored: (states: number, transitions: number) =>
      `${plural(states, "state", "states")} and ${plural(transitions, "transition", "transitions")} explored`,
    complete: "complete",
    incomplete: "budget reached, incomplete",
    scope: (ops: number, crashes: number) =>
      `${plural(ops, "operation", "operations")}, at most ${plural(crashes, "crash", "crashes")}`,
    properties: "Properties",
    property: "Property",
    detail: "Detail",
    counterexample: (id: string) => `Counterexample to ${id}`,
    violation: "Violation",
    shortest: (steps: number) => `shortest trace, ${plural(steps, "step", "steps")}`,
    liveness: (op: string) => `The obligation of ${op} stays outstanding forever`,
    stops: "After the last step no fair step is enabled: nothing discharges it.",
    repeats: (n: number) =>
      n === 1 ? "The last step repeats forever." : `The last ${n} steps repeat forever.`,
    until: "In the real system, only until an excepted behavior ends it:",
    step: "Step",
    action: "Action",
    state: "State after",
    repeating: "repeats forever",
    capabilities: "Capabilities needed",
    capability: (name: string, needed: string, declared: string) =>
      `${name}, for ${needed} (declared: ${declared})`,
    dependsOn: "What the verified properties depend on",
    dependsOnText:
      "They hold under these hypotheses, declared capabilities and bounds of the model.",
    assumptions: "Assumptions",
    exceptions: (on: string) => `With documented exceptions: ${on}`,
    request: "client",
    ack: "ack",
    decides: "decision made here",
  },
} as const;
