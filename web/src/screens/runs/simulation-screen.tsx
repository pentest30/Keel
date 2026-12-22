// The simulation of a run's verified designs, and how they compare. Every number, frontier and
// ranking is the engine's; the screen picks out the best observed mean of each objective.
import { type ReactElement, useMemo } from "react";
import { useParams } from "react-router";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { simulationText as text } from "@/messages/simulation";
import { useMeta, useRun } from "@/runs/api";
import { type NamedDesign, namedDesigns } from "@/runs/designs";
import { comparable, formatNumber, formatStat } from "@/runs/figures";
import type { Comparison, Meta, Objective } from "@/runs/types";
import { Failed, Loading } from "../status";
import { NoResults } from "./no-results";
import { ParetoSection } from "./pareto-section";
import { PrioritiesSection } from "./priorities-section";
import { Section } from "./section";
import { FrontierBadge } from "./frontier-badge";
import { SeriesSection, windowsOf } from "./series-section";

function WorkloadSection({ w }: { readonly w: Comparison["request"]["workload"] }): ReactElement {
  const outages = windowsOf(w).map((o) =>
    text.window(o.label, formatNumber(o.from), formatNumber(o.to)),
  );
  const facts = [
    text.arrivals(w.arrival.kind, formatNumber(w.arrival.rate_per_s)),
    text.duration(formatNumber(w.duration_s), formatNumber(w.warmup_s), formatNumber(w.drain_s)),
    text.aggregates(w.aggregates ?? 1),
    text.repetitions(w.repetitions, w.seed),
    ...(outages.length ? outages : [text.noOutage]),
  ];
  return (
    <Section title={text.workload} intro={w.name}>
      <ul className="list-disc space-y-0.5 pl-5 text-sm">
        {facts.map((f) => (
          <li key={f}>{f}</li>
        ))}
      </ul>
    </Section>
  );
}

/** The best observed mean of an objective: none when no design has one. */
function bestOf(designs: readonly NamedDesign[], o: Objective): number | null {
  const means = designs.flatMap(({ design }) => {
    const mean = comparable(design.simulation.summary[o.metric]);
    return mean === null ? [] : [mean];
  });
  if (!means.length) return null;
  return o.direction === "maximize" ? Math.max(...means) : Math.min(...means);
}

function MetricsSection({
  c,
  designs,
  meta,
}: {
  readonly c: Comparison;
  readonly designs: readonly NamedDesign[];
  readonly meta: Meta;
}): ReactElement {
  const { objectives, not_applicable, frontier } = c.pareto;
  const units = new Map(meta.metrics.map((m) => [m.key, m.unit]));
  const columns = objectives.map((o) => ({
    ...o,
    unit: units.get(o.metric) ?? "",
    best: bestOf(designs, o),
  }));
  return (
    <Section title={text.metrics} intro={text.metricsText}>
      <Table aria-label={text.metrics}>
        <TableHeader>
          <TableRow>
            <TableHead>{text.design}</TableHead>
            <TableHead>{text.pareto}</TableHead>
            {columns.map((o) => (
              <TableHead key={o.metric} className="text-right">
                <span className="block">{text.metric(o.metric)}</span>
                <span className="block text-xs font-normal text-muted-foreground">
                  {o.unit}, {text.direction[o.direction]}
                </span>
              </TableHead>
            ))}
          </TableRow>
        </TableHeader>
        <TableBody>
          {designs.map(({ design, name }) => (
            <TableRow key={design.id} data-design={design.id}>
              <TableHead scope="row" className="h-auto py-2 font-normal whitespace-normal">
                <span className="block font-medium">{name}</span>
                <span className="block font-mono text-xs text-muted-foreground">{design.id}</span>
                <span className="block text-xs text-muted-foreground">{design.role}</span>
              </TableHead>
              <TableCell>
                <FrontierBadge frontier={frontier.includes(design.id)} />
              </TableCell>
              {columns.map((o) => {
                const stat = design.simulation.summary[o.metric];
                const value = formatStat(stat, o.unit);
                const best = o.best !== null && comparable(stat) === o.best;
                return (
                  <TableCell key={o.metric} className="text-right tabular-nums">
                    {best ? (
                      <strong>
                        {value}
                        <span className="sr-only"> ({text.best})</span>
                      </strong>
                    ) : (
                      value
                    )}
                  </TableCell>
                );
              })}
            </TableRow>
          ))}
        </TableBody>
      </Table>
      {not_applicable.length ? (
        <div className="text-sm">
          <p>{text.notApplicable}</p>
          <ul className="list-disc pl-5">
            {not_applicable.map(([metric, reason]) => (
              <li key={metric}>{text.because(text.metric(metric), reason)}</li>
            ))}
          </ul>
        </div>
      ) : null}
    </Section>
  );
}

