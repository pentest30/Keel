// How the frontier ranks under the weights given, and how much that depends on them and on the
// workload.
import type { ReactElement, ReactNode } from "react";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { simulationText as text } from "@/messages/simulation";
import { type NamedDesign, namesOf } from "@/runs/designs";
import type { Comparison, Ranking } from "@/runs/types";
import { Section } from "./section";

const SCORE_DIGITS = 3;

function Rows({
  title,
  heads,
  rows,
}: {
  readonly title: string;
  readonly heads: readonly string[];
  readonly rows: readonly (readonly [key: string, ...cells: ReactNode[]])[];
}): ReactElement {
  return (
    <div className="space-y-2">
      <h3 className="text-sm font-semibold">{title}</h3>
      <Table aria-label={title}>
        <TableHeader>
          <TableRow>
            {heads.map((h) => (
              <TableHead key={h}>{h}</TableHead>
            ))}
          </TableRow>
        </TableHeader>
        <TableBody>
          {rows.map(([key, ...cells]) => (
            <TableRow key={key}>
              <TableHead scope="row" className="h-auto py-2 font-normal whitespace-normal">
                {key}
              </TableHead>
              {cells.map((cell, i) => (
                <TableCell key={heads[i + 1]} className="whitespace-normal">
                  {cell}
                </TableCell>
              ))}
            </TableRow>
          ))}
        </TableBody>
      </Table>
    </div>
  );
}

/** The name of a design, from its id. */
type NameOf = (id: string) => string;

function Names({
  ids,
  nameOf,
}: {
  readonly ids: readonly string[];
  readonly nameOf: NameOf;
}): ReactElement {
  return (
    <ul className="space-y-0.5">
      {ids.map((id) => (
        <li key={id}>{nameOf(id)}</li>
      ))}
    </ul>
  );
}

function RankingPart({
  ranking,
  nameOf,
}: {
  readonly ranking: Ranking;
  readonly nameOf: NameOf;
}): ReactElement {
  return (
    <div className="space-y-2">
      <p className="text-sm">
        {text.weights}:{" "}
        {ranking.weights.map(([m, share]) => text.weightOf(text.metric(m), share)).join(", ")}.
      </p>
      <p className="text-sm text-muted-foreground">{ranking.normalization}</p>
      <Rows
        title={text.ranking}
        heads={[text.design, text.score]}
        rows={ranking.scores.map((s) => [
          nameOf(s.id),
          s.score === null
            ? text.notScored(s.excluded_reason ?? "")
            : s.score.toFixed(SCORE_DIGITS),
        ])}
      />
    </div>
  );
}

export function PrioritiesSection({
  c,
  designs,
}: {
  readonly c: Comparison;
  readonly designs: readonly NamedDesign[];
}): ReactElement {
  const names = namesOf(designs);
  const nameOf: NameOf = (id) => names.get(id) ?? id;
  return (
    <Section title={text.priorities}>
      {c.ranking ? (
        <RankingPart ranking={c.ranking} nameOf={nameOf} />
      ) : (
        <p className="text-sm text-muted-foreground">{text.noWeights}</p>
      )}
      <Rows
        title={text.prioritySensitivity}
        heads={[text.emphasis, text.winners]}
        rows={c.priority_sensitivity.map((p) => [
          p.emphasis,
          <div key={p.emphasis}>
            <Names ids={p.winners} nameOf={nameOf} />
            {p.winners.length > 1 ? (
              <p className="text-xs text-muted-foreground">{text.tie}</p>
            ) : null}
          </div>,
        ])}
      />
      {c.workload_sensitivity.length ? (
        <Rows
          title={text.workloadSensitivity}
          heads={[text.variant, text.frontierHead, text.change]}
          rows={c.workload_sensitivity.map((v) => [
            v.variant,
            <Names key={v.variant} ids={v.frontier} nameOf={nameOf} />,
            v.frontier_changed ? <strong key="changed">{text.changed}</strong> : text.same,
          ])}
        />
      ) : null}
    </Section>
  );
}
