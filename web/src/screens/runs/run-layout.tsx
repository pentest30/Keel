// What every screen of a run shows first: what the run is, how far it is, its cancellation
// while it can be cancelled, and how it compares with the bundle it reproduces.
import type { ReactElement, ReactNode } from "react";
import { Outlet, useParams } from "react-router";
import { RunStatusBadge } from "@/components/run-status";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { runsText } from "@/messages/runs";
import { unfinished, useCancelRun, useRun } from "@/runs/api";
import type { Progress, Reproduction, Run } from "@/runs/types";
import { reproductionText } from "../run-table";
import { Failed, Loading } from "../status";

function Fact({
  name,
  title,
  children,
}: {
  readonly name: string;
  readonly title?: string;
  readonly children: ReactNode;
}): ReactElement {
  return (
    <div className="flex gap-1.5" title={title}>
      <dt className="text-muted-foreground">{name}</dt>
      <dd>{children}</dd>
    </div>
  );
}

function ProgressLine({ p }: { readonly p: Progress }): ReactElement {
  return (
    <div className="space-y-1">
      <progress
        aria-label={runsText.progress}
        className="h-2 w-full max-w-md accent-primary"
        {...(p.total ? { value: p.done, max: p.total } : {})}
      />
      <p className="text-sm text-muted-foreground">
        {runsText.progressText(p.phase, p.done, p.total)}
      </p>
    </div>
  );
}

function CancelButton({ id }: { readonly id: string }): ReactElement {
  const cancel = useCancelRun(id);
  const asked = cancel.isPending || cancel.isSuccess;
  return (
    <div className="space-y-1">
      <Button variant="outline" size="sm" disabled={asked} onClick={() => cancel.mutate()}>
        {runsText.cancel}
      </Button>
      {asked ? <p className="text-sm text-muted-foreground">{runsText.cancelling}</p> : null}
      {cancel.error ? (
        <p role="alert" className="text-sm">
          {runsText.cancelFailed}: {cancel.error.message}
        </p>
      ) : null}
    </div>
  );
}

function ReproductionOf({ r }: { readonly r: Reproduction }): ReactElement {
  return (
    <div className="space-y-1 text-sm">
      <p className="flex flex-wrap items-center gap-2">
        <span className="text-muted-foreground">{runsText.reproduction}</span>
        <Badge variant="outline">{reproductionText(r)}</Badge>
        <span className="text-muted-foreground">
          {runsText.reproductionOf(r.source_input_hash, r.source_engine_version)}
        </span>
      </p>
      {r.differences.length ? (
        <ul className="list-disc space-y-0.5 pl-5">
          {r.differences.map((d) => (
            <li key={d}>{d}</li>
          ))}
        </ul>
      ) : null}
    </div>
  );
}

function RunHeader({ run }: { readonly run: Run }): ReactElement {
  return (
    <section aria-label={runsText.run} className="space-y-3 rounded-lg border bg-card p-4">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
        <span className="font-mono text-sm">{run.id}</span>
        <span className="font-semibold">{run.request.problem.name}</span>
        <RunStatusBadge status={run.status} />
        {run.results.partial ? <Badge variant="secondary">{runsText.partial}</Badge> : null}
      </div>
      {run.progress ? <ProgressLine p={run.progress} /> : null}
      {unfinished(run.status) ? <CancelButton id={run.id} /> : null}
      <dl className="flex flex-wrap gap-x-6 gap-y-1 text-sm">
        <Fact name={runsText.inputHash} title={runsText.inputHashText}>
          <span className="font-mono">{run.input_hash}</span>
        </Fact>
        <Fact name={runsText.engine}>{run.engine_version}</Fact>
        <Fact name={runsText.created}>{runsText.date(run.created_at_unix_s)}</Fact>
        {run.elapsed_ms === null ? null : (
          <Fact name={runsText.took}>{runsText.seconds(run.elapsed_ms)}</Fact>
        )}
      </dl>
      {run.reproduction ? <ReproductionOf r={run.reproduction} /> : null}
      {run.error ? <p className="text-sm font-medium">{run.error}</p> : null}
    </section>
  );
}

export function RunLayout(): ReactElement {
  const { run: id = "" } = useParams();
  const q = useRun(id);
  if (q.isPending) return <Loading />;
  if (!q.data) return <Failed what={id} error={q.error} retry={() => void q.refetch()} />;
  return (
    <div className="space-y-6">
      <RunHeader run={q.data} />
      <p role="status" className="sr-only">
        {runsText.announce(id, runsText.statusOf[q.data.status])}
      </p>
      <Outlet />
    </div>
  );
}
