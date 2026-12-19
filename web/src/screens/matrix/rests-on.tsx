// The band "what the verdicts rest on": one badge per hypothesis with its state, its
// statement and citations in a hover card; the bounds and the state budget.
import type { ReactElement } from "react";
import {
  HYPOTHESIS_SYMBOLS,
  HypothesisIcon,
  SUPPORT_STATE,
  SUPPORT_TEXT,
} from "@/components/symbols";
import { Badge } from "@/components/ui/badge";
import { HoverCard, HoverCardContent, HoverCardTrigger } from "@/components/ui/hover-card";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { en } from "@/messages/en";
import type { ReportIndex } from "@/report/model";
import type { HypothesisEntry, Use } from "@/report/types.gen";

const USE_SHORT: Readonly<Record<Use, string>> = {
  assumed: en.hypothesis.assumedShort,
  withdrawn: en.hypothesis.withdrawnShort,
  both_ways: en.hypothesis.bothWaysShort,
};

export function usageLabel(h: HypothesisEntry): string {
  return `${USE_SHORT[h.use]}${h.chosen ? ` (${en.hypothesis.chosen})` : ""}`;
}

function HypothesisBadge({
  h,
  ix,
}: {
  readonly h: HypothesisEntry;
  readonly ix: ReportIndex;
}): ReactElement {
  const cites = h.citations.flatMap((id) => ix.report.citations.filter((c) => c.id === id));
  const state = SUPPORT_STATE[h.support];
  return (
    <HoverCard openDelay={150}>
      <HoverCardTrigger asChild>
        <button
          type="button"
          className="rounded-md focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
        >
          <Badge variant="outline" className="gap-1.5 py-1 text-sm">
            <HypothesisIcon use={state} />
            <span className="font-mono">{h.key}</span>
            <span className="text-muted-foreground">
              {HYPOTHESIS_SYMBOLS[state].char} {usageLabel(h)}
            </span>
          </Badge>
        </button>
      </HoverCardTrigger>
      <HoverCardContent className="w-96 space-y-2 text-sm">
        <p className="font-mono text-xs">{h.key}</p>
        <p>{h.statement}</p>
        <p className="flex items-center gap-1.5 text-muted-foreground">
          <HypothesisIcon use={state} />
          {SUPPORT_TEXT[h.support]} · {usageLabel(h)}
        </p>
        {h.implies.length ? (
          <p className="text-muted-foreground">{en.hypothesis.implies(h.implies.join(", "))}</p>
        ) : null}
        <div>
          <p className="text-xs font-semibold tracking-wide text-muted-foreground uppercase">
            {cites.length ? en.hypothesis.citations(cites.length) : en.hypothesis.noCitation}
          </p>
          <ul className="mt-1 space-y-1">
            {cites.map((c) => (
              <li key={c.id} className="font-mono text-xs break-all">
                {c.fact.startsWith("contradicted_by.") ? "− " : "+ "}
                {c.text}
              </li>
            ))}
          </ul>
        </div>
      </HoverCardContent>
    </HoverCard>
  );
}

export function RestsOn({ ix }: { readonly ix: ReportIndex }): ReactElement {
  const { identity, hypotheses } = ix.report;
  return (
    <section aria-labelledby="rests-on" className="space-y-2 rounded-lg border bg-card p-4">
      <h2 id="rests-on" className="text-sm font-semibold">
        {en.matrix.restsOn}
      </h2>
      <div className="flex flex-wrap items-center gap-2">
        {hypotheses.map((h) => (
          <HypothesisBadge key={h.key} h={h} ix={ix} />
        ))}
      </div>
      <div className="flex flex-wrap items-center gap-2 text-sm">
        <span className="text-muted-foreground">{en.matrix.bounds}:</span>
        {identity.bounds.map((b) => (
          <Tooltip key={b.name}>
            <TooltipTrigger asChild>
              <button
                type="button"
                className="rounded-md focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
                aria-label={`${b.name} ${b.value}: ${b.text}`}
              >
                <Badge variant="secondary">
                  {b.name} {b.value}
                </Badge>
              </button>
            </TooltipTrigger>
            <TooltipContent>{b.text}</TooltipContent>
          </Tooltip>
        ))}
        <Badge variant="secondary">{en.matrix.budget(identity.max_states)}</Badge>
        <span className="text-muted-foreground">· {en.matrix.sets(ix.report.sets.length)}</span>
      </div>
    </section>
  );
}
