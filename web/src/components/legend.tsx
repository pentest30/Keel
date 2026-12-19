// The legend of the symbols a screen shows: always visible beside them (principle 3).
import type { ReactElement } from "react";
import { en } from "@/messages/en";
import type { VerdictKind } from "@/report/model";
import type { Use } from "@/report/types.gen";
import {
  HYPOTHESIS_SYMBOLS,
  HypothesisIcon,
  STEP_SYMBOLS,
  StepIcon,
  type StepSymbolKind,
  VERDICT_SYMBOLS,
  VerdictIcon,
  verdictClass,
} from "./symbols";

export type LegendGroup = "verdicts" | "steps" | "hypotheses";

const VERDICT_TEXT: Readonly<Record<VerdictKind, string>> = {
  holds: "exhaustive, no counterexample",
  fails: "a counterexample opens",
  conditional: "depends on a hypothesis",
  inconclusive: "state budget reached",
  none: "not checked",
};

function Item({
  symbol,
  char,
  label,
  detail,
}: {
  readonly symbol: ReactElement;
  readonly char: string;
  readonly label: string;
  readonly detail?: string;
}): ReactElement {
  return (
    <li className="flex items-center gap-2">
      {symbol}
      <span>
        <span className="font-medium">{label}</span>
        <span className="text-muted-foreground"> ({char})</span>
        {detail ? <span className="text-muted-foreground">: {detail}</span> : null}
      </span>
    </li>
  );
}

function Verdicts(): ReactElement {
  const kinds = Object.keys(VERDICT_SYMBOLS) as VerdictKind[]; // keys of a Record<VerdictKind, …>
  return (
    <ul className="space-y-1.5">
      {kinds.map((k) => (
        <Item
          key={k}
          symbol={
            <span
              className={`${verdictClass(k)} inline-flex size-6 shrink-0 items-center justify-center rounded`}
            >
              <VerdictIcon kind={k} className="size-3.5" />
            </span>
          }
          char={VERDICT_SYMBOLS[k].char}
          label={VERDICT_SYMBOLS[k].label}
          detail={VERDICT_TEXT[k]}
        />
      ))}
    </ul>
  );
}

function Steps(): ReactElement {
  const kinds = Object.keys(STEP_SYMBOLS) as StepSymbolKind[]; // keys of a Record<StepSymbolKind, …>
  return (
    <ul className="space-y-1.5">
      {kinds.map((k) => (
        <Item
          key={k}
          symbol={<StepIcon kind={k} className="size-4 shrink-0" />}
          char={STEP_SYMBOLS[k].char}
          label={STEP_SYMBOLS[k].label}
        />
      ))}
    </ul>
  );
}

function Hypotheses(): ReactElement {
  const uses = Object.keys(HYPOTHESIS_SYMBOLS) as Use[]; // keys of a Record<Use, …>
  return (
    <ul className="space-y-1.5">
      {uses.map((u) => (
        <Item
          key={u}
          symbol={<HypothesisIcon use={u} className="shrink-0" />}
          char={HYPOTHESIS_SYMBOLS[u].char}
          label={HYPOTHESIS_SYMBOLS[u].label}
        />
      ))}
    </ul>
  );
}

const GROUPS: Readonly<
  Record<LegendGroup, { readonly title: string; readonly Body: () => ReactElement }>
> = {
  verdicts: { title: en.legend.verdicts, Body: Verdicts },
  steps: { title: en.legend.steps, Body: Steps },
  hypotheses: { title: en.legend.hypotheses, Body: Hypotheses },
};

export function Legend({ groups }: { readonly groups: readonly LegendGroup[] }): ReactElement {
  return (
    <section aria-labelledby="legend-title" className="rounded-lg border bg-card p-4 text-sm">
      <h2 id="legend-title" className="mb-3 font-semibold">
        {en.legend.title}
      </h2>
      <div className="space-y-4">
        {groups.map((g) => {
          const { title, Body } = GROUPS[g];
          return (
            <div key={g}>
              <h3 className="mb-1.5 text-xs font-semibold tracking-wide text-muted-foreground uppercase">
                {title}
              </h3>
              <Body />
            </div>
          );
        })}
      </div>
    </section>
  );
}
