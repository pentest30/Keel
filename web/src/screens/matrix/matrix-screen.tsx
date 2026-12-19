// Screen 1, the matrix: which designs hold, in which scenarios, and what the verdicts
// rest on. Every symbol is a verdict the engine wrote in the report.
import { type ReactElement, useMemo, useRef } from "react";
import { useSearchParams } from "react-router";
import { cexPath } from "@/app/nav";
import { REPORT_PARAM, useCurrent } from "@/app/current";
import { Legend } from "@/components/legend";
import { VerdictChip, verdictTip } from "@/components/symbols";
import { Badge } from "@/components/ui/badge";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { en } from "@/messages/en";
import {
  cellKey,
  conditionalCount,
  failingSet,
  holdEverywhere,
  type MatrixCell,
  ROW_FILTERS,
  type ReportIndex,
  type RowFilter,
  rowPasses,
  rowVerdicts,
  verdictKind,
} from "@/report/model";
import type { Row, Scenario } from "@/report/types.gen";
import { Failed, Loading } from "../status";
import { Grid, type SortBy } from "./grid";
import { RestsOn } from "./rests-on";
import { type CellView, setCellTip, VerdictCell } from "./verdict-cell";

const FILTER_PARAM = "filter";
const SEARCH_PARAM = "q";
const SORT_PARAM = "sort";
const FOCUS_PARAM = "focus";

const FILTER_LABELS: Readonly<Record<RowFilter, string>> = {
  all: en.matrix.filterAll,
  holds: en.matrix.filterHolds,
  fails: en.matrix.filterFails,
  conditional: en.matrix.filterConditional,
};

const SORTS: readonly SortBy[] = ["changes", "code"];
const SORT_LABELS: Readonly<Record<SortBy, string>> = {
  changes: en.matrix.sortChanges,
  code: en.matrix.sortCode,
};

/** Adds `report=` to a path when the report shown is not the dossier's latest. */
export function withReport(
  path: string,
  report: string | undefined,
  latest: string | undefined,
): string {
  if (!report || report === latest) return path;
  const sep = path.includes("?") ? "&" : "?";
  return `${path}${sep}${REPORT_PARAM}=${encodeURIComponent(report)}`;
}

/** What a cell of the run's matrix shows, from the verdicts in the report. */
export function cellView(
  ix: ReportIndex,
  mc: MatrixCell,
  href: (set: string | undefined) => string,
): CellView {
  const kind = verdictKind(mc.verdict);
  const reference = ix.reference;
  const failing = failingSet(mc, reference);
  const each = mc.each.map((e) => ({
    set: e.set,
    cell: e.cell,
    href:
      e.cell.verdict === "FAILS"
        ? href(e.set.id === reference?.id ? undefined : e.set.id)
        : undefined,
  }));
  const main =
    mc.each.find((e) => e.set.id === failing?.id) ??
    mc.each.find((e) => e.set.id === reference?.id) ??
    mc.each[0];
  const tip = verdictTip(kind, {
    states: main?.cell.states,
    steps: main?.cell.steps,
    restsOn: mc.restsOn,
  });
  const several = mc.each.length > 1;
  return {
    design: mc.design,
    scenario: mc.scenario,
    kind,
    tip,
    more: several ? mc.each.map((e) => `${e.set.label}: ${setCellTip(e.cell)}`) : undefined,
    href:
      kind === "fails"
        ? href(failing && failing.id !== reference?.id ? failing.id : undefined)
        : undefined,
    each,
  };
}

function RowSummary({
  ix,
  code,
}: {
  readonly ix: ReportIndex;
  readonly code: string;
}): ReactElement {
  const vs = rowVerdicts(ix, code);
  return (
    <span className="flex flex-wrap gap-1">
      {ix.report.scenarios.map((s, i) => {
        const v = vs[i];
        return <VerdictChip key={s.name} kind={verdictKind(v)} text={s.name} />;
      })}
    </span>
  );
}