const ANALYTIC_HEADS = [
  text.expectedBacklog,
  text.simulatedPeak,
  text.expectedClearance,
  text.simulatedRecovery,
] as const;

function AnalyticSection({
  designs,
}: {
  readonly designs: readonly NamedDesign[];
}): ReactElement | null {
  const checks = designs.flatMap(({ design, name }) => {
    const { analytic } = design.simulation;
    return analytic ? [{ id: design.id, name, a: analytic }] : [];
  });
  const [first] = checks;
  if (!first) return null;
  const seconds = (value: number | null, none: string): string =>
    value === null ? none : text.seconds(formatNumber(value));
  return (
    <Section title={text.analytic} intro={text.analyticText}>
      <Table aria-label={text.analytic}>
        <TableHeader>
          <TableRow>
            <TableHead>{text.design}</TableHead>
            <TableHead>{text.resource}</TableHead>
            {ANALYTIC_HEADS.map((head) => (
              <TableHead key={head} className="text-right">
                {head}
              </TableHead>
            ))}
          </TableRow>
        </TableHeader>
        <TableBody>
          {checks.map(({ id, name, a }) => (
            <TableRow key={id}>
              <TableHead scope="row" className="font-normal whitespace-normal">
                {name}
              </TableHead>
              <TableCell>{a.resource}</TableCell>
              {[
                formatNumber(a.expected_backlog),
                formatNumber(a.simulated_backlog),
                seconds(a.expected_clearance_s, text.never),
                seconds(a.simulated_recovery_s, text.notRecovered),
              ].map((value, i) => (
                <TableCell key={ANALYTIC_HEADS[i]} className="text-right tabular-nums">
                  {value}
                </TableCell>
              ))}
            </TableRow>
          ))}
        </TableBody>
      </Table>
      <p className="text-sm text-muted-foreground">{text.assumptions(first.a.assumptions)}</p>
    </Section>
  );
}

function Results({ c }: { readonly c: Comparison }): ReactElement {
  const meta = useMeta();
  const designs = useMemo(() => namedDesigns(c.designs), [c.designs]);
  if (meta.isPending) return <Loading />;
  if (!meta.data) {
    return <Failed what={text.units} error={meta.error} retry={() => void meta.refetch()} />;
  }
  return (
    <>
      <WorkloadSection w={c.request.workload} />
      <MetricsSection c={c} designs={designs} meta={meta.data} />
      <SeriesSection designs={designs} workload={c.request.workload} />
      <AnalyticSection designs={designs} />
      <ParetoSection pareto={c.pareto} designs={designs} />
      <PrioritiesSection c={c} designs={designs} />
      {c.skipped.length ? (
        <Section title={text.skipped}>
          <ul className="list-disc space-y-1 pl-5 text-sm">
            {c.skipped.map((s) => (
              <li key={s.id}>
                <span className="font-mono">{s.id}</span>: {s.reason}
              </li>
            ))}
          </ul>
        </Section>
      ) : null}
    </>
  );
}

export function SimulationScreen(): ReactElement | null {
  const { run: id } = useParams();
  const run = useRun(id).data;
  if (!run) return null;
  const { comparison } = run.results;
  return (
    <div className="space-y-8">
      <div className="space-y-1">
        <h1 className="text-2xl font-semibold tracking-tight">{text.title}</h1>
        <p className="text-muted-foreground">{text.intro}</p>
      </div>
      {comparison ? <Results c={comparison} /> : <NoResults run={run} what={text.none} />}
    </div>
  );
}
