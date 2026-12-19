// The screens of a dossier and their paths: one stable URL per screen (React Router).
import { ListOrdered, type LucideIcon, Scale, Table2 } from "lucide-react";
import { en } from "@/messages/en";

/** A section of the sidebar and the screen it opens. An entry not built yet is absent. */
export interface NavEntry {
  readonly section: keyof typeof en.sections;
  readonly label: string;
  readonly path: string;
  readonly Icon: LucideIcon;
}

export const NAV: readonly NavEntry[] = [
  { section: "overview", label: en.sections.matrix, path: "matrix", Icon: Table2 },
  { section: "findings", label: en.sections.counterexamples, path: "cex", Icon: ListOrdered },
  { section: "evidence", label: en.sections.hypotheses, path: "hypotheses", Icon: Scale },
];

/** The route of a counterexample, for the shell's breadcrumb and palette. */
export const CEX_ROUTE = "/d/:dossier/cex/:design/:scenario";

export const SET_PARAM = "set";
export const STEP_PARAM = "step";
/** The design, and the scenario, whose cell the matrix focuses first. */
export const FOCUS_PARAM = "focus";
export const FOCUS_SCENARIO_PARAM = "scenario";

export function dossierBase(dossier: string): string {
  return `/d/${encodeURIComponent(dossier)}`;
}

/** The matrix, its focus on a design's row, or on one of its cells. */
export function matrixPath(dossier: string, design?: string, scenario?: string): string {
  const base = `${dossierBase(dossier)}/matrix`;
  if (!design) return base;
  const focus = `${FOCUS_PARAM}=${encodeURIComponent(design)}`;
  return scenario
    ? `${base}?${focus}&${FOCUS_SCENARIO_PARAM}=${encodeURIComponent(scenario)}`
    : `${base}?${focus}`;
}

/** The counterexample of a cell, under a set of values when one is named. */
export function cexPath(dossier: string, design: string, scenario: string, set?: string): string {
  const base = `${dossierBase(dossier)}/cex/${encodeURIComponent(design)}/${encodeURIComponent(scenario)}`;
  return set ? `${base}?${SET_PARAM}=${encodeURIComponent(set)}` : base;
}
