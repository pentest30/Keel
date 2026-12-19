// A counterexample as a sequence of steps between actors: what each step changed (from
// the structured state Keel wrote), the code it models (the citations of its kind) and
// the analyst's annotation. Nothing here judges a step: it reads what the report holds.
import type { Annotation } from "@/lib/api";
import type { Citation, ExportStep, ReportCounterexample, StateField } from "./types.gen";
import type { ReportIndex } from "./model";

export type StepRole = "environment" | "run" | "fault";
export type StepMark = StepRole | "repeating" | "annotated";

export interface FieldChange {
  readonly name: string;
  readonly before: string | undefined;
  readonly after: string;
}

export interface SeqStep {
  /** Counted from 1 over the steps, then the cycle. */
  readonly n: number;
  readonly step: ExportStep;
  /** Part of the cycle that repeats forever. */
  readonly repeating: boolean;
  readonly role: StepRole;
  /** What the kind of step does, as the sketch says. */
  readonly kindText: string | undefined;
  readonly before: readonly StateField[] | undefined;
  readonly changes: readonly FieldChange[];
  readonly citations: readonly Citation[];
  readonly annotation: Annotation | undefined;
}

export interface Sequence {
  readonly cx: ReportCounterexample;
  readonly steps: readonly SeqStep[];
  readonly prefix: readonly SeqStep[];
  readonly cycle: readonly SeqStep[];
}

const STEP_FACT = "step.";

/** The fields that differ from the state before (all of them after the first step). */
export function changesOf(
  before: readonly StateField[] | undefined,
  after: readonly StateField[],
): FieldChange[] {
  const old = new Map((before ?? []).map((f) => [f.name, f.value]));
  return after
    .filter((f) => before !== undefined && old.get(f.name) !== f.value)
    .map((f) => ({ name: f.name, before: old.get(f.name), after: f.value }));
}

/** The role of a step: a fault when Keel marks it so, otherwise its kind's. */
function roleOf(ix: ReportIndex, step: ExportStep): StepRole {
  if (step.fault) return "fault";
  return ix.report.step_kinds.find((k) => k.key === step.kind)?.role ?? "run";
}

/** Whether an annotation is about a step of this counterexample. */
function annotates(a: Annotation, cx: ReportCounterexample, n: number): boolean {
  return (
    a.design === cx.design &&
    a.scenario === cx.scenario &&
    a.step === n &&
    (a.set === undefined || a.set === cx.set)
  );
}

export function sequence(
  ix: ReportIndex,
  cx: ReportCounterexample,
  annotations: readonly Annotation[],
): Sequence {
  const all = [...cx.export.steps, ...(cx.export.cycle ?? [])];
  const prefixLength = cx.export.steps.length;
  const steps = all.map((step, i): SeqStep => {
    const n = i + 1;
    const before = i ? all[i - 1]?.fields : undefined;
    return {
      n,
      step,
      repeating: i >= prefixLength,
      role: roleOf(ix, step),
      kindText: ix.report.step_kinds.find((k) => k.key === step.kind)?.text,
      before,
      changes: changesOf(before, step.fields ?? []),
      citations: ix.report.citations.filter((c) => c.fact === `${STEP_FACT}${step.kind}`),
      annotation: annotations.find((a) => annotates(a, cx, n)),
    };
  });
  return {
    cx,
    steps,
    prefix: steps.slice(0, prefixLength),
    cycle: steps.slice(prefixLength),
  };
}

export interface FinalField {
  readonly name: string;
  readonly value: string | undefined;
  readonly expected: string;
  readonly ok: boolean;
}

/** The final state compared to the state the property expects, when the report gives it. */
export function finalCheck(seq: Sequence): FinalField[] {
  const last = seq.steps.at(-1)?.step.fields ?? [];
  const values = new Map(last.map((f) => [f.name, f.value]));
  return seq.cx.expected.map((e) => {
    const value = values.get(e.name);
    return { name: e.name, value, expected: e.value, ok: value === e.value };
  });
}

/** The marks of a step: its role, then whether it repeats and whether it is annotated. */
export function marksOf(s: SeqStep): StepMark[] {
  const repeating: StepMark[] = s.repeating ? ["repeating"] : [];
  const annotated: StepMark[] = s.annotation ? ["annotated"] : [];
  return [s.role, ...repeating, ...annotated];
}
