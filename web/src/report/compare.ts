// The sets of values a report explored, and how the matrix of one differs from the
// reference's. The verdicts compared are the engine's, cell by cell: nothing here decides a
// verdict, it only says where two that Keel wrote are not the same.
import { cellKey, type ReportIndex, verdictKind } from "./model";
import type { Overall, SetVerdict, Verdict } from "./types.gen";

/** The id under which the screen shows the combined matrix, beside the sets. */
export const COMBINED = "combined";

export interface Shown {
  /** A set's id, or COMBINED. */
  readonly id: string;
  readonly label: string;
  readonly role: "reference" | "in_play" | "compared" | "combined";
}

/** The matrices the screen offers: each set of the report, then the combined one. */
export function shownMatrices(ix: ReportIndex, combinedLabel: string): Shown[] {
  const sets = ix.report.sets.map((s): Shown => ({ id: s.id, label: s.label, role: s.role }));
  return [...sets, { id: COMBINED, label: combinedLabel, role: "combined" }];
}

/** The verdict of each cell of a matrix, by cellKey. */
export function verdictsOf(ix: ReportIndex, id: string): ReadonlyMap<string, Overall | Verdict> {
  if (id === COMBINED) {
    return new Map([...ix.combined].map(([k, c]) => [k, c.verdict]));
  }
  return new Map([...(ix.setCells.get(id) ?? new Map())].map(([k, c]) => [k, c.verdict]));
}

export interface Change {
  readonly design: string;
  readonly scenario: string;
  readonly from: Overall | Verdict | undefined;
  readonly to: Overall | Verdict | undefined;
}

/** The cells, in the order of the designs and the scenarios, whose verdict in a matrix is
 * not the one the base matrix has. */
export function changesFrom(ix: ReportIndex, base: string, id: string): Change[] {
  const from = verdictsOf(ix, base);
  const to = verdictsOf(ix, id);
  return ix.report.designs.flatMap((d) =>
    ix.report.scenarios.flatMap((s): Change[] => {
      const k = cellKey(d.code, s.name);
      const a = from.get(k);
      const b = to.get(k);
      return verdictKind(a) === verdictKind(b)
        ? []
        : [{ design: d.code, scenario: s.name, from: a, to: b }];
    }),
  );
}

/** The designs a list of changes touches, in the order of the report. */
export function changedDesigns(ix: ReportIndex, changes: readonly Change[]): string[] {
  const touched = new Set(changes.map((c) => c.design));
  return ix.report.designs.filter((d) => touched.has(d.code)).map((d) => d.code);
}

/** A cell of a design whose verdict is not the same under every set of values. */
export interface Dependent {
  readonly scenario: string;
  readonly verdict: Overall;
  /** The verdict under each set, as the report's combined matrix gives it. */
  readonly each: readonly SetVerdict[];
  readonly restsOn: readonly string[];
}

/** The cells of a design whose verdict changes with the values of the hypotheses, as the
 * report's combined matrix gives the verdict under each set: CONDITIONAL where it holds
 * under one and fails under another, and any other difference (inconclusive under one). */
export function dependenceOf(ix: ReportIndex, design: string): Dependent[] {
  return ix.report.scenarios.flatMap((s): Dependent[] => {
    const c = ix.combined.get(cellKey(design, s.name));
    if (!c) return [];
    const kinds = new Set(c.each.map((e) => verdictKind(e.verdict)));
    return kinds.size > 1
      ? [{ scenario: s.name, verdict: c.verdict, each: c.each, restsOn: c.rests_on }]
      : [];
  });
}
