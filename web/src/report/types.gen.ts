// Generated from schema/report.schema.json by scripts/gen-types.mjs: do not edit.
// Run `npm run gen:types` after changing the schema.

/**
 * This interface was referenced by `Report`'s JSON-Schema
 * via the `definition` "Use".
 */
export type Use = "assumed" | "withdrawn" | "both_ways";
/**
 * This interface was referenced by `Report`'s JSON-Schema
 * via the `definition` "SupportKind".
 */
export type SupportKind = "supported" | "contradicted" | "unsourced";
/**
 * This interface was referenced by `Report`'s JSON-Schema
 * via the `definition` "Role".
 */
export type Role = "reference" | "in_play" | "compared";
/**
 * This interface was referenced by `Report`'s JSON-Schema
 * via the `definition` "Verdict".
 */
export type Verdict = "HOLDS" | "FAILS" | "INCONCLUSIVE";
/**
 * This interface was referenced by `Report`'s JSON-Schema
 * via the `definition` "Overall".
 */
export type Overall = "HOLDS" | "FAILS" | "CONDITIONAL" | "INCONCLUSIVE";

/**
 * Keel's run report, schema 1: one document per run of a sketch's matrix, the same for every sketch (keel sketch --presence --report <file>). Written by keel; the web interface reads it and never computes a verdict from it.
 */
export interface Report {
  /**
   * The version of the report's format.
   */
  schema: 1;
  identity: Identity;
  properties: Property[];
  /**
   * The columns of the matrix.
   */
  scenarios: Scenario[];
  /**
   * The rows of the matrix, in the engine's order: the fewest changes from the design as built first.
   */
  designs: Row[];
  step_kinds: Kind[];
  /**
   * The kinds of step no source cites; null without a sources file.
   */
  unsourced_kinds: string[] | null;
  hypotheses: HypothesisEntry[];
  /**
   * Every citation of the sources file, by id (<fact>/<n>).
   */
  citations: Citation[];
  /**
   * One matrix per set of values of the hypotheses explored, the weakest first.
   */
  sets: ValueSet[];
  /**
   * The id of the set every hypothesis is settled to (by the sources or the command line); null when one is explored both ways.
   */
  reference: string | null;
  /**
   * The run's verdicts over the sets in play (reference and in_play): the same every way, or CONDITIONAL. The text output of the same command shows these.
   */
  verdicts: Combined[];
  /**
   * The verdicts over every set explored, compared ones included. The same as verdicts when no set is compared.
   */
  combined: Combined[];
  /**
   * Per scenario, the designs whose verdict holds with no smaller design holding.
   */
  minimal: Minimal[];
  counterexamples: ReportCounterexample[];
}
/**
 * This interface was referenced by `Report`'s JSON-Schema
 * via the `definition` "Identity".
 */
export interface Identity {
  sketch: string;
  /**
   * sha256:<hex> of the sketch's definition: its file, or for a sketch written in Rust, its source module.
   */
  sketch_digest: string;
  as_built: string;
  bounds: Bound[];
  max_states: number;
  keel_version: string;
  /**
   * The commit Keel was built from, +modified when the tree differed.
   */
  keel_commit: string;
  /**
   * UTC, ISO 8601.
   */
  created_at: string;
  /**
   * The arguments after keel, to run it again.
   */
  command: string[];
  sources: null | SourcesIdentity;
}
/**
 * This interface was referenced by `Report`'s JSON-Schema
 * via the `definition` "Bound".
 */
export interface Bound {
  name: string;
  value: number;
  text: string;
}
/**
 * This interface was referenced by `Report`'s JSON-Schema
 * via the `definition` "SourcesIdentity".
 */
export interface SourcesIdentity {
  /**
   * sha256:<hex> of the sources file as read.
   */
  digest: string;
  about: string;
  /**
   * The revision of the code base its paths are read at.
   */
  commit: string | null;
}
/**
 * This interface was referenced by `Report`'s JSON-Schema
 * via the `definition` "Property".
 */
export interface Property {
  name: string;
  statement: string;
}
/**
 * This interface was referenced by `Report`'s JSON-Schema
 * via the `definition` "Scenario".
 */
export interface Scenario {
  name: string;
  property: string;
  faults: string[];
  actors: string[];
}
/**
 * This interface was referenced by `Report`'s JSON-Schema
 * via the `definition` "Row".
 */
