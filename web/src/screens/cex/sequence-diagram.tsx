// The sequence diagram of a counterexample: a column per actor, in the order of the
// export's `actors`, and a row per step, its symbol in its actor's column. The rows are an
// ordered list, so a screen reader reads the steps in order; the cycle that repeats is a
// second list, in a section that folds. Up and down move from step to step.
import { ChevronDown } from "lucide-react";
import {
  type CSSProperties,
  type KeyboardEvent,
  type ReactElement,
  useEffect,
  useRef,
} from "react";
import { STEP_SYMBOLS, StepIcon } from "@/components/symbols";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import { cn } from "@/lib/utils";
import { en } from "@/messages/en";
import { marksOf, type SeqStep, type Sequence } from "@/report/sequence";

type Move = (at: number, visible: readonly number[]) => number | undefined;

/** Keys of the list: where each one moves the chosen step. */
const MOVES: Readonly<Record<string, Move>> = {
  ArrowDown: (at, visible) => visible[Math.min(visible.indexOf(at) + 1, visible.length - 1)],
  ArrowUp: (at, visible) => visible[Math.max(visible.indexOf(at) - 1, 0)],
  Home: (_at, visible) => visible[0],
  End: (_at, visible) => visible.at(-1),
};

export interface SequenceDiagramProps {
  readonly seq: Sequence;
  /** The chosen step, counted from 1. */
  readonly selected: number;
  readonly onSelect: (n: number) => void;
  /** Enter on a step, or a click. */
  readonly onActivate: (n: number) => void;
  readonly onEscape: () => void;
  readonly cycleOpen: boolean;
  readonly onCycleOpenChange: (open: boolean) => void;
}

function Lifeline(): ReactElement {
  return (
    <div aria-hidden="true" className="flex justify-center">
      <span className="w-px bg-border" />
    </div>
  );
}

interface RowProps {
  readonly s: SeqStep;
  readonly column: number;
  readonly actors: number;
  readonly tabbable: boolean;
  readonly selected: boolean;
  readonly refs: Map<number, HTMLButtonElement>;
  readonly onActivate: (n: number) => void;
}

function StepRow({
  s,
  column,
  actors,
  tabbable,
  selected,
  refs,
  onActivate,
}: RowProps): ReactElement {
  const marks = marksOf(s);
  const kinds = marks.map((m) => STEP_SYMBOLS[m].label).join(", ");
  const cells = Array.from({ length: actors }, (_, i) =>
    i === column ? (
      <div key={i} className="px-1 py-1">
        <button
          type="button"
          ref={(el) => {
            if (el) refs.set(s.n, el);
            else refs.delete(s.n);
          }}
          data-step={s.n}
          tabIndex={tabbable ? 0 : -1}
          aria-current={selected ? "step" : undefined}
          onClick={() => onActivate(s.n)}
          className={cn(
            "w-full rounded-md border bg-card px-2 py-1.5 text-left text-sm shadow-xs transition-colors",
            "hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none",
            s.role === "fault" && "border-dashed",
            selected && "border-primary bg-accent ring-1 ring-primary",
          )}
        >
          <span className="flex items-start gap-1.5">
            <span className="mt-0.5 flex shrink-0 gap-0.5">
              {marks.map((m) => (
                <StepIcon key={m} kind={m} />
              ))}
            </span>
            <span className="sr-only">
              {en.cex.step(s.n)}, {s.step.actor}, {kinds}:
            </span>
            <span data-step-text>{s.step.text}</span>
          </span>
          {s.changes.length ? (
            <span className="mt-1 flex flex-wrap gap-1">
              <span className="sr-only">{en.cex.changed}:</span>
              {s.changes.map((c) => (
                <mark
                  key={c.name}
                  className="rounded-sm bg-mark px-1 font-mono text-xs text-mark-foreground"
                >
                  {en.cex.changeText(c.name, c.before ?? "?", c.after)}
                </mark>
              ))}
            </span>
          ) : null}
        </button>
      </div>
    ) : (
      <Lifeline key={i} />
    ),
  );
  return (
    <li className="col-span-full grid grid-cols-subgrid">
      <span
        aria-hidden="true"
        className={cn(
          "pt-2.5 pr-2 text-right font-mono text-xs text-muted-foreground tabular-nums",
          selected && "font-semibold text-foreground",
        )}
      >
        {s.n}
      </span>
      {cells}
    </li>
  );
}

