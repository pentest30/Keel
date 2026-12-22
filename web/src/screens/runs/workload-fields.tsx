// The workload the designs are simulated under, or none: the run then stops after the
// verification.
import type { ReactElement } from "react";
import { problemText as text } from "@/messages/problem";
import {
  asWorkload,
  formatWindows,
  parseCount,
  parseNumber,
  parseWindows,
  presetOf,
} from "@/runs/request";
import type { Meta, OutageWindow, Workload } from "@/runs/types";
import { JsonField, SelectField, TextField, useEditor } from "./form-fields";

const NONE = "none";
const CUSTOM = "";
const ARRIVALS = ["constant", "poisson"];

type Outages = keyof Workload["failures"];
const OUTAGES: readonly (readonly [Outages, string])[] = [
  ["broker_outages", text.brokerOutages],
  ["db_outages", text.dbOutages],
  ["journal_outages", text.journalOutages],
];

/** A number of the workload. */
interface NumberOf {
  readonly key: string;
  readonly label: string;
  readonly hint?: string;
  readonly whole: boolean;
  readonly get: (w: Workload) => number;
  readonly set: (w: Workload, value: number) => Workload;
}

const NUMBERS: readonly NumberOf[] = [
  {
    key: "rate",
    label: text.rate,
    whole: false,
    get: (w) => w.arrival.rate_per_s,
    set: (w, rate_per_s) => ({ ...w, arrival: { ...w.arrival, rate_per_s } }),
  },
  {
    key: "duration",
    label: text.duration,
    whole: false,
    get: (w) => w.duration_s,
    set: (w, duration_s) => ({ ...w, duration_s }),
  },
  {
    key: "aggregates",
    label: text.aggregates,
    hint: text.aggregatesHint,
    whole: true,
    get: (w) => w.aggregates ?? 1,
    set: (w, aggregates) => ({ ...w, aggregates }),
  },
  {
    key: "seed",
    label: text.seed,
    whole: true,
    get: (w) => w.seed,
    set: (w, seed) => ({ ...w, seed }),
  },
  {
    key: "repetitions",
    label: text.repetitions,
    whole: true,
    get: (w) => w.repetitions,
    set: (w, repetitions) => ({ ...w, repetitions }),
  },
];

function Details({ workload }: { readonly workload: Workload }): ReactElement {
  const { edit, replace } = useEditor();
  const change = (to: (w: Workload) => Workload): void =>
    edit((r) => (r.workload ? { ...r, workload: to(r.workload) } : r));
  const { arrival, failures } = workload;
  const kinds = [...new Set([...ARRIVALS, arrival.kind])];
  return (
    <>
      <div className="grid gap-3 sm:grid-cols-3">
        <SelectField
          label={text.arrivals}
          value={arrival.kind}
          options={kinds.map((k) => [k, k] as const)}
          onChange={(kind) => change((w) => ({ ...w, arrival: { ...w.arrival, kind } }))}
        />
        {NUMBERS.map(({ key, label, hint, whole, get, set }) => (
          <TextField
            key={key}
            field={`workload.${key}`}
            label={label}
            hint={hint}
            value={get(workload)}
            format={String}
            parse={whole ? parseCount : parseNumber}
            expected={whole ? text.wrongCount : text.wrongNumber}
            onChange={(n) => change((w) => set(w, n))}
            numeric
          />
        ))}
      </div>
      <div className="grid gap-3 sm:grid-cols-3">
        {OUTAGES.map(([key, label]) => (
          <TextField<readonly OutageWindow[]>
            key={key}
            field={`workload.${key}`}
            label={label}
            hint={text.outagesHint}
            value={failures[key] ?? []}
            format={formatWindows}
            parse={parseWindows}
            expected={text.wrongWindows}
            onChange={(windows) =>
              change((w) => ({ ...w, failures: { ...w.failures, [key]: windows } }))
            }
          />
        ))}
      </div>
      <JsonField
        field="workload.json"
        title={text.workloadJsonTitle}
        label={text.workloadJson}
        hint={text.workloadJsonHint}
        value={workload}
        read={asWorkload}
        onChange={(w) => replace("workload", w)}
      />
    </>
  );
}

export function WorkloadFields({ meta }: { readonly meta: Meta }): ReactElement {
  const { draft, replace } = useEditor();
  const { workload } = draft.request;
  const preset = workload ? (presetOf(meta, workload) ?? CUSTOM) : NONE;
  const presets = Object.keys(meta.workload_presets).map((name) => [name, name] as const);
  return (
    <>
      <SelectField
        label={text.preset}
        value={preset}
        options={[
          [NONE, text.noWorkload],
          ...(preset === CUSTOM ? [[CUSTOM, text.customWorkload] as const] : []),
          ...presets,
        ]}
        onChange={(name) => replace("workload", meta.workload_presets[name] ?? null)}
      />
      {workload ? (
        <Details workload={workload} />
      ) : (
        <p className="text-sm text-muted-foreground">{text.noWorkloadText}</p>
      )}
    </>
  );
}
