// What the runs' API answers (src/server.rs), as far as the interface reads it. The tests
// render recorded answers (tests/fixtures/run), which a Rust test compares to the server's.

export type RunStatus = "queued" | "running" | "completed" | "cancelled" | "failed" | "interrupted";

/** The engine's words for a verdict. NOT_EVALUATED is a property's only. */
export type EngineVerdict =
  "VERIFIED" | "REJECTED" | "CONDITIONAL" | "INCONCLUSIVE" | "UNKNOWN" | "NOT_EVALUATED";

export type Outcome = "solutions" | "conditional_only" | "no_valid_solution" | "inconclusive";

export interface Progress {
  readonly phase: string;
  readonly done: number;
  readonly total: number;
}

/** How the run of an imported bundle compares with it: null until the run finished. */
export interface Reproduction {
  readonly source_input_hash: string;
  readonly source_engine_version: string;
  readonly identical: boolean | null;
  readonly differences: readonly string[];
}

/** What a run's summary and the run itself both say. */
interface RunFacts {
  readonly id: string;
  readonly status: RunStatus;
  readonly created_at_unix_s: number;
  readonly input_hash: string;
  readonly engine_version: string;
  readonly progress: Progress | null;
  readonly reproduction: Reproduction | null;
  readonly elapsed_ms: number | null;
  readonly error: string | null;
}

export interface RunSummary extends RunFacts {
  readonly name: string;
  readonly workload: string | null;
  readonly outcome: Outcome | null;
  readonly partial: boolean;
  /** The design the latest decision chose. */
  readonly decision: string | null;
}

/** A step of the request path; the fields depend on the primitive. */
export interface ProtocolStep {
  readonly primitive: string;
  readonly check?: boolean;
  readonly effect?: boolean;
  readonly outbox?: boolean;
  readonly history?: boolean;
  readonly swallows_errors?: boolean;
  readonly guard?: boolean;
}

/** A background worker; the fields depend on its kind. */
export interface ProtocolWorker {
  readonly worker: string;
  readonly ordered?: boolean;
  readonly positional?: boolean;
  readonly unconfirmed?: boolean;
  readonly gives_up?: boolean;
  readonly skips_aged?: boolean;
  readonly require_sent?: boolean;
  readonly require_projected?: boolean;
  readonly require_published?: boolean;
  readonly require_done?: boolean;
  readonly fence?: boolean;
  readonly wait?: boolean;
  readonly cleanup?: boolean;
  readonly after_projection?: boolean;
}

export interface Protocol {
  readonly id: string;
  readonly name: string;
  readonly authority: string;
  readonly steps: readonly ProtocolStep[];
  readonly workers: readonly ProtocolWorker[];
}

export interface TraceStep {
  readonly action: string;
  readonly state: string;
}

export interface SafetyTrace {
  readonly kind: "safety";
  readonly violation: string;
  readonly trace: readonly TraceStep[];
}

export interface LivenessTrace {
  readonly kind: "liveness";
  readonly op: string;
  readonly prefix: readonly TraceStep[];
  /** The steps that repeat forever; none when the system stops (`stutters`). */
  readonly cycle: readonly TraceStep[];
  readonly stutters: boolean;
  /** The excepted behaviors that would end it in the real system. */
  readonly until?: readonly string[];
}

export type Counterexample = SafetyTrace | LivenessTrace;

export interface PropertyResult {
  readonly id: string;
  readonly title: string;
  readonly formula: string;
  readonly origin: string;
  readonly verdict: EngineVerdict;
  readonly detail: string;
  readonly counterexample: Counterexample | null;
  readonly depends_on?: readonly string[];
  readonly exceptions?: readonly string[];
}

export interface CapabilityFinding {
  readonly capability: string;
  readonly needed_for: string;
  readonly declared: string;
}

export interface CandidateReport {
  readonly protocol: Protocol;
  readonly signature: string;
  readonly verdict: EngineVerdict;
  readonly reasons: readonly string[];
  readonly capabilities: readonly CapabilityFinding[];
  readonly exploration: {
    readonly states: number;
    readonly transitions: number;
    readonly complete: boolean;
    readonly operations: number;
    readonly max_crashes: number;
  };
  readonly properties: readonly PropertyResult[];
  /** What the verified properties hold under. */
  readonly depends_on: readonly string[];
  readonly assumptions: readonly string[];
}

export interface Recognition {
  readonly patterns: readonly string[];
  readonly tactics: readonly string[];
}

export interface CandidateDetail {
  readonly recognition: Recognition;
  readonly report: CandidateReport;
}