export interface Row {
  code: string;
  changes: number;
  as_built: boolean;
}
/**
 * This interface was referenced by `Report`'s JSON-Schema
 * via the `definition` "Kind".
 */
export interface Kind {
  key: string;
  text: string;
  /**
   * Who takes the step: the environment (a client, the cache, the user), a run of the system (a handler, the keep-alive, the reconciler), or a fault.
   */
  role: "environment" | "run" | "fault";
}
/**
 * This interface was referenced by `Report`'s JSON-Schema
 * via the `definition` "HypothesisEntry".
 */
export interface HypothesisEntry {
  key: string;
  statement: string;
  use: Use;
  /**
   * The command line chose, over the sources.
   */
  chosen: boolean;
  support: SupportKind;
  citations: string[];
  implies: string[];
}
/**
 * This interface was referenced by `Report`'s JSON-Schema
 * via the `definition` "Citation".
 */
export interface Citation {
  /**
   * <fact>/<n>: the n-th citation of the fact, from 0.
   */
  id: string;
  /**
   * step.<kind>, assumes.<hypothesis> or contradicted_by.<hypothesis>.
   */
  fact: string;
  index: number;
  /**
   * A path of the code base, or <name>@<revision>:<path>.
   */
  source: string;
  line?: number;
  end_line?: number;
  note?: string;
  text: string;
}
/**
 * This interface was referenced by `Report`'s JSON-Schema
 * via the `definition` "ValueSet".
 */
export interface ValueSet {
  /**
   * The keys assumed, joined by +, or none.
   */
  id: string;
  label: string;
  values: {
    [k: string]: boolean | undefined;
  };
  role: Role;
  cells: Cell[];
  minimal: Minimal[];
}
/**
 * This interface was referenced by `Report`'s JSON-Schema
 * via the `definition` "Cell".
 */
export interface Cell {
  design: string;
  scenario: string;
  verdict: Verdict;
  states: number;
  counterexample?: string;
  steps?: number;
  cycle?: number;
}
/**
 * This interface was referenced by `Report`'s JSON-Schema
 * via the `definition` "Minimal".
 */
export interface Minimal {
  scenario: string;
  designs: string[];
}
/**
 * This interface was referenced by `Report`'s JSON-Schema
 * via the `definition` "Combined".
 */
export interface Combined {
  design: string;
  scenario: string;
  verdict: Overall;
  each: SetVerdict[];
  /**
   * For CONDITIONAL: the hypotheses whose value alone changes the verdict.
   */
  rests_on: string[];
}
/**
 * This interface was referenced by `Report`'s JSON-Schema
 * via the `definition` "SetVerdict".
 */
export interface SetVerdict {
  set: string;
  verdict: Verdict;
  states: number;
  counterexample?: string;
}
/**
 * This interface was referenced by `Report`'s JSON-Schema
 * via the `definition` "ReportCounterexample".
 */
export interface ReportCounterexample {
  id: string;
  set: string;
  design: string;
  scenario: string;
  /**
   * What the property expects where the steps end, part by part.
   */
  expected: StateField[];
  export: Export;
}
/**
 * This interface was referenced by `Report`'s JSON-Schema
 * via the `definition` "StateField".
 */
export interface StateField {
  name: string;
  value: string;
}
/**
 * A counterexample as keel sketch --export writes it.
 *
 * This interface was referenced by `Report`'s JSON-Schema
 * via the `definition` "Export".
 */
export interface Export {
  sketch: string;
  design: string;
  property: string;
  faults: string[];
  verdict: string;
  assumed: string[];
  withdrawn: string[];
  sources_about?: string;
  /**
   * Everyone who takes a step, in order of first appearance.
   */
  actors: string[];
  steps: ExportStep[];
  /**
   * Steps that repeat forever after steps; absent when the run stops there.
   */
  cycle?: ExportStep[];
  /**
   * Kinds of step of this counterexample that no source cites.
   */
  unsourced: string[];
}
/**
 * This interface was referenced by `Report`'s JSON-Schema
 * via the `definition` "ExportStep".
 */
export interface ExportStep {
  actor: string;
  kind: string;
  text: string;
  state: string;
  /**
   * The state after it, part by part, as in state.
   */
  fields?: StateField[];
  fault?: boolean;
  /**
   * Citations of its kind; empty when no source cites it.
   */
  sources: string[];
}
