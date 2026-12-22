// The names of the compared designs: two never share one.
import { simulationText as text } from "@/messages/simulation";
import type { ComparedDesign } from "./types";

export interface NamedDesign {
  readonly design: ComparedDesign;
  readonly name: string;
}

const RETENTION = "retention";

/** The patterns Keel recognizes, and whether the design bounds what it keeps. */
function nameOf({ id, label, role }: ComparedDesign): string {
  const name = label || id;
  return role.includes(RETENTION) ? `${name} + ${text.retention}` : name;
}

export function namedDesigns(designs: readonly ComparedDesign[]): readonly NamedDesign[] {
  const names = designs.map(nameOf);
  return designs.map((design, i) => {
    const name = names[i] ?? design.id;
    const shared = names.filter((n) => n === name).length > 1;
    return { design, name: shared ? `${name} (${design.id})` : name };
  });
}

/** The name of each compared design, by its id. */
export function namesOf(designs: readonly NamedDesign[]): ReadonlyMap<string, string> {
  return new Map(designs.map(({ design, name }) => [design.id, name]));
}
