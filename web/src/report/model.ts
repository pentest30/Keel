// Reads a run report: indexes its cells and names what it holds. Nothing here computes a
// verdict: every verdict shown is one the engine wrote (principle 1), CONDITIONAL included.
import type {
  Cell,
  Combined,
  HypothesisEntry,
  Overall,
  Report,
  ReportCounterexample,
  Row,
  ValueSet,
  Verdict,
} from "./types.gen";

/** How a verdict is drawn: the five symbols of section 4. */
export type VerdictKind = "holds" | "fails" | "conditional" | "inconclusive" | "none";

const KIND_OF: Readonly<Record<Overall, VerdictKind>> = {
  HOLDS: "holds",
  FAILS: "fails",
  CONDITIONAL: "conditional",
  INCONCLUSIVE: "inconclusive",
};

export function verdictKind(v: Overall | Verdict | undefined): VerdictKind {
  return v === undefined ? "none" : KIND_OF[v];
}

/** The key of a cell in the maps below. */
export function cellKey(design: string, scenario: string): string {
  return `${design}\u0000${scenario}`;
}

/** What the matrix screen shows for one cell: the run's verdict and, per set of values
 * in play, the cell the engine checked. */
export interface MatrixCell {
  readonly design: string;
  readonly scenario: string;
  readonly verdict: Overall;
  /** The keys of the hypotheses a CONDITIONAL verdict rests on. */
  readonly restsOn: readonly string[];
  /** The cells of the sets in play, the weakest set first. */
  readonly each: readonly { readonly set: ValueSet; readonly cell: Cell }[];
}

export interface ReportIndex {
  readonly report: Report;
  readonly setsById: ReadonlyMap<string, ValueSet>;
  readonly inPlay: readonly ValueSet[];
  readonly compared: readonly ValueSet[];
  /** The set the matrix's verdicts are compared with: the reference, or the first in play. */
  readonly reference: ValueSet | undefined;
  readonly cells: ReadonlyMap<string, MatrixCell>;
  readonly setCells: ReadonlyMap<string, ReadonlyMap<string, Cell>>;
  readonly combined: ReadonlyMap<string, Combined>;
  readonly counterexamples: ReadonlyMap<string, ReportCounterexample>;
  readonly hypotheses: ReadonlyMap<string, HypothesisEntry>;
}

const COMPARED = "compared";

function byCell<T extends { readonly design: string; readonly scenario: string }>(
  items: readonly T[],
): Map<string, T> {
  return new Map(items.map((c) => [cellKey(c.design, c.scenario), c]));
}

export function indexReport(report: Report): ReportIndex {
  const setsById = new Map(report.sets.map((s) => [s.id, s]));
  const inPlay = report.sets.filter((s) => s.role !== COMPARED);
  const compared = report.sets.filter((s) => s.role === COMPARED);
  const setCells = new Map(report.sets.map((s) => [s.id, byCell(s.cells)]));
  const cells = new Map<string, MatrixCell>(
    report.verdicts.map((v) => {
      const key = cellKey(v.design, v.scenario);
      const each = inPlay.flatMap((set) => {
        const cell = setCells.get(set.id)?.get(key);
        return cell ? [{ set, cell }] : [];
      });
      const m: MatrixCell = {
        design: v.design,
        scenario: v.scenario,
        verdict: v.verdict,
        restsOn: v.rests_on,
        each,
      };
      return [key, m];
    }),
  );
  const reference =
    (report.reference === null ? undefined : setsById.get(report.reference)) ?? inPlay[0];
  return {
    report,
    setsById,
    inPlay,
    compared,
    reference,
    cells,
    setCells,
    combined: byCell(report.combined),
    counterexamples: new Map(report.counterexamples.map((c) => [c.id, c])),
    hypotheses: new Map(report.hypotheses.map((h) => [h.key, h])),
  };
}

/** The verdicts of a design's row, in the order of the scenarios. */
export function rowVerdicts(ix: ReportIndex, design: string): Overall[] {
  return ix.report.scenarios.flatMap((s) => {
    const c = ix.cells.get(cellKey(design, s.name));
    return c ? [c.verdict] : [];
  });
}

export type RowFilter = "all" | "holds" | "fails" | "conditional";

export const ROW_FILTERS: readonly RowFilter[] = ["all", "holds", "fails", "conditional"];

/** Whether a row passes a filter, from the verdicts the engine wrote. */
const FILTERS: Readonly<
  Record<RowFilter, (verdicts: readonly Overall[], scenarios: number) => boolean>
> = {
  all: () => true,
  holds: (vs, scenarios) => vs.length === scenarios && vs.every((v) => v === "HOLDS"),
  fails: (vs) => vs.includes("FAILS"),
  conditional: (vs) => vs.includes("CONDITIONAL"),
};

/** Whether a row passes a filter, from the verdicts the engine wrote. */
export function rowPasses(ix: ReportIndex, row: Row, filter: RowFilter): boolean {
  return FILTERS[filter](rowVerdicts(ix, row.code), ix.report.scenarios.length);
}

/** The failing cell of a set that a FAILS (or CONDITIONAL) cell opens: the reference
 * set's when it fails there, otherwise the first set in play that fails. */
export function failingSet(
  cell: MatrixCell,
  reference: ValueSet | undefined,
): ValueSet | undefined {
  const failing = cell.each.filter((e) => e.cell.verdict === "FAILS");
  return (failing.find((e) => e.set.id === reference?.id) ?? failing[0])?.set;
}

/** The counterexample of a design and scenario under a set of values. */
export function counterexampleOf(
  ix: ReportIndex,
  design: string,
  scenario: string,
  set: string,
): ReportCounterexample | undefined {
  const id = ix.setCells.get(set)?.get(cellKey(design, scenario))?.counterexample;
  return id === undefined ? undefined : ix.counterexamples.get(id);
}

/** Designs whose verdicts are HOLDS in every scenario. */
export function holdEverywhere(ix: ReportIndex): Row[] {
  return ix.report.designs.filter((r) => rowPasses(ix, r, "holds"));
}

/** The verdicts that are CONDITIONAL. */
export function conditionalCount(ix: ReportIndex): number {
  return ix.report.verdicts.filter((v) => v.verdict === "CONDITIONAL").length;
}