/** A design no smaller valid design is inside of. */
export interface MinimalDesign extends CandidateDetail {
  readonly equivalents: readonly string[];
  readonly extensions: number;
}

export interface Relaxation {
  readonly relax: readonly string[];
  readonly example: string;
  readonly label: string;
}

export interface RejectionGroup {
  readonly property: string;
  readonly title: string;
  readonly count: number;
  readonly example: CandidateReport;
}

export interface PruningRule {
  readonly rule: string;
  readonly level: string;
  readonly reason: string;
  readonly count: number;
  readonly example: string;
}

export interface Synthesis {
  readonly outcome: Outcome;
  readonly counts: Readonly<
    Record<"verified" | "conditional" | "inconclusive" | "unknown" | "rejected", number>
  >;
  readonly search: {
    readonly max_steps: number;
    readonly step_variants: number;
    readonly sequences_considered: number;
    readonly sequences_pruned: number;
    readonly combinations_considered: number;
    readonly combinations_pruned: number;
    readonly verified_models: number;
    readonly distinct_models: number;
    readonly truncated: boolean;
    readonly cancelled: boolean;
  };
  readonly minimal_verified: readonly MinimalDesign[];
  readonly minimal_conditional: readonly MinimalDesign[];
  readonly conflicts: readonly Relaxation[];
  readonly conflicts_bounded: boolean;
  readonly rejections: readonly RejectionGroup[];
  readonly pruning: readonly PruningRule[];
}

/** Whether the platform has a capability. */
export type Tri = "yes" | "no" | "unknown";

/** What supports, or contradicts, a fact of a problem. */
export interface Evidence {
  readonly source: string;
  readonly line?: number;
  readonly end_line?: number;
  readonly quote?: string;
  readonly note?: string;
}

/** A documented exception: a behavior a property is checked without. */
export interface PropertyException {
  readonly property: string;
  readonly behavior: string;
}

/** A problem as Keel reads it (src/spec.rs). A field left out has Keel's default. */
export interface Problem {
  readonly schema: string;
  readonly name: string;
  readonly allowed_authorities: readonly string[];
  readonly capabilities: Readonly<Record<string, Tri>>;
  readonly requirements: Readonly<Record<string, boolean>>;
  readonly domain: {
    readonly stock: number;
    readonly stock_max?: number;
    readonly quantities: readonly number[];
    readonly keys?: readonly number[];
  };
  /** The number of crashes (`max_crashes`), and whether each other failure can happen. */
  readonly failures: Readonly<Record<string, number | boolean>>;
  readonly limits: Readonly<Record<string, number | boolean>>;
  readonly assumes?: readonly string[];
  readonly evidence?: Readonly<Record<string, readonly Evidence[]>>;
  readonly contradicted_by?: Readonly<Record<string, readonly Evidence[]>>;
  readonly exceptions?: readonly PropertyException[];
}

/** A time during which something is unavailable. */
export interface OutageWindow {
  readonly start_s: number;
  readonly end_s: number;
}

/** A workload (src/sim/config.rs), as far as the form shows it: the rest is in its JSON. */
export interface Workload {
  readonly name: string;
  readonly arrival: { readonly kind: string; readonly rate_per_s: number };
  readonly duration_s: number;
  readonly aggregates?: number;
  readonly seed: number;
  readonly repetitions: number;
  readonly failures: {
    readonly broker_outages: readonly OutageWindow[];
    readonly db_outages: readonly OutageWindow[];
    readonly journal_outages?: readonly OutageWindow[];
  };
}

/** The inputs of a run (src/bundle.rs, `RunRequest`): what the form sends. */
export interface RunRequest {
  readonly problem: Problem;
  /** Without a workload the run stops after the verification. */
  readonly workload: Workload | null;
  /** None: Keel's default ones. */
  readonly objectives: readonly string[];
  readonly weights: readonly (readonly [string, number])[];
  readonly workload_sensitivity: boolean;
  /** Reference designs to simulate beside the synthesized ones. */
  readonly include: readonly string[];
}

export interface Metric {
  readonly key: string;
  readonly unit: string;
  readonly higher_is_better: boolean;
}

export interface CatalogDesign {
  readonly id: string;
  readonly name: string;
  readonly signature: string;
}

/** What a run can be made of. */
export interface Meta {
  readonly engine_version: string;
  readonly scenarios: Readonly<Record<string, Problem>>;
  readonly workload_presets: Readonly<Record<string, Workload>>;
  readonly metrics: readonly Metric[];
  readonly default_objectives: readonly string[];
  readonly catalog: readonly CatalogDesign[];
}