function Cards({
  ix,
  recommended,
}: {
  readonly ix: ReportIndex;
  readonly recommended: readonly string[];
}): ReactElement {
  const asBuilt = ix.report.identity.as_built;
  const everywhere = holdEverywhere(ix);
  return (
    <div className="grid gap-4 md:grid-cols-3">
      <Card>
        <CardHeader>
          <CardDescription>{en.matrix.asBuilt}</CardDescription>
          <CardTitle className="font-mono">{asBuilt}</CardTitle>
        </CardHeader>
        <CardContent>
          <RowSummary ix={ix} code={asBuilt} />
        </CardContent>
      </Card>
      <Card>
        <CardHeader>
          <CardDescription>{en.matrix.recommended}</CardDescription>
          {recommended.length ? (
            recommended.map((r) => (
              <CardTitle key={r} className="font-mono">
                {r}
              </CardTitle>
            ))
          ) : (
            <CardTitle className="text-base font-normal text-muted-foreground">
              {en.matrix.noRecommendation}
            </CardTitle>
          )}
        </CardHeader>
        {recommended.length ? (
          <CardContent className="space-y-2">
            {recommended.map((r) => (
              <RowSummary key={r} ix={ix} code={r} />
            ))}
          </CardContent>
        ) : null}
      </Card>
      <Card>
        <CardHeader>
          <CardDescription>{en.matrix.holdEverywhere}</CardDescription>
          <CardTitle>
            {en.matrix.holdEverywhereOf(everywhere.length, ix.report.designs.length)}
          </CardTitle>
        </CardHeader>
        <CardContent className="text-sm text-muted-foreground">
          {ix.inPlay.length > 1
            ? en.matrix.conditionalCount(conditionalCount(ix), ix.report.verdicts.length)
            : null}
        </CardContent>
      </Card>
    </div>
  );
}

function Minimal({ ix }: { readonly ix: ReportIndex }): ReactElement {
  return (
    <section aria-labelledby="minimal-title" className="rounded-lg border bg-card p-4 text-sm">
      <h2 id="minimal-title" className="font-semibold">
        {en.matrix.minimal}
      </h2>
      <p className="mb-3 text-muted-foreground">{en.matrix.minimalText}</p>
      <dl className="space-y-2">
        {ix.report.minimal.map((m) => (
          <div key={m.scenario}>
            <dt className="font-medium">{m.scenario}</dt>
            <dd className="font-mono text-xs break-all">
              {m.designs.length ? m.designs.join(", ") : en.matrix.noMinimal}
            </dd>
          </div>
        ))}
      </dl>
    </section>
  );
}

function RowHead({
  row,
  asBuilt,
  recommended,
}: {
  readonly row: Row;
  readonly asBuilt: boolean;
  readonly recommended: boolean;
}): ReactElement {
  return (
    <span className="flex items-center gap-2">
      <span className="font-mono">{row.code}</span>
      <span className="text-xs text-muted-foreground" title={en.matrix.changesTip(row.changes)}>
        <span aria-hidden="true">+{row.changes}</span>
        <span className="sr-only">{en.matrix.changesTip(row.changes)}</span>
      </span>
      {asBuilt ? <Badge variant="secondary">{en.matrix.asBuilt}</Badge> : null}
      {recommended ? <Badge>{en.matrix.recommended}</Badge> : null}
    </span>
  );
}

