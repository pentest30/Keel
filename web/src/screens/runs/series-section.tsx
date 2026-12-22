// The first repetition over time: what is still outstanding, and what is stored for recovery.
import { type ReactElement, useMemo, useState } from "react";
import { LineChart, LineKey, type TimeWindow } from "@/components/line-chart";
import { Toggle } from "@/components/ui/toggle";
import { simulationText as text } from "@/messages/simulation";
import type { NamedDesign } from "@/runs/designs";
import { markOf, type Series } from "@/runs/plot";
import type { SeriesPoint, Workload } from "@/runs/types";
import { Section } from "./section";

/** The outages of a workload, each named by what is unavailable. */
export function windowsOf({ failures }: Workload): readonly TimeWindow[] {
  return (["broker_outages", "db_outages", "journal_outages"] as const).flatMap((kind) =>
    (failures[kind] ?? []).map((o) => ({
      label: text.outage[kind],
      from: o.start_s,
      to: o.end_s,
    })),
  );
}

function seriesOf(
  designs: readonly NamedDesign[],
  value: (p: SeriesPoint) => number,
): readonly Series[] {
  return designs.map(({ design, name }) => ({
    key: design.id,
    name,
    points: (design.simulation.runs[0]?.series ?? []).map((p) => [p.t_s, value(p)] as const),
  }));
}

export function SeriesSection({
  designs,
  workload,
}: {
  readonly designs: readonly NamedDesign[];
  readonly workload: Workload;
}): ReactElement {
  const [hidden, setHidden] = useState<ReadonlySet<string>>(new Set());
  const gap = useMemo(() => seriesOf(designs, (p) => p.outstanding_gap), [designs]);
  const storage = useMemo(() => seriesOf(designs, (p) => p.storage_bytes), [designs]);
  const windows = windowsOf(workload);
  const show = (id: string, shown: boolean): void =>
    setHidden(new Set([...hidden].filter((h) => h !== id).concat(shown ? [] : [id])));
  return (
    <Section title={text.series} intro={text.seriesText(workload.seed)}>
      <div role="group" aria-label={text.designs} className="flex flex-wrap gap-2">
        {designs.map(({ design, name }, i) => (
          <Toggle
            key={design.id}
            variant="outline"
            size="sm"
            pressed={!hidden.has(design.id)}
            onPressedChange={(shown) => show(design.id, shown)}
            className="px-2 font-normal data-[state=off]:text-muted-foreground data-[state=off]:line-through"
          >
            <LineKey mark={markOf(i)} />
            {name}
          </Toggle>
        ))}
      </div>
      <div className="grid gap-6 rounded-lg border bg-card p-4 min-[1800px]:grid-cols-2">
        <LineChart
          title={text.gap}
          about={text.gapText}
          series={gap}
          hidden={hidden}
          windows={windows}
          unit="ops"
        />
        <LineChart
          title={text.storage}
          series={storage}
          hidden={hidden}
          windows={windows}
          unit="bytes"
        />
      </div>
    </Section>
  );
}
