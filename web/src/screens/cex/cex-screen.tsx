// Screen 2, a counterexample in sequence: the header (the property and its false ending,
// the verdict, the design, the scenario, the bounds), the sequence diagram, the panel of
// the chosen step (side by side on a wide screen, in a sheet on a narrow one), the final
// state against the one expected, and the kinds of step with no source.
import { ArrowLeft, Copy, Download } from "lucide-react";
import { type ReactElement, useMemo, useRef, useState } from "react";
import { Link, useNavigate, useParams, useSearchParams } from "react-router";
import { useCurrent, withReport } from "@/app/current";
import { SET_PARAM, STEP_PARAM, matrixPath } from "@/app/nav";
import { Legend } from "@/components/legend";
import { VerdictChip, verdictTip } from "@/components/symbols";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "@/components/ui/resizable";
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from "@/components/ui/sheet";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { WIDE_QUERY, useMediaQuery } from "@/hooks/use-media-query";
import { type DossierDetail, useAnnotations } from "@/lib/api";
import { en } from "@/messages/en";
import {
  type MatrixCell,
  type ReportIndex,
  cellKey,
  counterexampleOf,
  failingSet,
  verdictKind,
} from "@/report/model";
import { type Sequence, finalCheck, sequence } from "@/report/sequence";
import type { ReportCounterexample } from "@/report/types.gen";
import { Failed, Loading } from "../status";
import { toMarkdown } from "./markdown";
import { SequenceDiagram } from "./sequence-diagram";
import { StepPanel } from "./step-panel";

/** How long "Copied" stays on the button. */
const COPIED_MS = 2000;
const JSON_INDENT = 2;

function fieldsText(fields: readonly { readonly name: string; readonly value?: string }[]): string {
  return fields.map((f) => `${f.name} ${f.value ?? "?"}`).join(", ");
}

/** The property's false ending, from the final state and the one the report expects. */
function endingOf(seq: Sequence): string | undefined {
  const wrong = finalCheck(seq).filter((f) => !f.ok);
  if (!wrong.length) return undefined;
  const actual = wrong.map((f) => ({ name: f.name, value: f.value }));
  const expected = wrong.map((f) => ({ name: f.name, value: f.expected }));
  const ends = seq.cycle.length ? en.cex.repeatsWith : en.cex.endsWith;
  return `${ends(fieldsText(actual))}, ${en.cex.expects(fieldsText(expected))}.`;
}

function download(name: string, text: string): void {
  const url = URL.createObjectURL(new Blob([text], { type: "application/json" }));
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  a.click();
  window.setTimeout(() => URL.revokeObjectURL(url));
}

// A run of characters a file name should not hold: "a+b/c d" becomes "a+b-c-d"; letters,
// digits, ".", "+", "_" and "-" stay.
// https://regex101.com/?flavor=javascript&regex=%5B%5E%5Cw.%2B-%5D%2B&flags=g&testString=a%2Bb%2Fc%20d
const UNSAFE_NAME = /[^\w.+-]+/g;

