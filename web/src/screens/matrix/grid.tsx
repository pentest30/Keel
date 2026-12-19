// A matrix of verdicts: one design per row, one scenario per column (TanStack Table).
// Arrow keys move from cell to cell with a roving tabindex; past VIRTUAL_FROM rows the
// body is virtualized (TanStack Virtual). The cells themselves are drawn by the caller.
import {
  type ColumnDef,
  flexRender,
  getCoreRowModel,
  getSortedRowModel,
  type SortingState,
  useReactTable,
} from "@tanstack/react-table";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  type KeyboardEvent,
  type ReactElement,
  type ReactNode,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { cn } from "@/lib/utils";
import { en } from "@/messages/en";
import type { Row, Scenario } from "@/report/types.gen";

/** Rows past which the body is virtualized: the saga sketch has 608 designs. */
export const VIRTUAL_FROM = 200;
const ROW_HEIGHT = 44;
const VIRTUAL_HEIGHT = "70vh";
const OVERSCAN = 12;
const PAGE_ROWS = 10;
/** aria-rowindex counts from 1, and the header is row 1. */
const FIRST_BODY_ROW = 2;

export type SortBy = "changes" | "code";

export interface GridProps {
  readonly rows: readonly Row[];
  readonly scenarios: readonly Scenario[];
  readonly sortBy: SortBy;
  /** The head of a row: its code and badges. */
  readonly rowHead: (row: Row) => ReactNode;
  /** A cell: `tabIndex` and `ref` go on its one focusable element. */
  readonly cell: (row: Row, scenario: Scenario, focus: CellFocus) => ReactNode;
  /** A design to bring into view and focus first, and the scenario of its cell. */
  readonly focusDesign?: string;
  readonly focusScenario?: string;
  readonly label: string;
}

export interface CellFocus {
  readonly tabIndex: number;
  readonly ref: (el: HTMLElement | null) => void;
  readonly onFocus: () => void;
}

interface Pos {
  readonly r: number;
  readonly c: number;
}

type Move = (p: Pos, rows: number, cols: number, ctrl: boolean) => Pos;

const clamp = (v: number, hi: number): number => Math.max(0, Math.min(v, hi));

/** Keys of the grid pattern (WAI-ARIA): where each one moves the focus. */
const MOVES: Readonly<Record<string, Move>> = {
  ArrowUp: (p, rows) => ({ r: clamp(p.r - 1, rows - 1), c: p.c }),
  ArrowDown: (p, rows) => ({ r: clamp(p.r + 1, rows - 1), c: p.c }),
  ArrowLeft: (p, _rows, cols) => ({ r: p.r, c: clamp(p.c - 1, cols - 1) }),
  ArrowRight: (p, _rows, cols) => ({ r: p.r, c: clamp(p.c + 1, cols - 1) }),
  Home: (p, _rows, _cols, ctrl) => ({ r: ctrl ? 0 : p.r, c: 0 }),
  End: (p, rows, cols, ctrl) => ({ r: ctrl ? rows - 1 : p.r, c: cols - 1 }),
  PageUp: (p, rows) => ({ r: clamp(p.r - PAGE_ROWS, rows - 1), c: p.c }),
  PageDown: (p, rows) => ({ r: clamp(p.r + PAGE_ROWS, rows - 1), c: p.c }),
};

const key = (p: Pos): string => `${p.r}:${p.c}`;