/** A property Keel verifies for a problem. */
export interface CheckedProperty {
  readonly code: string;
  readonly title: string;
  readonly formula: string;
  readonly origin: string;
}

/** A valid problem. */
export interface CheckedProblem {
  readonly id: string;
  readonly properties: readonly CheckedProperty[];
}

export interface Run extends RunFacts {
  readonly request: RunRequest;
  readonly results: {
    readonly synthesis: Synthesis | null;
    readonly comparison: Comparison | null;
    readonly comparison_errors: readonly string[];
    readonly partial: boolean;
  };
  /** The designs a decision can choose. */
  readonly choosable: readonly Choosable[];
  /** Every decision, the latest last. */
  readonly decisions: readonly Decision[];
  /** What the results are limited to, in Keel's words. */
  readonly limitations: readonly string[];
}

export interface CandidateRow {
  readonly id: string;
  readonly verdict: EngineVerdict;
  readonly violated: readonly string[];
  readonly states: number;
  readonly minimal: boolean;
  readonly recognition: Recognition;
  readonly equivalent_to: string | null;
}

export interface CandidatePage {
  readonly total: number;
  readonly items: readonly CandidateRow[];
}

/** A metric over the repetitions: infinite when a backlog never recovered. */
export interface Stat {
  readonly n: number;
  readonly mean: number | null;
  readonly std_dev: number | null;
  readonly min: number | null;
  readonly max: number | null;
  readonly infinite_runs: number;
  readonly missing_runs: number;
  readonly missing_reason: string | null;
}

/** A sample of a repetition's time series. */
export interface SeriesPoint {
  readonly t_s: number;
  readonly outstanding_gap: number;
  readonly storage_bytes: number;
}

/** The formula's backlog and clearance time, beside the simulated ones. */
export interface AnalyticCheck {
  readonly resource: string;
  readonly expected_backlog: number;
  /** None when the arrivals take the whole capacity: the backlog cannot drain. */
  readonly expected_clearance_s: number | null;
  readonly simulated_backlog: number;
  readonly simulated_recovery_s: number | null;
  readonly assumptions: string;
}

/** A design the run simulated. */
export interface ComparedDesign {
  readonly id: string;
  readonly role: string;
  readonly label: string;
  readonly simulation: {
    readonly analytic: AnalyticCheck | null;
    readonly runs: readonly { readonly series?: readonly SeriesPoint[] }[];
    readonly summary: Readonly<Record<string, Stat>>;
  };
}

export interface Objective {
  readonly metric: string;
  readonly direction: "minimize" | "maximize";
}

export interface Pareto {
  /** The objectives compared: those that apply to the workload. */
  readonly objectives: readonly Objective[];
  readonly not_applicable: readonly (readonly [string, string])[];
  /** The designs no other design dominates. */
  readonly frontier: readonly string[];
  readonly dominated: readonly {
    readonly id: string;
    readonly dominated_by: readonly string[];
  }[];
  readonly incomparable: readonly {
    readonly a: string;
    readonly b: string;
    readonly metric: string;
    readonly reason: string;
  }[];
}

/** The frontier ranked by the weights the request gave. */
export interface Ranking {
  readonly weights: readonly (readonly [string, number])[];
  readonly normalization: string;
  readonly scores: readonly {
    readonly id: string;
    readonly score: number | null;
    readonly excluded_reason: string | null;
  }[];
}

/** The simulation of the verified designs, and how they compare (src/compare.rs). */
export interface Comparison {
  readonly request: {
    readonly workload: Workload & { readonly warmup_s: number; readonly drain_s: number };
  };
  readonly designs: readonly ComparedDesign[];
  readonly skipped: readonly { readonly id: string; readonly reason: string }[];
  readonly pareto: Pareto;
  readonly ranking: Ranking | null;
  readonly priority_sensitivity: readonly {
    readonly emphasis: string;
    readonly winners: readonly string[];
  }[];
  readonly workload_sensitivity: readonly {
    readonly variant: string;
    readonly frontier: readonly string[];
    readonly frontier_changed: boolean;
  }[];
}

/** A design a decision can choose. */
export interface Choosable {
  readonly id: string;
  readonly label: string;
  readonly frontier: boolean;
}

/** What a decision says: what the form sends. */
export interface DecisionInput {
  readonly chosen: string;
  readonly rationale: string;
  readonly rejected: readonly { readonly id: string; readonly rationale: string }[];
  readonly unresolved: readonly string[];
  readonly decided_by: string | null;
}

/** A recorded decision: a later one never replaces it. */
export interface Decision extends DecisionInput {
  readonly seq: number;
  readonly recorded_at_unix_s: number;
}
