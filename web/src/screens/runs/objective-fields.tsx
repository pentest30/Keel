// What the designs are compared on, how much each objective weighs, and what else is simulated.
import type { ReactElement } from "react";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { problemText as text } from "@/messages/problem";
import { objectivesOf, parseNumber, withObjective, withWeight } from "@/runs/request";
import type { Meta, Metric } from "@/runs/types";
import { CheckField, TextField, useEditor } from "./form-fields";

/** No text: no weight. */
const parseWeight = (typed: string): number | null | undefined =>
  typed.trim() ? parseNumber(typed) : null;
const formatWeight = (weight: number | null): string => (weight === null ? "" : String(weight));

function ObjectiveRow({
  meta,
  metric,
}: {
  readonly meta: Meta;
  readonly metric: Metric;
}): ReactElement {
  const { draft, edit, settle } = useEditor();
  const { key } = metric;
  const chosen = objectivesOf(meta, draft.request);
  const on = chosen.includes(key);
  const last = on && chosen.length === 1;
  const weight = draft.request.weights.find(([k]) => k === key)?.[1] ?? null;
  const name = text.metric(key);
  const field = `objectives.${key}` as const;
  return (
    <TableRow>
      <TableCell className="whitespace-normal">
        <CheckField
          label={name}
          checked={on}
          disabled={last}
          onChange={(next) => {
            edit((r) => withObjective(meta, r, key, next));
            settle(field);
          }}
        >
          <span className="text-muted-foreground"> ({metric.unit})</span>
          {last ? (
            <span className="block text-xs text-muted-foreground">{text.lastObjective}</span>
          ) : null}
        </CheckField>
      </TableCell>
      <TableCell className="text-muted-foreground">
        {metric.higher_is_better ? text.maximize : text.minimize}
      </TableCell>
      <TableCell className="w-28 whitespace-normal">
        {on ? (
          <TextField<number | null>
            field={field}
            accessibleLabel={text.weightOf(name)}
            value={weight}
            format={formatWeight}
            parse={parseWeight}
            expected={text.wrongNumber}
            onChange={(w) => edit((r) => withWeight(r, key, w ?? undefined))}
            numeric
          />
        ) : null}
      </TableCell>
    </TableRow>
  );
}

function ReferenceDesigns({ meta }: { readonly meta: Meta }): ReactElement {
  const { draft, edit } = useEditor();
  const { include } = draft.request;
  return (
    <details className="rounded-md border p-3">
      <summary className="cursor-pointer text-sm font-medium">
        {text.include}
        <span className="ml-2 font-normal text-muted-foreground">
          {text.included(include.length)}
        </span>
      </summary>
      <div className="mt-3 space-y-2">
        <p className="text-sm text-muted-foreground">{text.includeText}</p>
        {meta.catalog.map(({ id, name }) => (
          <CheckField
            key={id}
            label={name}
            checked={include.includes(id)}
            onChange={(on) =>
              edit((r) => ({
                ...r,
                include: [...r.include.filter((x) => x !== id), ...(on ? [id] : [])],
              }))
            }
          />
        ))}
      </div>
    </details>
  );
}

export function ObjectiveFields({ meta }: { readonly meta: Meta }): ReactElement {
  const { draft, edit } = useEditor();
  return (
    <>
      <p className="text-sm text-muted-foreground">{text.objectivesText}</p>
      <Table aria-label={text.objectives}>
        <TableHeader>
          <TableRow>
            <TableHead>{text.objective}</TableHead>
            <TableHead>{text.direction}</TableHead>
            <TableHead>{text.weight}</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {meta.metrics.map((m) => (
            <ObjectiveRow key={m.key} meta={meta} metric={m} />
          ))}
        </TableBody>
      </Table>
      <CheckField
        label={text.sensitivity}
        checked={draft.request.workload_sensitivity}
        onChange={(on) => edit((r) => ({ ...r, workload_sensitivity: on }))}
      />
      <ReferenceDesigns meta={meta} />
    </>
  );
}