export function SequenceDiagram({
  seq,
  selected,
  onSelect,
  onActivate,
  onEscape,
  cycleOpen,
  onCycleOpenChange,
}: SequenceDiagramProps): ReactElement {
  const actors = seq.cx.export.actors;
  const refs = useRef(new Map<number, HTMLButtonElement>());
  const moved = useRef(false);
  const visible = (cycleOpen ? seq.steps : seq.prefix).map((s) => s.n);
  const tabbable = visible.includes(selected) ? selected : visible[0];

  // A step named in the URL is brought into view once, when the screen opens.
  useEffect(() => {
    refs.current.get(selected)?.scrollIntoView({ block: "nearest" });
    // Only when the diagram is first drawn.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    if (!moved.current) return;
    moved.current = false;
    refs.current.get(selected)?.focus();
  }, [selected]);

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (e.key === "Escape") {
      e.preventDefault();
      onEscape();
      return;
    }
    const move = MOVES[e.key];
    const target = (e.target as HTMLElement).dataset.step;
    if (!move || target === undefined) return;
    e.preventDefault();
    const next = move(Number(target), visible);
    if (next === undefined) return;
    moved.current = true;
    if (next === selected) refs.current.get(next)?.focus();
    else onSelect(next);
  };

  const columnOf = (s: SeqStep): number => Math.max(actors.indexOf(s.step.actor), 0);
  const row = (s: SeqStep): ReactElement => (
    <StepRow
      key={s.n}
      s={s}
      column={columnOf(s)}
      actors={actors.length}
      tabbable={s.n === tabbable}
      selected={s.n === selected}
      refs={refs.current}
      onActivate={onActivate}
    />
  );
  const grid: CSSProperties = {
    gridTemplateColumns: `2.5rem repeat(${actors.length}, minmax(8rem, 13rem))`,
  };

  return (
    <section aria-labelledby="sequence-title" className="space-y-2">
      <h2 id="sequence-title" className="text-lg font-semibold">
        {en.cex.sequence}
      </h2>
      <p className="text-xs text-muted-foreground">{en.cex.keys}</p>
      <div className="overflow-x-auto pb-2">
        {/* The keys of the steps' buttons, handled once for both lists. */}
        <div className="grid min-w-max gap-y-1" style={grid} onKeyDown={onKeyDown}>
          <div
            aria-hidden="true"
            className="sticky top-0 z-10 col-span-full grid grid-cols-subgrid border-b bg-background/95 pb-1"
          >
            <span />
            {actors.map((a) => (
              <span key={a} className="truncate px-1 text-center text-xs font-medium">
                {a}
              </span>
            ))}
          </div>
          <ol role="list" className="col-span-full grid grid-cols-subgrid gap-y-1">
            {seq.prefix.map(row)}
          </ol>
          {seq.cycle.length ? (
            <Collapsible
              open={cycleOpen}
              onOpenChange={onCycleOpenChange}
              className="col-span-full grid grid-cols-subgrid gap-y-1 rounded-md border border-dashed p-1"
            >
              <div className="col-span-full flex items-center gap-2">
                <CollapsibleTrigger asChild>
                  <Button variant="ghost" size="sm" className="gap-1.5">
                    <StepIcon kind="repeating" />
                    {en.cex.cycle(seq.cycle.length)}
                    <ChevronDown
                      aria-hidden="true"
                      className={cn("transition-transform", cycleOpen && "rotate-180")}
                    />
                  </Button>
                </CollapsibleTrigger>
                <span className="text-xs text-muted-foreground">{en.cex.cycleHelp}</span>
              </div>
              <CollapsibleContent className="col-span-full grid grid-cols-subgrid">
                <ol
                  role="list"
                  start={seq.prefix.length + 1}
                  className="col-span-full grid grid-cols-subgrid gap-y-1"
                >
                  {seq.cycle.map(row)}
                </ol>
              </CollapsibleContent>
            </Collapsible>
          ) : null}
        </div>
      </div>
    </section>
  );
}
