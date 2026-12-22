// The verdicts of the main engine, in its own words, with the symbols of the matrix. UNKNOWN
// has a symbol of its own: the design holds in the model, but the model leaves out traces.
import { Check, CircleHelp, Contrast, Hourglass, Minus, X } from "lucide-react";
import type { ReactElement } from "react";
import { cn } from "@/lib/utils";
import { runsText } from "@/messages/runs";
import type { EngineVerdict } from "@/runs/types";
import type { SymbolDef } from "./symbols";

interface EngineSymbol extends SymbolDef {
  readonly className: string;
}

export const ENGINE_VERDICTS: Readonly<Record<EngineVerdict, EngineSymbol>> = {
  VERIFIED: { char: "✓", Icon: Check, label: "VERIFIED", className: "verdict-holds" },
  REJECTED: { char: "✗", Icon: X, label: "REJECTED", className: "verdict-fails" },
  CONDITIONAL: {
    char: "?",
    Icon: CircleHelp,
    label: "CONDITIONAL",
    className: "verdict-conditional",
  },
  INCONCLUSIVE: {
    char: "…",
    Icon: Hourglass,
    label: "INCONCLUSIVE",
    className: "verdict-inconclusive",
  },
  UNKNOWN: { char: "◐", Icon: Contrast, label: "UNKNOWN", className: "verdict-unknown" },
  NOT_EVALUATED: { char: "–", Icon: Minus, label: "NOT EVALUATED", className: "verdict-none" },
};

/** The verdicts a whole candidate can have, in the order the counts are shown. */
export const CANDIDATE_VERDICTS = [
  "VERIFIED",
  "CONDITIONAL",
  "UNKNOWN",
  "INCONCLUSIVE",
  "REJECTED",
] as const satisfies readonly EngineVerdict[];

export function EngineVerdictChip({
  verdict,
  count,
  className,
}: {
  readonly verdict: EngineVerdict;
  readonly count?: number;
  readonly className?: string;
}): ReactElement {
  const { Icon, label, className: colours } = ENGINE_VERDICTS[verdict];
  return (
    <span
      data-engine-verdict={verdict}
      title={runsText.verdictText[verdict]}
      className={cn(
        "verdict inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 text-xs font-medium",
        colours,
        className,
      )}
    >
      <Icon aria-hidden="true" strokeWidth={2.5} className="size-3.5" />
      <span>{count === undefined ? label : `${count.toLocaleString("en")} ${label}`}</span>
    </span>
  );
}
