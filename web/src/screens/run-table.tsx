// The runs of this Keel, the latest first, each opening on its candidates.
import type { ReactElement } from "react";
import { Link } from "react-router";
import { RunStatusBadge } from "@/components/run-status";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { runsText } from "@/messages/runs";
import { runPath } from "@/runs/paths";
import type { Reproduction, RunSummary } from "@/runs/types";

const HEADS = [
  runsText.run,
  runsText.problem,
  runsText.workload,
  runsText.status,
  runsText.outcome,
  runsText.decision,
  runsText.bundle,
  runsText.created,
];

/** How the run of an imported bundle compares with it. */
export function reproductionText(r: Reproduction): string {
  if (r.identical === null) return runsText.pending;
  return r.identical ? runsText.identical : runsText.differs;
}

function RunRow({ r }: { readonly r: RunSummary }): ReactElement {
  return (
    <TableRow>
      <TableHead scope="row" className="font-mono">
        <Link
          className="underline-offset-4 hover:underline focus-visible:underline"
          to={runPath(r.id)}
        >
          {r.id}
        </Link>
      </TableHead>
      <TableCell className="min-w-56 whitespace-normal">{r.name}</TableCell>
      <TableCell className="min-w-40 whitespace-normal">
        {r.workload ?? runsText.noWorkload}
      </TableCell>
      <TableCell>
        <RunStatusBadge status={r.status} />
        {r.progress ? (
          <span className="block text-xs text-muted-foreground">
            {runsText.progressText(r.progress.phase, r.progress.done, r.progress.total)}
          </span>
        ) : null}
        {r.partial ? (
          <span className="block text-xs text-muted-foreground">{runsText.partial}</span>
        ) : null}
      </TableCell>
      <TableCell>{r.outcome ? runsText.outcomeOf[r.outcome] : null}</TableCell>
      <TableCell className="font-mono text-xs">{r.decision}</TableCell>
      <TableCell>{r.reproduction ? reproductionText(r.reproduction) : null}</TableCell>
      <TableCell>{runsText.date(r.created_at_unix_s)}</TableCell>
    </TableRow>
  );
}

export function RunTable({ runs }: { readonly runs: readonly RunSummary[] }): ReactElement {
  return (
    <Table aria-label={runsText.title}>
      <TableHeader>
        <TableRow>
          {HEADS.map((h) => (
            <TableHead key={h} scope="col">
              {h}
            </TableHead>
          ))}
        </TableRow>
      </TableHeader>
      <TableBody>
        {runs.map((r) => (
          <RunRow key={r.id} r={r} />
        ))}
      </TableBody>
    </Table>
  );
}
