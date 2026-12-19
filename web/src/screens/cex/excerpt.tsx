// A citation's code at its revision, read by `keel serve` (`/excerpt?citation=<id>`):
// coloured, numbered, its cited lines marked. The interface asks for a citation by its
// id, never for a file.
import { ChevronDown } from "lucide-react";
import { type ReactElement, useMemo } from "react";
import { CITATION_SYMBOLS } from "@/components/symbols";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import { Skeleton } from "@/components/ui/skeleton";
import { ApiError, type Excerpt, useExcerpt } from "@/lib/api";
import { highlightLines } from "@/lib/highlight";
import { cn } from "@/lib/utils";
import { en } from "@/messages/en";
import type { Citation } from "@/report/types.gen";

const HTTP_CONFLICT = 409;

function CodeLines({ excerpt }: { readonly excerpt: Excerpt }): ReactElement {
  const html = useMemo(
    () => highlightLines(excerpt.lines, excerpt.language),
    [excerpt.lines, excerpt.language],
  );
  const { from, to } = excerpt.highlight;
  const where = excerpt.repository ? `${excerpt.repository}:${excerpt.path}` : excerpt.path;
  const state = CITATION_SYMBOLS[excerpt.state];
  return (
    <div className="space-y-1.5">
      <p className="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-muted-foreground">
        <span className="inline-flex items-center gap-1 font-medium text-foreground">
          <state.Icon aria-hidden="true" className="size-3.5" />
          {state.label}
        </span>
        <span className="font-mono">{en.cex.excerptAt(where, excerpt.revision)}</span>
      </p>
      <pre
        tabIndex={0}
        role="region"
        aria-label={en.cex.excerpt(where, from, to)}
        className="code-excerpt overflow-x-auto rounded-md border bg-muted/40 py-1 font-mono text-xs leading-5 focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
      >
        <code className="hljs grid min-w-max">
          {excerpt.lines.map((line, i) => {
            const no = excerpt.first + i;
            const cited = no >= from && no <= to;
            return (
              <span
                key={no}
                data-line={no}
                data-cited={cited || undefined}
                className={cn("code-line", cited && "code-cited")}
              >
                <span aria-hidden="true" className="code-no">
                  {no}
                </span>
                {html ? (
                  <span dangerouslySetInnerHTML={{ __html: html[i] ?? "" }} />
                ) : (
                  <span>{line}</span>
                )}
                {cited ? <span className="sr-only"> ({en.cex.cited})</span> : null}
              </span>
            );
          })}
        </code>
      </pre>
      {excerpt.check.ok || !excerpt.check.detail ? null : (
        <p className="text-xs text-muted-foreground">{excerpt.check.detail}</p>
      )}
    </div>
  );
}

export function ExcerptView({
  dossierId,
  reportId,
  citation,
}: {
  readonly dossierId: string;
  readonly reportId: string;
  readonly citation: Citation;
}): ReactElement {
  const q = useExcerpt(dossierId, citation.id, reportId);
  if (q.isPending) return <Skeleton className="h-24 w-full" />;
  if (q.error) {
    const mismatch = q.error instanceof ApiError && q.error.status === HTTP_CONFLICT;
    return (
      <p className="text-sm text-muted-foreground">
        {mismatch ? en.cex.excerptMismatch : `${en.cex.excerptFailed}: ${q.error.message}`}
      </p>
    );
  }
  return <CodeLines excerpt={q.data} />;
}

/** A citation that folds: its text and note, then its excerpt. */
export function CitationView({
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
