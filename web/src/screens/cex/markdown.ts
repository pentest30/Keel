// A counterexample as Markdown, with the characters of section 4 and the citations of each
// step: what "Copy as Markdown" puts on the clipboard.
import { STEP_SYMBOLS, VERDICT_SYMBOLS } from "@/components/symbols";
import { finalCheck, marksOf, type SeqStep, type Sequence } from "@/report/sequence";

export interface MarkdownFacts {
  readonly title: string;
  readonly statement: string | undefined;
  readonly tip: string;
  readonly setLabel: string;
  readonly states: number | undefined;
  readonly kindText: (kind: string) => string | undefined;
}

const NONE = "none";

const list = (items: readonly string[]): string => items.join(", ") || NONE;

function stepLine(s: SeqStep): string {
  const marks = marksOf(s)
    .map((m) => STEP_SYMBOLS[m].char)
    .join("");
  const cites = s.step.sources.length ? ` [${s.step.sources.join(", ")}]` : "";
  const changed = s.changes.length
    ? [
        `   changed: ${s.changes.map((c) => `${c.name} ${c.before ?? "?"} → ${c.after}`).join("; ")}`,
      ]
    : [];
  const note = s.annotation ? [`   ! analyst: ${s.annotation.text}`] : [];
  return [
    `${s.n}. ${marks} ${s.step.actor}: ${s.step.text}${cites}`,
    `   state: ${s.step.state}`,
    ...changed,
    ...note,
  ].join("\n");
}

/** The trace in Markdown: a header, the steps, the cycle, the final state, the kinds of
 * step with no source, and the legend of the characters. */
export function toMarkdown(seq: Sequence, facts: MarkdownFacts): string {
  const e = seq.cx.export;
  const states =
    facts.states === undefined ? [] : [`- States explored: ${facts.states.toLocaleString("en")}`];
  const head = [
    `# ${facts.title}`,
    "",
    ...(facts.statement ? [`> ${facts.statement}`, ""] : []),
    `- ${VERDICT_SYMBOLS.fails.char} ${facts.tip}`,
    `- Design: ${e.design}`,
    `- Scenario: ${seq.cx.scenario} (faults: ${list(e.faults)})`,
    `- Values of the hypotheses: ${facts.setLabel} (assumed: ${list(e.assumed)}; withdrawn: ${list(e.withdrawn)})`,
    ...states,
    "",
    "## Steps",
    "",
  ];
  const cycle = seq.cycle.length
    ? ["", `## ${STEP_SYMBOLS.repeating.char} Repeating forever`, "", ...seq.cycle.map(stepLine)]
    : [];
  const final = finalCheck(seq);
  const ending = final.length
    ? [
        "",
        "## Final state",
        "",
        ...final.map(
          (f) => `- ${f.ok ? "=" : "≠"} ${f.name}: ${f.value ?? "?"} (expected ${f.expected})`,
        ),
      ]
    : [];
  const unsourced = e.unsourced.length
    ? [
        "",
        "## Kinds of step with no source",
        "",
        ...e.unsourced.map((k) => {
          const text = facts.kindText(k);
          return text ? `- ${k}: ${text}` : `- ${k}`;
        }),
      ]
    : [];
  const legend = [
    "",
    `Steps: ${STEP_SYMBOLS.environment.char} action of the environment, ${STEP_SYMBOLS.run.char} step of a run, ${STEP_SYMBOLS.fault.char} fault, ${STEP_SYMBOLS.repeating.char} repeating forever, ${STEP_SYMBOLS.annotated.char} annotated by the analyst.`,
  ];
  return [
    ...head,
    ...seq.prefix.map(stepLine),
    ...cycle,
    ...ending,
    ...unsourced,
    ...legend,
    "",
  ].join("\n");
}
