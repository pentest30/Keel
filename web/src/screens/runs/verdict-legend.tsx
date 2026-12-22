// What the engine's verdicts mean, beside the symbols that show them.
import type { ReactElement } from "react";
import { EngineVerdictChip } from "@/components/engine-verdict";
import { runsText } from "@/messages/runs";
import type { EngineVerdict } from "@/runs/types";

export function VerdictLegend({
  verdicts,
}: {
  readonly verdicts: readonly EngineVerdict[];
}): ReactElement {
  return (
    <section aria-label={runsText.legend} className="rounded-lg border bg-card p-4 text-sm">
      <ul className="flex flex-wrap gap-x-6 gap-y-2">
        {verdicts.map((v) => (
          <li key={v} className="flex items-center gap-2">
            <EngineVerdictChip verdict={v} />
            <span className="text-muted-foreground">{runsText.verdictText[v]}</span>
          </li>
        ))}
      </ul>
    </section>
  );
}
