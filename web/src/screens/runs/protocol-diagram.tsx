// A design as a picture: the request path from the client to its answer, the step where the
// source of truth decides, and the workers in the background. The picture has its words.
import { ArrowRight, Diamond, Repeat } from "lucide-react";
import { Fragment, type ReactElement } from "react";
import { cn } from "@/lib/utils";
import { runsText } from "@/messages/runs";
import type { Protocol } from "@/runs/types";
import { diagramText, isCommitPoint, stepWords, workerWords } from "@/runs/words";

const text = runsText.candidate;

export function ProtocolDiagram({ protocol }: { readonly protocol: Protocol }): ReactElement {
  return (
    <div role="img" aria-label={diagramText(protocol)} className="space-y-2 text-xs">
      <div className="flex flex-wrap items-center gap-1.5">
        <span className="text-muted-foreground">{text.request}</span>
        {protocol.steps.map((s, i) => {
          const { title, detail } = stepWords(s);
          const commit = isCommitPoint(protocol.authority, s);
          return (
            <Fragment key={`${i}-${s.primitive}`}>
              <ArrowRight className="size-3.5 text-muted-foreground" />
              <div
                className={cn("rounded-md border bg-background px-2.5 py-1.5", {
                  "border-2 border-foreground": commit,
                })}
              >
                <div className="font-mono font-medium">{title}</div>
                <div className="text-muted-foreground">{detail}</div>
                {commit ? (
                  <div className="flex items-center gap-1">
                    <Diamond className="size-3 fill-current" />
                    {text.decides}
                  </div>
                ) : null}
              </div>
            </Fragment>
          );
        })}
        <ArrowRight className="size-3.5 text-muted-foreground" />
        <span className="text-muted-foreground">{text.ack}</span>
      </div>
      {protocol.workers.length ? (
        <div className="flex flex-wrap gap-1.5">
          {protocol.workers.map((w, i) => (
            <span
              key={`${i}-${w.worker}`}
              className="inline-flex items-center gap-1.5 rounded-full border border-dashed px-2.5 py-1"
            >
              <Repeat className="size-3" />
              {workerWords(w)}
            </span>
          ))}
        </div>
      ) : null}
    </div>
  );
}
