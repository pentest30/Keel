// Screen 3, the hypotheses: a card per hypothesis (its statement, what the sources say of
// it, its citations and implications), the sets of values the run explored and the combined
// matrix, the matrix of the one chosen with the cells that differ from the reference
// outlined, and whether each recommended design depends on the values.
import { type ReactElement, useMemo } from "react";
import { Link, useSearchParams } from "react-router";
import { useCurrent, withReport } from "@/app/current";
import { FOCUS_PARAM, SET_PARAM, cexPath, dossierBase } from "@/app/nav";
import { Legend } from "@/components/legend";
import {
  HYPOTHESIS_SYMBOLS,
  HypothesisIcon,
  SUPPORT_STATE,
  VERDICT_SYMBOLS,
  VerdictChip,
  verdictTip,
} from "@/components/symbols";
import { Badge } from "@/components/ui/badge";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Switch } from "@/components/ui/switch";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import type { DossierDetail } from "@/lib/api";
import { en } from "@/messages/en";
import {
  COMBINED,
  type Dependent,
  type Shown,
  changedDesigns,
  changesFrom,
  dependenceOf,
  shownMatrices,
  verdictsOf,
} from "@/report/compare";
import { type ReportIndex, type VerdictKind, cellKey, verdictKind } from "@/report/model";
import type { HypothesisEntry, Row, Scenario, SupportKind } from "@/report/types.gen";
import { CitationView } from "../cex/excerpt";
import { Grid, type CellFocus } from "../matrix/grid";
import { RowHead } from "../matrix/matrix-screen";
import { type CellView, type SetCell, VerdictCell, setCellTip } from "../matrix/verdict-cell";
import { usageLabel } from "../matrix/rests-on";
import { Failed, Loading } from "../status";

const ONLY_CHANGED_PARAM = "changed";
const ON = "1";

const SUPPORT_TEXT: Readonly<Record<SupportKind, string>> = {
  supported: en.hypotheses.supported,
  contradicted: en.hypotheses.contradicted,
  unsourced: en.hypotheses.unsourced,
};

function HypothesisCard({
  h,
  ix,
  dossierId,
  reportId,
}: {
  readonly h: HypothesisEntry;
  readonly ix: ReportIndex;
  readonly dossierId: string;
  readonly reportId: string;
}): ReactElement {
  const cites = h.citations.flatMap((id) => ix.report.citations.filter((c) => c.id === id));
  const symbol = SUPPORT_STATE[h.support];
  return (
    <Card data-hypothesis={h.key} className="min-w-0">
      <CardHeader>
        <CardTitle className="flex items-center gap-2">
          <HypothesisIcon use={symbol} />
          <span className="font-mono text-base break-all">{h.key}</span>
        </CardTitle>
        <CardDescription>
          {HYPOTHESIS_SYMBOLS[symbol].char} {SUPPORT_TEXT[h.support]} · {en.hypotheses.used}:{" "}
          {usageLabel(h)}
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-3 text-sm">
        <p>{h.statement}</p>
        {h.implies.length ? (
          <p className="text-muted-foreground">
            {en.hypotheses.implies}:{" "}
            <span className="font-mono text-foreground">{h.implies.join(", ")}</span>
          </p>
        ) : null}
        <div className="space-y-2">
          <h3 className="text-xs font-semibold tracking-wide text-muted-foreground uppercase">
            {en.hypotheses.citations}
          </h3>
          {cites.length ? (
            cites.map((c) => (
              <CitationView key={c.id} c={c} dossierId={dossierId} reportId={reportId} />
            ))
          ) : (
            <p className="text-muted-foreground">{en.hypotheses.noCitation}</p>
          )}
        </div>
      </CardContent>
    </Card>
  );
}

interface Compared {
  readonly ix: ReportIndex;
  readonly shown: Shown;
  readonly base: Shown;
  readonly baseKinds: ReadonlyMap<string, VerdictKind>;
  readonly href: (design: string, scenario: string, set: string) => string;
}