function FinalState({ seq }: { readonly seq: Sequence }): ReactElement | null {
  const final = finalCheck(seq);
  if (!final.length) return null;
  return (
    <section aria-labelledby="final-title" className="space-y-1.5">
      <h2 id="final-title" className="text-base font-semibold">
        {en.cex.final}
      </h2>
      <table className="text-sm">
        <thead>
          <tr className="border-b text-left text-xs text-muted-foreground">
            <th scope="col" className="py-1 pr-4 font-medium">
              {en.cex.finalField}
            </th>
            <th scope="col" className="py-1 pr-4 font-medium">
              {en.cex.finalValue}
            </th>
            <th scope="col" className="py-1 font-medium">
              {en.cex.finalExpected}
            </th>
          </tr>
        </thead>
        <tbody>
          {final.map((f) => (
            <tr key={f.name} data-ok={f.ok} className="border-b">
              <th scope="row" className="py-1 pr-4 text-left font-normal">
                {f.name}
              </th>
              <td className="py-1 pr-4 font-mono text-xs">
                {f.ok ? (
                  f.value
                ) : (
                  <mark className="rounded-sm bg-mark px-1 text-mark-foreground">
                    {f.value ?? "?"}
                  </mark>
                )}
                <span className="sr-only"> ({f.ok ? en.cex.finalOk : en.cex.finalWrong})</span>
              </td>
              <td className="py-1 font-mono text-xs">{f.expected}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </section>
  );
}

function Unsourced({
  seq,
  ix,
}: {
  readonly seq: Sequence;
  readonly ix: ReportIndex;
}): ReactElement | null {
  const kinds = seq.cx.export.unsourced;
  if (!kinds.length) return null;
  const text = new Map(ix.report.step_kinds.map((k) => [k.key, k.text]));
  return (
    <section aria-labelledby="unsourced-title" className="space-y-1.5">
      <h2 id="unsourced-title" className="text-base font-semibold">
        {en.cex.unsourced}
      </h2>
      <p className="text-xs text-muted-foreground">{en.cex.unsourcedText}</p>
      <ul className="space-y-1 text-sm">
        {kinds.map((k) => (
          <li key={k}>
            <code className="rounded bg-muted px-1 font-mono text-xs">{k}</code>
            {text.get(k) ? <span className="text-muted-foreground"> {text.get(k)}</span> : null}
          </li>
        ))}
      </ul>
    </section>
  );
}

interface ViewProps {
  readonly ix: ReportIndex;
  readonly dossier: DossierDetail;
  readonly reportId: string;
  readonly cell: MatrixCell;
  readonly cx: ReportCounterexample;
  readonly setId: string;
}

function CexView({ ix, dossier, reportId, cell, cx, setId }: ViewProps): ReactElement {
  const [params, setParams] = useSearchParams();
  const navigate = useNavigate();
  const wide = useMediaQuery(WIDE_QUERY);
  const annotations = useAnnotations(dossier.id, dossier.annotations);
  const seq = useMemo(
    () => sequence(ix, cx, annotations.data?.annotations ?? []),
    [ix, cx, annotations.data],
  );
  const [cycleOpen, setCycleOpen] = useState(true);
  const [sheetOpen, setSheetOpen] = useState(false);
  const [copied, setCopied] = useState<"no" | "yes" | "failed">("no");
  const heading = useRef<HTMLHeadingElement>(null);

  const total = seq.steps.length;
  const asked = Number(params.get(STEP_PARAM) ?? "1");
  const n = Number.isInteger(asked) ? Math.min(Math.max(asked, 1), total) : 1;
  const s = seq.steps[n - 1];
  const set = ix.setsById.get(setId);
  const scenario = ix.report.scenarios.find((x) => x.name === cell.scenario);
  const property = ix.report.properties.find((p) => p.name === cx.export.property);
  const states = ix.setCells.get(setId)?.get(cellKey(cell.design, cell.scenario))?.states;
  const failing = cell.each.filter((e) => e.cell.verdict === "FAILS");
  const latest = dossier.latest?.id;
  const title = en.cex.titleTo(cx.export.property);
  const tip = verdictTip("fails", { steps: seq.prefix.length, cycle: seq.cycle.length });
  const ending = endingOf(seq);

  const setParam = (name: string, value: string): void => {
    const next = new URLSearchParams(params);
    next.set(name, value);
    setParams(next, { replace: true });
  };
  const select = (to: number): void => setParam(STEP_PARAM, String(to));
  const activate = (to: number): void => {
    select(to);
    if (wide) heading.current?.focus();
    else setSheetOpen(true);
  };
  const toMatrix = withReport(matrixPath(dossier.id, cell.design, cell.scenario), reportId, latest);
  const onSet = (id: string): void => {
    if (!id) return;
    const next = new URLSearchParams(params);
    next.set(SET_PARAM, id);
    next.delete(STEP_PARAM);
    setParams(next, { replace: true });
  };
  const copy = async (): Promise<void> => {
    const text = toMarkdown(seq, {
      title: `${title}: ${cell.design} · ${cell.scenario}`,
      statement: property?.statement,
      tip,
      setLabel: set?.label ?? setId,
      states,
      kindText: (k) => ix.report.step_kinds.find((x) => x.key === k)?.text,
    });
    try {
      await navigator.clipboard.writeText(text);
      setCopied("yes");
    } catch {
      setCopied("failed");
    }
    window.setTimeout(() => setCopied("no"), COPIED_MS);
  };
  const exportName = `${cell.design}.${cell.scenario}.${setId}.json`.replace(UNSAFE_NAME, "-");
  const copyLabel = { no: en.cex.copy, yes: en.cex.copied, failed: en.cex.copyFailed }[copied];

  const diagram = (
    <div className="space-y-6">
      <SequenceDiagram
        seq={seq}
        selected={n}
        onSelect={select}
        onActivate={activate}
        onEscape={() => void navigate(toMatrix)}
        cycleOpen={cycleOpen}
        onCycleOpenChange={setCycleOpen}
      />
      <FinalState seq={seq} />
      <Unsourced seq={seq} ix={ix} />
      <Legend groups={["steps"]} />
    </div>
  );
  const panel = s ? (
    <StepPanel
      s={s}
      total={total}
      dossierId={dossier.id}
      reportId={reportId}
      onMove={select}
      headingRef={heading}
      titled={wide}
    />
  ) : null;

  return (
    <div className="space-y-4">
      <header className="space-y-3">
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div className="min-w-0 space-y-1">
            <h1 className="text-2xl font-semibold tracking-tight">
              {title}
              <span className="sr-only">
                : {cell.design} · {cell.scenario}
              </span>
            </h1>
            {property ? <p className="text-muted-foreground">{property.statement}</p> : null}
            {ending ? <p className="font-medium">{ending}</p> : null}
          </div>
          <div className="flex flex-wrap gap-2">
            <Button asChild variant="outline" size="sm">
              <Link to={toMatrix}>
                <ArrowLeft aria-hidden="true" />
                {en.cex.back}
              </Link>
            </Button>
            <Button variant="outline" size="sm" onClick={() => void copy()} aria-live="polite">
              <Copy aria-hidden="true" />
              {copyLabel}
            </Button>
            <Button
              variant="outline"
              size="sm"
              onClick={() => download(exportName, JSON.stringify(cx.export, null, JSON_INDENT))}
            >
              <Download aria-hidden="true" />
              {en.cex.download}
            </Button>
          </div>
        </div>
        <dl className="flex flex-wrap items-start gap-x-6 gap-y-2 text-sm">
          <div>
            <dt className="sr-only">{en.matrix.title}</dt>
            <dd>
              <VerdictChip kind="fails" text={tip} />
            </dd>
          </div>
          <div>
            <dt className="text-xs text-muted-foreground">{en.cex.design}</dt>
            <dd className="flex items-center gap-1.5 font-mono">
              {cell.design}
              {cell.design === ix.report.identity.as_built ? (
                <Badge variant="secondary">{en.matrix.asBuilt}</Badge>
              ) : null}
            </dd>
          </div>
          <div>
            <dt className="text-xs text-muted-foreground">{en.cex.scenario}</dt>
            <dd>
              {cell.scenario}{" "}
              <span className="text-muted-foreground">
                ({en.cex.faults}: {scenario?.faults.join(", ") || en.cex.noFault})
              </span>
            </dd>
          </div>
          {states === undefined ? null : (
            <div>
              <dt className="text-xs text-muted-foreground">{en.cex.states}</dt>
              <dd className="tabular-nums">{states.toLocaleString("en")}</dd>
            </div>
          )}
          <div>
            <dt className="text-xs text-muted-foreground">{en.cex.steps}</dt>
            <dd className="tabular-nums">
              {seq.prefix.length}
              {seq.cycle.length ? `, ${en.verdict.cycle(seq.cycle.length)}` : ""}
            </dd>
          </div>
          <div>
            <dt className="text-xs text-muted-foreground">{en.cex.values}</dt>
            <dd>
              {set?.label ?? setId}{" "}
              <span className="text-muted-foreground">
                ({en.cex.assumed}: {cx.export.assumed.join(", ") || en.cex.none}; {en.cex.withdrawn}
                : {cx.export.withdrawn.join(", ") || en.cex.none})
              </span>
            </dd>
          </div>
          <div>
            <dt className="text-xs text-muted-foreground">{en.cex.bounds}</dt>
            <dd className="flex flex-wrap gap-1">
              {ix.report.identity.bounds.map((b) => (
                <Badge key={b.name} variant="outline" title={b.text}>
                  {b.name} {b.value}
                </Badge>
              ))}
            </dd>
          </div>
        </dl>
        {cell.verdict === "CONDITIONAL" ? (
          <p className="text-sm">{en.cex.dependsOn(cell.restsOn.join(" and "))}</p>
        ) : null}
        {failing.length > 1 ? (
          <div className="space-y-1">
            <p id="cex-sets" className="text-xs text-muted-foreground">
              {en.cex.sets}: {en.cex.setsHelp}
            </p>
            <ToggleGroup
              type="single"
              variant="outline"
              value={setId}
              onValueChange={onSet}
              aria-labelledby="cex-sets"
            >
              {failing.map((e) => (
                <ToggleGroupItem key={e.set.id} value={e.set.id} className="px-3">
                  {en.cex.openUnder(e.set.label, e.cell.steps ?? 0, e.cell.cycle)}
                </ToggleGroupItem>
              ))}
            </ToggleGroup>
          </div>
        ) : null}
      </header>
      {wide ? (
        <ResizablePanelGroup
          orientation="horizontal"
          className="h-[calc(100vh-18rem)] min-h-[32rem] rounded-lg border"
        >
          <ResizablePanel defaultSize="62%" minSize="35%">
            <div className="h-full w-full min-w-0 overflow-auto p-4">{diagram}</div>
          </ResizablePanel>
          <ResizableHandle withHandle aria-label={en.cex.resize} />
          <ResizablePanel defaultSize="38%" minSize="25%">
            <div className="h-full w-full min-w-0 overflow-auto p-4">{panel}</div>
          </ResizablePanel>
        </ResizablePanelGroup>
      ) : (
        <>
          {diagram}
          <Sheet open={sheetOpen} onOpenChange={setSheetOpen}>
            <SheetContent side="right" className="w-full overflow-y-auto sm:max-w-lg">
              <SheetHeader>
                <SheetTitle>{en.cex.stepOf(n, total)}</SheetTitle>
                <SheetDescription>{s?.step.text}</SheetDescription>
              </SheetHeader>
              <div className="px-4 pb-4">{panel}</div>
            </SheetContent>
          </Sheet>
        </>
      )}
    </div>
  );
}

export function CexScreen(): ReactElement {
  const current = useCurrent();
  const { design = "", scenario = "" } = useParams();
  const [params] = useSearchParams();
  const { index: ix, dossier, reportId } = current;
  if (current.loading) return <Loading />;
  if (current.error)
    return <Failed what={en.cex.title} error={current.error} retry={current.retry} />;
  if (!ix || !dossier || !reportId) {
    return <p className="text-muted-foreground">{en.dossiers.noReport}</p>;
  }
  const cell = ix.cells.get(cellKey(design, scenario));
  if (!cell) return <p className="text-muted-foreground">{en.cex.noCell}</p>;
  const setId = params.get(SET_PARAM) ?? failingSet(cell, ix.reference)?.id;
  const cx = setId ? counterexampleOf(ix, design, scenario, setId) : undefined;
  if (!cx || !setId) {
    return (
      <div className="space-y-2">
        <p className="text-muted-foreground">{en.cex.noCounterexample}</p>
        <VerdictChip kind={verdictKind(cell.verdict)} text={`${design} · ${scenario}`} />
      </div>
    );
  }
  return (
    <CexView
      key={`${design} ${scenario} ${setId}`}
      ix={ix}
      dossier={dossier}
      reportId={reportId}
      cell={cell}
      cx={cx}
      setId={setId}
    />
  );
}
