// What the decision's form holds, and the decision it stands for.
import type { Decision, DecisionInput } from "./types";

export interface DecisionForm {
  readonly chosen: string;
  readonly rationale: string;
  /** Why each other design is not chosen, by its id. */
  readonly whyNot: Readonly<Record<string, string>>;
  /** One item per line. */
  readonly unresolved: string;
  readonly decidedBy: string;
}

/** The form of a run: it starts from what the latest decision left open. */
export function startingForm(decisions: readonly Decision[]): DecisionForm {
  const last = decisions.at(-1);
  return {
    chosen: last?.chosen ?? "",
    rationale: "",
    whyNot: {},
    unresolved: last?.unresolved.join("\n") ?? "",
    decidedBy: last?.decided_by ?? "",
  };
}

const filled = (text: string): boolean => text.trim() !== "";

export function toDecision(form: DecisionForm): DecisionInput {
  return {
    chosen: form.chosen,
    rationale: form.rationale,
    rejected: Object.entries(form.whyNot)
      .filter(([id, why]) => id !== form.chosen && filled(why))
      .map(([id, rationale]) => ({ id, rationale })),
    unresolved: form.unresolved
      .split("\n")
      .map((line) => line.trim())
      .filter(filled),
    decided_by: form.decidedBy.trim() || null,
  };
}