function setTip(one: SetCell | undefined): string {
  return one ? setCellTip(one.cell) : en.verdict.noneTip;
}

/** The cell of the matrix shown, and how it differs from the base's. */
function cellFor(c: Compared, design: string, scenario: string): CellView {
  const { ix, shown, base } = c;
  const k = cellKey(design, scenario);
  const setCell = (setId: string): SetCell[] => {
    const set = ix.setsById.get(setId);
    const cell = ix.setCells.get(setId)?.get(k);
    if (!set || !cell) return [];
    const href = cell.verdict === "FAILS" ? c.href(design, scenario, setId) : undefined;
    return [{ set, cell, href }];
  };
  const combined = shown.id === COMBINED;
  const each = combined ? ix.report.sets.flatMap((s) => setCell(s.id)) : setCell(shown.id);
  const verdict = combined ? ix.combined.get(k)?.verdict : each[0]?.cell.verdict;
  const kind = verdictKind(verdict);
  const failing =
    each.find((e) => e.set.id === base.id && e.href) ?? each.find((e) => e.href !== undefined);
  const tip = combined
    ? verdictTip(kind, {
        restsOn: ix.combined.get(k)?.rests_on,
        states: each[0]?.cell.states,
        steps: failing?.cell.steps,
        cycle: failing?.cell.cycle,
      })
    : setTip(each[0]);
  const from = c.baseKinds.get(k) ?? "none";
  const change =
    shown.id !== base.id && from !== kind
      ? {
          tip: en.hypotheses.change(
            VERDICT_SYMBOLS[from].char,
            VERDICT_SYMBOLS[kind].char,
            base.label,
          ),
          label: en.hypotheses.changeLabel(
            VERDICT_SYMBOLS[from].label,
            VERDICT_SYMBOLS[kind].label,
            base.label,
          ),
        }
      : undefined;
  return {
    design,
    scenario,
    kind,
    tip,
    href: kind === "fails" ? failing?.href : undefined,
    each,
    change,
  };
}

function DependentCell({
  ix,
  cell,
}: {
  readonly ix: ReportIndex;
  readonly cell: Dependent;
}): ReactElement {
  const kind = verdictKind(cell.verdict);
  const each = cell.each
    .map((e) => {
      const symbol = VERDICT_SYMBOLS[verdictKind(e.verdict)];
      return en.hypotheses.under(
        `${symbol.char} ${symbol.label}`,
        ix.setsById.get(e.set)?.label ?? e.set,
      );
    })
    .join(", ");
  return (
    <li className="space-y-0.5">
      <p className="flex flex-wrap items-center gap-2">
        <span className="font-mono text-xs">{cell.scenario}</span>
        <VerdictChip kind={kind} />
        {cell.restsOn.length ? (
          <span className="text-xs text-muted-foreground">
            {en.hypotheses.restsOn(cell.restsOn.join(", "))}
          </span>
        ) : null}
      </p>
      <p className="text-xs text-muted-foreground">{each}</p>
    </li>
  );
}

function Recommendations({
  ix,
  dossier,
}: {
  readonly ix: ReportIndex;
  readonly dossier: DossierDetail;
}): ReactElement {
  return (
    <section aria-labelledby="recommendations" className="space-y-2 rounded-lg border bg-card p-4">
      <h2 id="recommendations" className="text-base font-semibold">
        {en.hypotheses.recommendations}
      </h2>
      {dossier.recommended.length ? (
        <ul className="space-y-3 text-sm">
          {dossier.recommended.map((d) => {
            const cells = dependenceOf(ix, d);
            return (
              <li key={d} data-recommended={d} data-dependent={cells.length} className="space-y-1">
                <p className="flex items-center gap-2">
                  <span className="font-mono">{d}</span>
                  <Badge>{en.matrix.recommended}</Badge>
                </p>
                <p className="text-muted-foreground">
                  {cells.length ? en.hypotheses.dependsYes(cells.length) : en.hypotheses.dependsNo}
                </p>
                {cells.length ? (
                  <ul className="space-y-1.5">
                    {cells.map((c) => (
                      <DependentCell key={c.scenario} ix={ix} cell={c} />
                    ))}
                  </ul>
                ) : null}
              </li>
            );
          })}
        </ul>
      ) : (
        <p className="text-sm text-muted-foreground">{en.hypotheses.noRecommendation}</p>
      )}
    </section>
  );
}

