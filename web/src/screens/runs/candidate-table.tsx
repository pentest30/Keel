// Every candidate of a run, a page at a time, as the server filters and pages them. The
// filter and the page are in the address, so that a view of the table can be shared.
import { type ReactElement, useCallback, useEffect, useState } from "react";
import { Link, useSearchParams } from "react-router";
import { CANDIDATE_VERDICTS, EngineVerdictChip } from "@/components/engine-verdict";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { cn } from "@/lib/utils";
import { en } from "@/messages/en";
import { runsText } from "@/messages/runs";
import { type CandidateFilter, PAGE_SIZE, useCandidates } from "@/runs/api";
import { PAGE_PARAM, QUERY_PARAM, VERDICT_PARAM, candidatePath } from "@/runs/paths";
import type { CandidateRow } from "@/runs/types";

const text = runsText.candidates;

/** How long the filter waits for the next key before it asks the server. */
const DEBOUNCE_MS = 250;

const HEADS = [
  text.candidate,
  text.verdict,
  text.violated,
  text.statesHead,
  text.minimalHead,
  text.resembles,
  text.equivalent,
];

function readFilter(params: URLSearchParams): CandidateFilter {
  const asked = params.get(VERDICT_PARAM);
  const page = Number(params.get(PAGE_PARAM));
  return {
    verdict: CANDIDATE_VERDICTS.find((v) => v === asked) ?? "",
    q: params.get(QUERY_PARAM) ?? "",
    page: Number.isInteger(page) && page > 0 ? page : 1,
  };
}

/** The filter as the address has it: only what differs from the whole table. */
function toParams(f: CandidateFilter): Record<string, string> {
  return {
    ...(f.verdict ? { [VERDICT_PARAM]: f.verdict } : {}),
    ...(f.q ? { [QUERY_PARAM]: f.q } : {}),
    ...(f.page > 1 ? { [PAGE_PARAM]: String(f.page) } : {}),
  };
}

function matchesText(total: number, page: number): string {
  const first = (page - 1) * PAGE_SIZE + 1;
  return total && first > total
    ? text.pastEnd(total)
    : text.matches(total, first, Math.min(first + PAGE_SIZE - 1, total));
}

/** The text of the filter: what the address says, which a link or the browser's history can
 * change, and what is typed over it. The address repeats a text just asked for: typing goes
 * on through that one change, and `asked` is forgotten with it. */
function useFilterText(q: string, ask: (q: string) => void): [string, (typed: string) => void] {
  const [typed, setTyped] = useState(q);
  const [asked, setAsked] = useState<string | null>(null);
  const [seen, setSeen] = useState(q);
  if (q !== seen) {
    setSeen(q);
    setAsked(null);
    if (q !== asked) setTyped(q);
  }
  useEffect(() => {
    if (typed === q) return undefined;
    const timer = setTimeout(() => {
      setAsked(typed);
      ask(typed);
    }, DEBOUNCE_MS);
    return () => clearTimeout(timer);
  }, [typed, q, ask]);
  return [typed, setTyped];
}

function Row({ run, c }: { readonly run: string; readonly c: CandidateRow }): ReactElement {
  return (
    <TableRow>
      <TableHead scope="row" className="font-mono text-xs">
        <Link
          to={candidatePath(run, c.id)}
          className="underline-offset-4 hover:underline focus-visible:underline"
        >
          {c.id}
        </Link>
      </TableHead>
      <TableCell>
        <EngineVerdictChip verdict={c.verdict} />
      </TableCell>
      <TableCell>{c.violated.join(", ")}</TableCell>
      <TableCell className="text-right tabular-nums">{c.states.toLocaleString("en")}</TableCell>
      <TableCell>{c.minimal ? text.minimalMark : null}</TableCell>
      <TableCell className="min-w-56 whitespace-normal">
        {c.recognition.patterns.join(" + ")}
      </TableCell>
      <TableCell className="font-mono text-xs text-muted-foreground">{c.equivalent_to}</TableCell>
    </TableRow>
  );
}

function Rows({
  run,
  items,
  stale,
}: {
  readonly run: string;
  readonly items: readonly CandidateRow[];
  readonly stale: boolean;
}): ReactElement {
  return (
    <Table aria-label={text.all} aria-busy={stale} className={cn({ "opacity-60": stale })}>
      <TableHeader>
        <TableRow>
          {HEADS.map((h) => (
            <TableHead key={h} scope="col">
              {h}
            </TableHead>
          ))}
        </TableRow>
      </TableHeader>
      <TableBody>
        {items.map((c) => (
          <Row key={c.id} run={run} c={c} />
        ))}
      </TableBody>
    </Table>
  );
}

function VerdictSelect({
  value,
  onChange,
}: {
  readonly value: string;
  readonly onChange: (verdict: string) => void;
}): ReactElement {
  return (
    <select
      aria-label={text.filterVerdict}
      value={value}
      onChange={(e) => onChange(e.target.value)}
      className="h-9 rounded-md border border-input bg-background px-2 text-sm shadow-xs outline-none focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50"
    >
      <option value="">{text.anyVerdict}</option>
      {CANDIDATE_VERDICTS.map((v) => (
        <option key={v} value={v}>
          {v}
        </option>
      ))}
    </select>
  );
}

export function CandidateTable({ run }: { readonly run: string }): ReactElement {
  const [params, setParams] = useSearchParams();
  const filter = readFilter(params);
  const { data, error, isPlaceholderData } = useCandidates(run, filter);
  const change = useCallback(
    (next: Partial<CandidateFilter>, replace: boolean): void =>
      setParams((now) => toParams({ ...readFilter(now), ...next }), { replace }),
    [setParams],
  );
  const askText = useCallback((q: string): void => change({ q, page: 1 }, true), [change]);
  const [typed, setTyped] = useFilterText(filter.q, askText);
  const total = data?.total ?? 0;
  const lastPage = Math.max(1, Math.ceil(total / PAGE_SIZE));

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center gap-3">
        <VerdictSelect
          value={filter.verdict}
          onChange={(verdict) => change({ verdict, page: 1 }, true)}
        />
        <Input
          type="search"
          value={typed}
          onChange={(e) => setTyped(e.target.value)}
          placeholder={text.filterText}
          aria-label={text.filterText}
          className="w-72"
        />
        <p aria-live="polite" className="text-sm text-muted-foreground">
          {data ? matchesText(total, filter.page) : null}
        </p>
        <div className="ml-auto flex gap-2">
          <Button
            variant="outline"
            size="sm"
            disabled={filter.page === 1}
            onClick={() => change({ page: Math.min(filter.page - 1, lastPage) }, false)}
          >
            {text.previous}
          </Button>
          <Button
            variant="outline"
            size="sm"
            disabled={filter.page >= lastPage}
            onClick={() => change({ page: filter.page + 1 }, false)}
          >
            {text.next}
          </Button>
        </div>
      </div>
      {error ? (
        <p role="alert" className="text-sm">
          {en.app.error(text.title)}: {error.message}
        </p>
      ) : null}
      {data ? <Rows run={run} items={data.items} stale={isPlaceholderData} /> : null}
    </div>
  );
}
