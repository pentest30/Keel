// The designs no other dominates, those dominated and by which, and the pairs a missing metric
// keeps from being compared.
import type { ReactElement, ReactNode } from "react";
import { simulationText as text } from "@/messages/simulation";
import { type NamedDesign, namesOf } from "@/runs/designs";
import type { Pareto } from "@/runs/types";
import { Section } from "./section";

function Folded({
  title,
  children,
}: {
  readonly title: string;
  readonly children: ReactNode;
}): ReactElement {
  return (
    <details className="rounded-lg border p-3 text-sm">
      <summary className="cursor-pointer font-medium">{title}</summary>
      <ul className="mt-2 list-disc space-y-1 pl-5">{children}</ul>
    </details>
  );
}

const Id = ({ children }: { readonly children: string }): ReactElement => (
  <span className="font-mono text-xs">{children}</span>
);

export function ParetoSection({
  pareto,
  designs,
}: {
  readonly pareto: Pareto;
  readonly designs: readonly NamedDesign[];
}): ReactElement {
  const names = namesOf(designs);
  return (
    <Section title={text.paretoTitle} intro={text.paretoText}>
      <ul aria-label={text.paretoTitle} className="list-disc space-y-1 pl-5 text-sm">
        {pareto.frontier.map((id) => (
          <li key={id}>
            {names.get(id)} <Id>{id}</Id>
          </li>
        ))}
      </ul>
      {pareto.dominated.length ? (
        <Folded title={text.dominatedTitle(pareto.dominated.length)}>
          {pareto.dominated.map((d) => (
            <li key={d.id}>
              <Id>{d.id}</Id> {text.dominatedBy}{" "}
              {d.dominated_by.map((by, i) => (
                <span key={by}>
                  {i ? ", " : null}
                  <Id>{by}</Id>
                </span>
              ))}
            </li>
          ))}
        </Folded>
      ) : null}
      {pareto.incomparable.length ? (
        <Folded title={text.incomparableTitle(pareto.incomparable.length)}>
          {pareto.incomparable.map((p) => (
            <li key={`${p.a} ${p.b} ${p.metric}`}>
              <Id>{p.a}</Id> {text.against} <Id>{p.b}</Id>{" "}
              {text.on(text.metric(p.metric), p.reason)}
            </li>
          ))}
        </Folded>
      ) : null}
    </Section>
  );
}
