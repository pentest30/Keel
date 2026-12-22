// The labels of a run's decision, in English (decision D4). Names and texts that come from Keel
// (designs, limitations, errors, the record itself) are shown as Keel wrote them.

export const decisionText = {
  title: "Decision",
  intro: "The record of what was chosen for this problem, and why.",
  notCompleted: (status: string) => `This run is ${status.toLowerCase()}`,
  notCompletedText:
    "A decision is recorded only on a completed run. The partial results can still be exported.",
  nothing: "No verified design to choose",
  nothingText: "Change the constraints and run again: the candidates' screen says what to relax.",
  record: "Record a decision",
  comparedText:
    "Choose one of the verified designs. Those of the frontier are trade-offs; choosing a dominated one needs a reason.",
  notComparedText:
    "Choose one of the minimal verified designs. Nothing compares them: the run has no simulation.",
  design: "Chosen design",
  whyNot: (id: string) => `Why not ${id}?`,
  whyNotHint: "Why not this one? (optional: the Pareto result otherwise)",
  rationale: "Rationale (required)",
  unresolved: "Unresolved items",
  unresolvedHint: "one per line",
  decidedBy: "Decided by (optional)",
  submit: "Record the decision",
  chooseFirst: "Choose a design.",
  explainFirst: "Write the rationale.",
  fixFirst: "Complete these fields first",
  refused: "Keel cannot record this decision",
  recorded: (seq: number) => `Decision ${seq} is recorded.`,
  history: "Decision history",
  historyText: "A decision is added, never overwritten: the latest one is current.",
  number: "No.",
  date: "Recorded",
  chosen: "Chosen",
  by: "Decided by",
  why: "Rationale",
  rejected: "Not chosen",
  open: "Unresolved",
  because: (id: string, why: string) => `${id}: ${why}`,
  export: "Export",
  exportText:
    "The bundle can be imported into this version of Keel, which must find the same results.",
  adr: "Download ADR (Markdown)",
  bundle: "Download bundle (JSON)",
  preview: "ADR preview",
  limitations: "Limitations",
  adrOf: (run: string) => `the ADR of ${run}`,
} as const;