export function Grid({
  rows,
  scenarios,
  sortBy,
  rowHead,
  cell,
  focusDesign,
  focusScenario,
  label,
}: GridProps): ReactElement {
  const order = useMemo(() => new Map(rows.map((r, i) => [r.code, i])), [rows]);
  const columns = useMemo<ColumnDef<Row>[]>(
    () => [
      {
        id: "design",
        accessorKey: "code",
        header: en.matrix.design,
        sortingFn: (a, b) => a.original.code.localeCompare(b.original.code),
      },
      {
        id: "changes",
        accessorFn: (r) => r.changes,
        header: en.matrix.changes,
        // The engine's order: the fewest changes from the design as built first.
        sortingFn: (a, b) => (order.get(a.original.code) ?? 0) - (order.get(b.original.code) ?? 0),
      },
      ...scenarios.map<ColumnDef<Row>>((s) => ({ id: `s:${s.name}`, header: s.name })),
    ],
    [scenarios, order],
  );
  const sorting = useMemo<SortingState>(
    () => [{ id: sortBy === "code" ? "design" : "changes", desc: false }],
    [sortBy],
  );
  const table = useReactTable({
    data: rows as Row[], // TanStack takes a mutable array; it never changes it
    columns,
    state: { sorting, columnVisibility: { changes: false } },
    getCoreRowModel: getCoreRowModel(),
    getSortedRowModel: getSortedRowModel(),
  });
  const shown = table.getRowModel().rows;
  const cols = scenarios.length;

  const [active, setActive] = useState<Pos>({ r: 0, c: 0 });
  const pending = useRef<Pos | null>(null);
  const refs = useRef(new Map<string, HTMLElement>());
  const scroller = useRef<HTMLDivElement>(null);
  const virtual = shown.length > VIRTUAL_FROM;
  const virtualizer = useVirtualizer({
    count: shown.length,
    getScrollElement: () => scroller.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: OVERSCAN,
    enabled: virtual,
  });

  const moveTo = useCallback(
    (p: Pos) => {
      pending.current = p;
      setActive(p);
      if (virtual) virtualizer.scrollToIndex(p.r, { align: "auto" });
      refs.current.get(key(p))?.focus();
    },
    [virtual, virtualizer],
  );

  // A focus asked for before its row was drawn (virtualized): give it once it is.
  useEffect(() => {
    const p = pending.current;
    const el = p ? refs.current.get(key(p)) : undefined;
    if (p && el) {
      if (document.activeElement !== el) el.focus();
      pending.current = null;
    }
  });

  // Rows filtered away: keep the active cell inside the table.
  const maxRow = Math.max(shown.length - 1, 0);
  const safe: Pos = { r: Math.min(active.r, maxRow), c: Math.min(active.c, Math.max(cols - 1, 0)) };

  useEffect(() => {
    if (!focusDesign) return;
    const r = shown.findIndex((row) => row.original.code === focusDesign);
    const c = Math.max(
      scenarios.findIndex((s) => s.name === focusScenario),
      0,
    );
    if (r >= 0) moveTo({ r, c });
    // Only when asked for another design or cell.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [focusDesign, focusScenario]);

  const onKeyDown = (e: KeyboardEvent<HTMLTableSectionElement>): void => {
    const move = MOVES[e.key];
    if (!move || !shown.length || !cols) return;
    e.preventDefault();
    moveTo(move(safe, shown.length, cols, e.ctrlKey || e.metaKey));
  };

  const drawRow = (r: number): ReactElement | null => {
    const row = shown[r];
    if (!row) return null;
    return (
      <tr
        key={row.id}
        aria-rowindex={r + FIRST_BODY_ROW}
        data-index={r}
        className="border-b transition-colors hover:bg-muted/50"
        style={{ height: ROW_HEIGHT }}
      >
        <th scope="row" className="px-2 py-1 text-left align-middle font-normal whitespace-nowrap">
          {rowHead(row.original)}
        </th>
        {scenarios.map((s, c) => {
          const p = { r, c };
          return (
            <td key={s.name} className="px-2 py-1 text-center align-middle">
              {cell(row.original, s, {
                tabIndex: safe.r === r && safe.c === c ? 0 : -1,
                ref: (el) => {
                  if (el) refs.current.set(key(p), el);
                  else refs.current.delete(key(p));
                },
                onFocus: () => {
                  if (active.r !== r || active.c !== c) setActive(p);
                },
              })}
            </td>
          );
        })}
      </tr>
    );
  };

  const items = virtual ? virtualizer.getVirtualItems() : [];
  const before = virtual ? (items[0]?.start ?? 0) : 0;
  const after = virtual ? virtualizer.getTotalSize() - (items.at(-1)?.end ?? 0) : 0;
  const body = virtual ? items.map((v) => drawRow(v.index)) : shown.map((_row, r) => drawRow(r));

  return (
    <div
      ref={scroller}
      className={cn("relative w-full overflow-auto rounded-lg border")}
      style={virtual ? { maxHeight: VIRTUAL_HEIGHT } : undefined}
    >
      <table
        role="grid"
        aria-label={label}
        aria-rowcount={shown.length + 1}
        aria-colcount={cols + 1}
        className="w-full caption-bottom text-sm"
      >
        <thead className="sticky top-0 z-10 bg-background">
          {table.getHeaderGroups().map((hg) => (
            <tr key={hg.id} aria-rowindex={1} className="border-b">
              {hg.headers.map((h) => (
                <th
                  key={h.id}
                  scope="col"
                  className={cn(
                    "h-10 px-2 align-middle font-medium whitespace-nowrap text-foreground",
                    h.column.id === "design" ? "text-left" : "text-center",
                  )}
                >
                  {flexRender(h.column.columnDef.header, h.getContext())}
                </th>
              ))}
            </tr>
          ))}
        </thead>
        <tbody onKeyDown={onKeyDown}>
          {before ? (
            <tr aria-hidden="true">
              <td style={{ height: before }} colSpan={cols + 1} />
            </tr>
          ) : null}
          {body}
          {after > 0 ? (
            <tr aria-hidden="true">
              <td style={{ height: after }} colSpan={cols + 1} />
            </tr>
          ) : null}
          {shown.length ? null : (
            <tr>
              <td colSpan={cols + 1} className="p-6 text-center text-muted-foreground">
                {en.matrix.noRow}
              </td>
            </tr>
          )}
        </tbody>
      </table>
    </div>
  );
}
