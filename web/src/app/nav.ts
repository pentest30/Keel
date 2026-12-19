// The screens of a dossier and their paths: one stable URL per screen (React Router).
import { type LucideIcon, Table2 } from "lucide-react";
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
];

export const SET_PARAM = "set";

export function dossierBase(dossier: string): string {
  return `/d/${encodeURIComponent(dossier)}`;
}

/** The counterexample of a cell, under a set of values when one is named. */
export function cexPath(dossier: string, design: string, scenario: string, set?: string): string {
  const base = `${dossierBase(dossier)}/cex/${encodeURIComponent(design)}/${encodeURIComponent(scenario)}`;
  return set ? `${base}?${SET_PARAM}=${encodeURIComponent(set)}` : base;
}
