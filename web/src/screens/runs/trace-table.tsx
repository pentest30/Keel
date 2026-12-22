// A counterexample of the main engine: its actions and the state after each, as the engine
// wrote them. The first row is the initial state, before any step.
import { Repeat } from "lucide-react";
import type { ReactElement } from "react";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { runsText } from "@/messages/runs";
import type { Counterexample, LivenessTrace, TraceStep } from "@/runs/types";

const text = runsText.candidate;

function LivenessEnd({ c }: { readonly c: LivenessTrace }): ReactElement {
  return (
    <div className="space-y-1 text-sm">
      <p>{c.cycle.length ? text.repeats(c.cycle.length) : text.stops}</p>
      {c.until?.length ? (
        <>
          <p>{text.until}</p>
          <ul className="list-disc pl-5">
            {c.until.map((u) => (
              <li key={u}>{u}</li>
            ))}
          </ul>
        </>
      ) : null}
    </div>
  );
}

function Row({
  step,
  n,
  repeating,
}: {
  readonly step: TraceStep;
  readonly n: number;
  readonly repeating: boolean;
}): ReactElement {
  return (
    <TableRow {...(repeating ? { "data-repeating": "" } : {})}>
      <TableCell className="align-top tabular-nums">{n}</TableCell>
      <TableCell className="min-w-56 align-top whitespace-normal">
        {repeating ? <Repeat aria-hidden="true" className="mr-1.5 inline size-3.5" /> : null}
        {repeating ? `${step.action} (${text.repeating})` : step.action}
      </TableCell>
      <TableCell className="min-w-72 align-top font-mono text-xs whitespace-normal">
        {step.state}
      </TableCell>
    </TableRow>
  );
}

export function TraceTable({
  property,
  counterexample: c,
}: {
  readonly property: string;
  readonly counterexample: Counterexample;
}): ReactElement {
  const before = c.kind === "safety" ? c.trace : c.prefix;
  const steps = c.kind === "safety" ? before : [...before, ...c.cycle];
  return (
    <div className="space-y-2">
      <p className="text-sm">
        <span className="font-medium">
          {c.kind === "safety" ? c.violation : text.liveness(c.op)}
        </span>{" "}
        <span className="text-muted-foreground">({text.shortest(steps.length - 1)})</span>
      </p>
      <Table aria-label={text.counterexample(property)}>
        <TableHeader>
          <TableRow>
            <TableHead scope="col">{text.step}</TableHead>
            <TableHead scope="col">{text.action}</TableHead>
            <TableHead scope="col">{text.state}</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {steps.map((s, i) => (
            <Row key={`${i}-${s.action}`} step={s} n={i} repeating={i >= before.length} />
          ))}
        </TableBody>
      </Table>
      {c.kind === "liveness" ? <LivenessEnd c={c} /> : null}
    </div>
  );
}
