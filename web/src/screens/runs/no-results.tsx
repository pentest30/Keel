// What a screen says of a run that has nothing to show there: it is not finished, or it
// stopped before.
import type { ReactElement } from "react";
import { runsText } from "@/messages/runs";
import { unfinished } from "@/runs/api";
import type { Run } from "@/runs/types";

export function NoResults({
  run,
  what,
}: {
  readonly run: Run;
  /** That there is nothing, once the run finished. */
  readonly what: string;
}): ReactElement {
  if (unfinished(run.status)) {
    return (
      <p className="text-muted-foreground">{runsText.notReady(runsText.statusOf[run.status])}</p>
    );
  }
  return (
    <div className="space-y-1 text-muted-foreground">
      <p>{what}</p>
      {run.results.comparison_errors.map((e) => (
        <p key={e}>{e}</p>
      ))}
    </div>
  );
}
