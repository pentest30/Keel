// The symbols of section 4: an icon, a character for text exports, a colour and an
// accessible label. A symbol never comes alone: callers give it a label or a tooltip,
// and the legend stays on every screen that shows symbols.
import {
  Check,
  Circle,
  CircleHelp,
  Diamond,
  FileQuestionMark,
  Hourglass,
  Link,
  type LucideIcon,
  Minus,
  MoveVertical,
  Repeat,
  ShieldCheck,
  ShieldQuestion,
  ShieldX,
  TriangleAlert,
  Unlink,
  X,
  Zap,
} from "lucide-react";
import type { ReactElement } from "react";
import type { CitationState } from "@/lib/api";
import { cn } from "@/lib/utils";
import { en } from "@/messages/en";
import type { VerdictKind } from "@/report/model";
import type { SupportKind, Use } from "@/report/types.gen";

export interface SymbolDef {
  readonly char: string;
  readonly Icon: LucideIcon;
  readonly label: string;
}

export const VERDICT_SYMBOLS = {
  holds: { char: "✓", Icon: Check, label: en.verdict.holds },
  fails: { char: "✗", Icon: X, label: en.verdict.fails },
  conditional: { char: "?", Icon: CircleHelp, label: en.verdict.conditional },
  inconclusive: { char: "…", Icon: Hourglass, label: en.verdict.inconclusive },
  none: { char: "–", Icon: Minus, label: en.verdict.none },
} as const satisfies Record<VerdictKind, SymbolDef>;

export type StepSymbolKind = "environment" | "run" | "fault" | "repeating" | "annotated";

export const STEP_SYMBOLS = {
  environment: { char: "●", Icon: Circle, label: en.stepKind.environment },
  run: { char: "◆", Icon: Diamond, label: en.stepKind.run },
  fault: { char: "⚡", Icon: Zap, label: en.stepKind.fault },
  repeating: { char: "↻", Icon: Repeat, label: en.stepKind.repeating },
  annotated: { char: "!", Icon: TriangleAlert, label: en.stepKind.annotated },
} as const satisfies Record<StepSymbolKind, SymbolDef>;

export const HYPOTHESIS_SYMBOLS = {
  assumed: { char: "+", Icon: ShieldCheck, label: en.hypothesis.assumed },
  withdrawn: { char: "−", Icon: ShieldX, label: en.hypothesis.withdrawn },
  both_ways: { char: "±", Icon: ShieldQuestion, label: en.hypothesis.bothWays },
} as const satisfies Record<Use, SymbolDef>;

/** The state of a hypothesis that its symbol shows (section 4): what the sources say of it.
 * How the run used it (chosen on the command line, say) is written beside the symbol. */
export const SUPPORT_STATE: Readonly<Record<SupportKind, Use>> = {
  supported: "assumed",
  contradicted: "withdrawn",
  unsourced: "both_ways",
};

/** What the sources say of a hypothesis, in words: the state its symbol shows. */
export const SUPPORT_TEXT: Readonly<Record<SupportKind, string>> = {
  supported: en.hypotheses.supported,
  contradicted: en.hypotheses.contradicted,
  unsourced: en.hypotheses.unsourced,
};

export const CITATION_SYMBOLS = {
  found: { char: "=", Icon: Link, label: "Found at its line" },
  elsewhere: { char: "≈", Icon: MoveVertical, label: "Found elsewhere in the file" },
  missing: { char: "∅", Icon: Unlink, label: "Not found" },
  unreadable: { char: "◌", Icon: FileQuestionMark, label: "Could not be checked" },
} as const satisfies Record<CitationState, SymbolDef>;

/** The classes of a verdict's colours (index.css). */
export function verdictClass(kind: VerdictKind): string {
  return `verdict verdict-${kind}`;
}

export interface VerdictTipFacts {
  readonly states?: number;
  readonly steps?: number;
  /** The steps of the cycle that repeats forever, after the `steps`. */
  readonly cycle?: number;
  readonly restsOn?: readonly string[];
}

function failsTip(f: VerdictTipFacts): string {
  const tip = en.verdict.failsTip(f.steps ?? 0);
  return f.cycle ? `${tip}, ${en.verdict.cycle(f.cycle)}` : tip;
}

const TIPS: Readonly<Record<VerdictKind, (f: VerdictTipFacts) => string>> = {
  holds: (f) => en.verdict.holdsTip(f.states ?? 0),
  fails: failsTip,
  conditional: (f) => en.verdict.conditionalTip((f.restsOn ?? []).join(" and ")),
  inconclusive: (f) => en.verdict.inconclusiveTip(f.states ?? 0),
  none: () => en.verdict.noneTip,
};

/** The tooltip and accessible description of a verdict (section 4). */
export function verdictTip(kind: VerdictKind, facts: VerdictTipFacts): string {
  return TIPS[kind](facts);
}

interface IconProps {
  readonly className?: string;
}

/** A verdict's icon alone, hidden from assistive technology: its caller names it. */
export function VerdictIcon({
  kind,
  className,
}: IconProps & { readonly kind: VerdictKind }): ReactElement {
  const { Icon } = VERDICT_SYMBOLS[kind];
  return <Icon aria-hidden="true" strokeWidth={2.5} className={cn("size-4", className)} />;
}

/** A verdict as a small chip: symbol and word, for legends, popovers and headers. */
export function VerdictChip({
  kind,
  text,
  className,
}: IconProps & { readonly kind: VerdictKind; readonly text?: string }): ReactElement {
  return (
    <span
      className={cn(
        verdictClass(kind),
        "inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 text-xs font-medium",
        className,
      )}
    >
      <VerdictIcon kind={kind} className="size-3.5" />
      {text === undefined ? (
        <span>{VERDICT_SYMBOLS[kind].label}</span>
      ) : (
        <>
          <span>{text}</span>
          <span className="sr-only">: {VERDICT_SYMBOLS[kind].label}</span>
        </>
      )}
    </span>
  );
}

/** A hypothesis's state: its shield and, unless told otherwise, its label. */
export function HypothesisIcon({
  use,
  className,
}: IconProps & { readonly use: Use }): ReactElement {
  const { Icon } = HYPOTHESIS_SYMBOLS[use];
  return <Icon aria-hidden="true" className={cn("size-4", className)} />;
}

/** A kind of step's icon, hidden from assistive technology: its caller names it. */
export function StepIcon({
  kind,
  className,
}: IconProps & { readonly kind: StepSymbolKind }): ReactElement {
  const { Icon } = STEP_SYMBOLS[kind];
  return <Icon aria-hidden="true" className={cn("size-3.5", className)} />;
}