function valuesText(ix: ReportIndex, shown: Shown): string | undefined {
  const set = ix.setsById.get(shown.id);
  if (!set) return undefined;
  return Object.entries(set.values)
    .filter((e): e is [string, boolean] => e[1] !== undefined)
    .map(([key, on]) => en.hypotheses.valueOf(key, on))
    .join(", ");
}

function Compare({
  ix,
  dossier,
  reportId,
}: {
  readonly ix: ReportIndex;
  readonly dossier: DossierDetail;
  readonly reportId: string;
}): ReactElement {
  const [params, setParams] = useSearchParams();
  const matrices = useMemo(() => shownMatrices(ix, en.hypotheses.combined), [ix]);
  const baseId = ix.reference?.id ?? matrices[0]?.id ?? COMBINED;
  const base = matrices.find((m) => m.id === baseId) ?? matrices[0];
  const asked = params.get(SET_PARAM);
  const shown =
    matrices.find((m) => m.id === asked) ?? matrices.find((m) => m.id !== baseId) ?? base;
  const onlyChanged = params.get(ONLY_CHANGED_PARAM) === ON;
  const focusDesign = params.get(FOCUS_PARAM) ?? undefined;
  const changes = useMemo(
    () => (shown && base ? changesFrom(ix, base.id, shown.id) : []),
    [ix, base, shown],
  );
  const baseKinds = useMemo(
    () => new Map([...verdictsOf(ix, baseId)].map(([k, v]) => [k, verdictKind(v)])),
    [ix, baseId],
  );
  if (!shown || !base) return <p className="text-muted-foreground">{en.matrix.reportNoMatrix}</p>;
  const designs = changedDesigns(ix, changes);
  const touched = new Set(designs);
  const rows = onlyChanged
    ? ix.report.designs.filter((d) => touched.has(d.code))
    : ix.report.designs;
  const latest = dossier.latest?.id;
  const recommended = new Set(dossier.recommended);
  const compared: Compared = {
    ix,
    shown,
    base,
    baseKinds,
    href: (design, scenario, set) =>
      withReport(cexPath(dossier.id, design, scenario, set), reportId, latest),
  };
  const setParam = (name: string, value: string | undefined): void => {
    const next = new URLSearchParams(params);
    if (value) next.set(name, value);
    else next.delete(name);
    next.delete(FOCUS_PARAM);
    setParams(next, { replace: true });
  };
  const focusOn = (design: string): string => {
    const next = new URLSearchParams(params);
    next.set(FOCUS_PARAM, design);
    return `?${next.toString()}`;
  };
  const values = valuesText(ix, shown);

  return (
    <section aria-labelledby="compare-title" className="space-y-3">
      <h2 id="compare-title" className="text-lg font-semibold">
        {en.hypotheses.sets}
      </h2>
      <p id="sets-help" className="text-sm text-muted-foreground">
        {en.hypotheses.setsHelp}
      </p>
      <ToggleGroup
        type="single"
        variant="outline"
        value={shown.id}
        onValueChange={(v) => {
          if (v) setParam(SET_PARAM, v);
        }}
        aria-labelledby="compare-title"
        aria-describedby="sets-help"
        className="flex-wrap"
      >
        {matrices.map((m) => (
          <ToggleGroupItem key={m.id} value={m.id} className="h-auto gap-1.5 px-3 py-1.5">
            <span className="font-mono text-xs">{m.label}</span>
            <span className="text-xs text-muted-foreground">({en.hypotheses.roles[m.role]})</span>
          </ToggleGroupItem>
        ))}
      </ToggleGroup>
      {values ? (
        <p className="text-sm">
          <span className="text-muted-foreground">{en.hypotheses.values}:</span> {values}
        </p>
      ) : null}
      {ix.report.reference === null ? (
        <p className="text-sm text-muted-foreground">{en.hypotheses.noReference(base.label)}</p>
      ) : null}
      <div className="space-y-2 rounded-lg border bg-card p-3 text-sm" aria-live="polite">
        {shown.id === base.id ? (
          <p>{en.hypotheses.isBase}</p>
        ) : (
          <>
            <p>
              <span className="font-medium" data-changes={changes.length}>
                {changes.length
                  ? en.hypotheses.changes(changes.length, designs.length)
                  : en.hypotheses.noChange}
              </span>{" "}
              <span className="text-muted-foreground">
                ({en.hypotheses.comparedWith(base.label)})
              </span>
            </p>
            {designs.length ? (
              <div>
                <h3 className="sr-only">{en.hypotheses.changedDesigns}</h3>
                <ul className="flex flex-wrap gap-1.5" aria-label={en.hypotheses.changedDesigns}>
                  {designs.map((d) => (
                    <li key={d}>
                      <Link
                        to={focusOn(d)}
                        replace
                        className="rounded-md border px-1.5 py-0.5 font-mono text-xs hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
                      >
                        {d}
                      </Link>
                    </li>
                  ))}
                </ul>
              </div>
            ) : null}
          </>
        )}
      </div>
      <div className="flex items-center gap-2">
        <Switch
          id="only-changed"
          checked={onlyChanged}
          onCheckedChange={(on) => setParam(ONLY_CHANGED_PARAM, on ? ON : undefined)}
        />
        <label htmlFor="only-changed" className="text-sm font-medium">
          {en.hypotheses.onlyChanged}
        </label>
      </div>
      <p className="text-xs text-muted-foreground">{en.matrix.keys}</p>
      <Grid
        rows={rows}
        scenarios={ix.report.scenarios}
        sortBy="changes"
        label={en.hypotheses.matrix(shown.label)}
        focusDesign={focusDesign}
        rowHead={(row: Row) => (
          <RowHead
            row={row}
            asBuilt={row.code === ix.report.identity.as_built}
            recommended={recommended.has(row.code)}
          />
        )}
        cell={(row: Row, s: Scenario, focus: CellFocus) => (
          <VerdictCell view={cellFor(compared, row.code, s.name)} focus={focus} />
        )}
      />
    </section>
  );
}