export function MatrixScreen(): ReactElement {
  const current = useCurrent();
  const [params, setParams] = useSearchParams();
  const search = useRef<HTMLInputElement>(null);
  const filter = ROW_FILTERS.find((f) => f === params.get(FILTER_PARAM)) ?? "all";
  const sortBy = SORTS.find((s) => s === params.get(SORT_PARAM)) ?? "changes";
  const q = params.get(SEARCH_PARAM) ?? "";
  const focusDesign = params.get(FOCUS_PARAM) ?? undefined;
  const { index: ix, dossier, dossierId, reportId } = current;

  const rows = useMemo(() => {
    if (!ix) return [];
    const needle = q.trim().toLowerCase();
    return ix.report.designs.filter(
      (r) => rowPasses(ix, r, filter) && (!needle || r.code.toLowerCase().includes(needle)),
    );
  }, [ix, filter, q]);

  const setParam = (name: string, value: string | undefined): void => {
    const next = new URLSearchParams(params);
    if (value) next.set(name, value);
    else next.delete(name);
    next.delete(FOCUS_PARAM);
    setParams(next, { replace: true });
  };

  if (current.loading) return <Loading />;
  if (current.error)
    return <Failed what={en.matrix.title} error={current.error} retry={current.retry} />;
  if (!ix || !dossier || !dossierId) {
    return <p className="text-muted-foreground">{en.dossiers.noReport}</p>;
  }
  const latest = dossier.latest?.id;
  const recommended = new Set(dossier.recommended);
  const asBuilt = ix.report.identity.as_built;
  const href = (design: string, scenario: string) => (set: string | undefined) =>
    withReport(cexPath(dossierId, design, scenario, set), reportId, latest);

  const drawCell = (
    row: Row,
    s: Scenario,
    focus: Parameters<typeof VerdictCell>[0]["focus"],
  ): ReactElement => {
    const mc = ix.cells.get(cellKey(row.code, s.name));
    const view: CellView = mc
      ? cellView(ix, mc, href(row.code, s.name))
      : { design: row.code, scenario: s.name, kind: "none", tip: en.verdict.noneTip, each: [] };
    return <VerdictCell view={view} focus={focus} />;
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <h1 className="text-2xl font-semibold tracking-tight">{en.matrix.title}</h1>
        <p className="text-sm text-muted-foreground">
          {ix.report.identity.sketch} · {en.dossiers.report} {reportId} ·{" "}
          {en.dossiers.reportOf(ix.report.identity.created_at)}
        </p>
      </div>
      <RestsOn ix={ix} />
      <Cards ix={ix} recommended={dossier.recommended} />
      <div className="grid gap-4 xl:grid-cols-[minmax(0,1fr)_20rem]">
        <section aria-labelledby="table-title" className="min-w-0 space-y-3">
          <h2 id="table-title" className="sr-only">
            {en.matrix.tableLabel}
          </h2>
          <div className="flex flex-wrap items-center gap-3">
            <ToggleGroup
              type="single"
              variant="outline"
              size="sm"
              value={filter}
              onValueChange={(v) => setParam(FILTER_PARAM, v && v !== "all" ? v : undefined)}
              aria-label={en.matrix.filter}
            >
              {ROW_FILTERS.map((f) => (
                <ToggleGroupItem key={f} value={f} className="px-3">
                  {FILTER_LABELS[f]}
                </ToggleGroupItem>
              ))}
            </ToggleGroup>
            <Input
              ref={search}
              type="search"
              value={q}
              onChange={(e) => setParam(SEARCH_PARAM, e.target.value || undefined)}
              placeholder={en.matrix.search}
              aria-label={en.matrix.search}
              className="h-8 w-56"
            />
            <ToggleGroup
              type="single"
              variant="outline"
              size="sm"
              value={sortBy}
              onValueChange={(v) => setParam(SORT_PARAM, v && v !== "changes" ? v : undefined)}
              aria-label={en.matrix.sort}
            >
              {SORTS.map((s) => (
                <ToggleGroupItem key={s} value={s} className="px-3">
                  {SORT_LABELS[s]}
                </ToggleGroupItem>
              ))}
            </ToggleGroup>
            <span className="text-sm text-muted-foreground" aria-live="polite">
              {en.matrix.rows(rows.length, ix.report.designs.length)}
            </span>
          </div>
          <p className="text-xs text-muted-foreground">{en.matrix.keys}</p>
          <Grid
            rows={rows}
            scenarios={ix.report.scenarios}
            sortBy={sortBy}
            label={en.matrix.tableLabel}
            focusDesign={focusDesign}
            rowHead={(row) => (
              <RowHead
                row={row}
                asBuilt={row.code === asBuilt}
                recommended={recommended.has(row.code)}
              />
            )}
            cell={drawCell}
          />
        </section>
        <aside className="space-y-4">
          <Minimal ix={ix} />
          <Legend groups={["verdicts", "hypotheses"]} />
        </aside>
      </div>
    </div>
  );
}
