// The screens of a run and their paths. A view the interface does not have yet opens in the
// previous one, at the same run.
import { FileCog, Gavel, LineChart, ListChecks, type LucideIcon } from "lucide-react";
import { runsText } from "@/messages/runs";

export type RunView = "problem" | "candidates" | "simulation" | "decision";

export interface RunNavEntry {
  readonly view: RunView;
  readonly label: string;
  readonly Icon: LucideIcon;
  /** Whether this interface has the view: the others are the previous interface's. */
  readonly here: boolean;
}

export const RUN_NAV: readonly RunNavEntry[] = [
  { view: "problem", label: runsText.sections.problem, Icon: FileCog, here: true },
  { view: "candidates", label: runsText.sections.candidates, Icon: ListChecks, here: true },
  { view: "simulation", label: runsText.sections.simulation, Icon: LineChart, here: false },
  { view: "decision", label: runsText.sections.decision, Icon: Gavel, here: false },
];

/** The route of a candidate, for the shell's breadcrumb. */
export const CANDIDATE_ROUTE = "/r/:run/candidates/:candidate";

export const VERDICT_PARAM = "verdict";
export const QUERY_PARAM = "q";
export const PAGE_PARAM = "page";

/** The form of a new run, from a template (`?template=`). */
export const NEW_RUN = "/r/new";
export const TEMPLATE_PARAM = "template";

export function runViewPath(run: string, view: RunView): string {
  return `/r/${encodeURIComponent(run)}/${view}`;
}

export function classicPath(run: string, view: RunView): string {
  return `/classic/#/${view}/${encodeURIComponent(run)}`;
}

/** The screen a run opens on. */
export function runPath(run: string): string {
  return runViewPath(run, "candidates");
}

export function candidatePath(run: string, candidate: string): string {
  return `${runPath(run)}/${encodeURIComponent(candidate)}`;
}
