// The panel of the chosen step: its actor and action, the state before and after it, the
// code its kind models (each citation's excerpt at its revision) and the analyst's note.
import { ChevronDown, ChevronUp } from "lucide-react";
import type { ReactElement, Ref } from "react";
import { STEP_SYMBOLS, StepIcon } from "@/components/symbols";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import type { Annotation } from "@/lib/api";
import { cn } from "@/lib/utils";
import { en } from "@/messages/en";
import type { SeqStep } from "@/report/sequence";
import type { Citation } from "@/report/types.gen";
import { ExcerptView } from "./excerpt";

function StateTable({ s }: { readonly s: SeqStep }): ReactElement {
  const before = new Map((s.before ?? []).map((f) => [f.name, f.value]));
  const changed = new Set(s.changes.map((c) => c.name));
  const fields = s.step.fields ?? [];
  return (
    <section aria-labelledby="step-state" className="space-y-1.5">
      <h3 id="step-state" className="text-sm font-semibold">
        {en.cex.state}
      </h3>
      {s.before ? null : <p className="text-xs text-muted-foreground">{en.cex.initial}</p>}
      {fields.length ? (
        <table className="w-full text-sm">
          <thead>
            <tr className="border-b text-left text-xs text-muted-foreground">
              <th scope="col" className="py-1 pr-2 font-medium">
                {en.cex.field}
              </th>
              {s.before ? (
                <th scope="col" className="py-1 pr-2 font-medium">
                  {en.cex.before}
                </th>
              ) : null}
              <th scope="col" className="py-1 font-medium">
                {en.cex.after}
              </th>
            </tr>
          </thead>
          <tbody>
            {fields.map((f) => {
              const isChanged = changed.has(f.name);
              return (
                <tr key={f.name} data-changed={isChanged || undefined} className="border-b">
                  <th scope="row" className="py-1 pr-2 text-left font-normal">
                    {f.name}
                  </th>
                  {s.before ? (
                    <td className="py-1 pr-2 font-mono text-xs">{before.get(f.name) ?? "–"}</td>
                  ) : null}
                  <td className="py-1 font-mono text-xs">
                    {isChanged ? (
                      <mark className="rounded-sm bg-mark px-1 text-mark-foreground">
                        {f.value}
                        <span className="sr-only"> ({en.cex.changed})</span>
                      </mark>
                    ) : (
                      f.value
                    )}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      ) : (
        <p className="font-mono text-xs">{s.step.state}</p>
      )}
    </section>
  );
}

function AnnotationNote({ a }: { readonly a: Annotation }): ReactElement {
  const by = en.cex.annotationBy(a.author, a.date);
  return (
    <aside
      aria-label={en.cex.annotation}
      className="space-y-1 rounded-md border border-dashed bg-muted/40 p-3 text-sm"
    >
      <p className="flex items-center gap-1.5 font-medium">
        <StepIcon kind="annotated" />
        {en.cex.annotation}
      </p>
      <p>{a.text}</p>
      {by ? <p className="text-xs text-muted-foreground">{by}</p> : null}
    </aside>
  );
}

function CitationView({
  c,
  dossierId,
  reportId,
}: {
  readonly c: Citation;
  readonly dossierId: string;
  readonly reportId: string;
}): ReactElement {
  return (
    <Collapsible defaultOpen className="space-y-1.5 rounded-md border p-2">
      <CollapsibleTrigger asChild>
        <Button
          variant="ghost"
          size="sm"
          className="group h-auto w-full justify-between gap-2 px-1 py-1 text-left font-mono text-xs whitespace-normal"
        >
          <span>{c.text}</span>
          <ChevronDown
            aria-hidden="true"
            className="shrink-0 transition-transform group-data-[state=open]:rotate-180"
          />
        </Button>
      </CollapsibleTrigger>
      {c.note ? (
        <p className="px-1 text-xs text-muted-foreground">
          {en.cex.note}: {c.note}
        </p>
      ) : null}
      <CollapsibleContent>
        <ExcerptView dossierId={dossierId} reportId={reportId} citation={c} />
      </CollapsibleContent>
    </Collapsible>
  );
}

export interface StepPanelProps {
  readonly s: SeqStep;
  readonly total: number;
  readonly dossierId: string;
  readonly reportId: string;
  readonly onMove: (n: number) => void;
  readonly headingRef?: Ref<HTMLHeadingElement>;
  /** Whether the panel draws its own title (a sheet has one already). */
  readonly titled?: boolean;
}

export function StepPanel({
  s,
  total,
  dossierId,
  reportId,
  onMove,
  headingRef,
  titled = true,
}: StepPanelProps): ReactElement {
  const symbol = STEP_SYMBOLS[s.role];
  return (
    <section aria-labelledby="step-title" className="space-y-4">
      <div className="flex items-center justify-between gap-2">
        <h2
          id="step-title"
          ref={headingRef}
          tabIndex={-1}
          className={cn("text-lg font-semibold outline-none", !titled && "sr-only")}
        >
          {en.cex.stepOf(s.n, total)}
        </h2>
        <div className="flex gap-1">
          <Button
            variant="outline"
            size="icon"
            aria-label={en.cex.previous}
            disabled={s.n <= 1}
            onClick={() => onMove(s.n - 1)}
          >
            <ChevronUp aria-hidden="true" />
          </Button>
          <Button
            variant="outline"
            size="icon"
            aria-label={en.cex.next}
            disabled={s.n >= total}
            onClick={() => onMove(s.n + 1)}
          >
            <ChevronDown aria-hidden="true" />
          </Button>
        </div>
      </div>
      <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1.5 text-sm">
        <dt className="text-muted-foreground">{en.cex.actor}</dt>
        <dd>{s.step.actor}</dd>
        <dt className="text-muted-foreground">{en.cex.action}</dt>
        <dd>{s.step.text}</dd>
        <dt className="text-muted-foreground">{en.cex.kind}</dt>
        <dd className="flex flex-wrap items-center gap-1.5">
          <StepIcon kind={s.role} />
          <span>{symbol.label}</span>
          {s.repeating ? (
            <span className="inline-flex items-center gap-1">
              <StepIcon kind="repeating" />
              {STEP_SYMBOLS.repeating.label}
            </span>
          ) : null}
          <code className="rounded bg-muted px-1 font-mono text-xs">{s.step.kind}</code>
        </dd>
        {s.kindText ? (
          <>
            <dt className="text-muted-foreground">{en.cex.models}</dt>
            <dd>{s.kindText}</dd>
          </>
        ) : null}
      </dl>
      {s.annotation ? <AnnotationNote a={s.annotation} /> : null}
      <StateTable s={s} />
      <section aria-labelledby="step-citations" className="space-y-2">
        <h3 id="step-citations" className="text-sm font-semibold">
          {en.cex.citations}
        </h3>
        {s.citations.length ? (
          s.citations.map((c) => (
            <CitationView key={c.id} c={c} dossierId={dossierId} reportId={reportId} />
          ))
        ) : (
          <p className="text-sm text-muted-foreground">{en.cex.noCitation}</p>
        )}
      </section>
    </section>
  );
}