export function HypothesesScreen(): ReactElement {
  const current = useCurrent();
  const { index: ix, dossier, dossierId, reportId } = current;
  if (current.loading) return <Loading />;
  if (current.error)
    return <Failed what={en.hypotheses.title} error={current.error} retry={current.retry} />;
  if (!ix || !dossier || !dossierId || !reportId) {
    return <p className="text-muted-foreground">{en.dossiers.noReport}</p>;
  }
  return (
    <div className="space-y-6">
      <div className="space-y-1">
        <h1 className="text-2xl font-semibold tracking-tight">{en.hypotheses.title}</h1>
        <p className="text-muted-foreground">{en.hypotheses.intro}</p>
      </div>
      <div className="grid gap-4 lg:grid-cols-2">
        {ix.report.hypotheses.map((h) => (
          <HypothesisCard key={h.key} h={h} ix={ix} dossierId={dossierId} reportId={reportId} />
        ))}
      </div>
      <div className="grid gap-4 xl:grid-cols-[minmax(0,1fr)_20rem]">
        <div className="min-w-0">
          <Compare ix={ix} dossier={dossier} reportId={reportId} />
        </div>
        <aside className="space-y-4">
          <Recommendations ix={ix} dossier={dossier} />
          <Legend groups={["verdicts", "hypotheses"]} />
          <p className="text-xs text-muted-foreground">
            <Link className="underline underline-offset-4" to={`${dossierBase(dossierId)}/matrix`}>
              {en.matrix.title}
            </Link>
          </p>
        </aside>
      </div>
    </div>
  );
}
