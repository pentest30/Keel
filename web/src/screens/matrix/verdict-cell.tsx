// One cell of the matrix: the symbol alone, in a button of 32 px at least, with its
// accessible label and a tooltip. A failing cell opens its counterexample; any other
// opens, in a popover, the verdict under each set of values the run explored.
import type { ReactElement, ReactNode } from "react";
import { Link } from "react-router";
import { VerdictChip, VerdictIcon, verdictClass, verdictTip } from "@/components/symbols";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { cn } from "@/lib/utils";
import { en } from "@/messages/en";
import { type VerdictKind, verdictKind } from "@/report/model";
import type { Cell, ValueSet } from "@/report/types.gen";
import type { CellFocus } from "./grid";

/** One set's cell, as the popover lists it. */
export interface SetCell {
  readonly set: ValueSet;
  readonly cell: Cell;
  /** Where its counterexample opens, when it fails. */
  readonly href?: string;
}

export interface CellView {
  readonly design: string;
  readonly scenario: string;
  readonly kind: VerdictKind;
  /** The tooltip: verdict, states, length of the counterexample. */
  readonly tip: string;
  /** Lines added to the tooltip (the verdict under each set, a change). */
  readonly more?: readonly string[];
  /** A failing cell opens this. */
  readonly href?: string;
  readonly each: readonly SetCell[];
  /** How it differs from the reference set (the comparison of screen 3): the tooltip's
   * line, with its symbols, and the words the accessible label adds. */
  readonly change?: { readonly tip: string; readonly label: string };
}

const BUTTON =
  "inline-flex size-8 items-center justify-center rounded-md focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-background";

/** The tooltip line of one set's cell. */
export function setCellTip(c: Cell): string {
  const kind = verdictKind(c.verdict);
  return verdictTip(kind, { states: c.states, steps: c.steps, cycle: c.cycle });
}

function Details({ view }: { readonly view: CellView }): ReactElement {
  return (
    <div className="space-y-3 text-sm">
      <div>
        <p className="font-semibold">
          {view.design} · {view.scenario}
        </p>
        <p className="mt-1 flex items-center gap-2">
          <VerdictChip kind={view.kind} />
          <span className="text-muted-foreground">{view.tip}</span>
        </p>
        {view.change ? <p className="mt-1 font-medium">{view.change.tip}</p> : null}
      </div>
      {view.each.length ? (
        <div>
          <p className="mb-1 text-xs font-semibold tracking-wide text-muted-foreground uppercase">
            {en.matrix.perSet}
          </p>
          <ul className="space-y-1.5">
            {view.each.map((e) => (
              <li key={e.set.id} className="flex flex-wrap items-center gap-2">
                <VerdictChip kind={verdictKind(e.cell.verdict)} />
                <span className="font-mono text-xs">{e.set.label}</span>
                <span className="text-xs text-muted-foreground">{setCellTip(e.cell)}</span>
                {e.href ? (
                  <Link className="text-xs underline underline-offset-4" to={e.href}>
                    {en.matrix.openCounterexample}
                  </Link>
                ) : null}
              </li>
            ))}
          </ul>
        </div>
      ) : null}
    </div>
  );
}

function Tip({
  view,
  children,
}: {
  readonly view: CellView;
  readonly children: ReactNode;
}): ReactElement {
  return (
    <Tooltip>
      <TooltipTrigger asChild>{children}</TooltipTrigger>
      <TooltipContent side="top" className="max-w-xs">
        <p>{view.tip}</p>
        {view.change ? <p className="font-medium">{view.change.tip}</p> : null}
        {(view.more ?? []).map((m) => (
          <p key={m} className="opacity-90">
            {m}
          </p>
        ))}
      </TooltipContent>
    </Tooltip>
  );
}

export function VerdictCell({
  view,
  focus,
}: {
  readonly view: CellView;
  readonly focus: CellFocus;
}): ReactElement {
  const base = en.matrix.cellLabel(view.design, view.scenario, view.tip);
  const label = view.change ? `${base}. ${view.change.label}` : base;
  const classes = cn(BUTTON, verdictClass(view.kind), view.change && "verdict-changed");
  const data = {
    "data-verdict": view.kind,
    "data-changed": view.change ? true : undefined,
    "data-design": view.design,
    "data-scenario": view.scenario,
  };
  if (view.href) {
    return (
      <Tip view={view}>
        <Link
          to={view.href}
          ref={focus.ref}
          tabIndex={focus.tabIndex}
          onFocus={focus.onFocus}
          aria-label={label}
          className={classes}
          {...data}
        >
          <VerdictIcon kind={view.kind} />
        </Link>
      </Tip>
    );
  }
  return (
    <Popover>
      <Tip view={view}>
        <PopoverTrigger asChild>
          <button
            type="button"
            ref={focus.ref}
            tabIndex={focus.tabIndex}
            onFocus={focus.onFocus}
            aria-label={label}
            className={classes}
            {...data}
          >
            <VerdictIcon kind={view.kind} />
          </button>
        </PopoverTrigger>
      </Tip>
      <PopoverContent className="w-96">
        <Details view={view} />
      </PopoverContent>
    </Popover>
  );
}
