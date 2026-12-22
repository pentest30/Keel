// A time chart in SVG: a line per visible series, the windows of time that matter behind them,
// and the values at one time, under the pointer or by the arrow keys. The same values are in a
// table under the chart, for a reader who does not see the lines.
import {
  type KeyboardEvent,
  type PointerEvent,
  type ReactElement,
  useId,
  useMemo,
  useState,
} from "react";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { simulationText as text } from "@/messages/simulation";
import { formatIn, formatNumber, unitAt } from "@/runs/figures";
import {
  endLabels,
  linePath,
  type Mark,
  markOf,
  nearest,
  PLOT,
  sampleAt,
  type Scales,
  scalesOf,
  type Series,
  timesOf,
} from "@/runs/plot";

/** A time during which something is unavailable. */
export interface TimeWindow {
  readonly label: string;
  readonly from: number;
  readonly to: number;
}

export interface LineChartProps {
  readonly title: string;
  readonly about?: string;
  readonly series: readonly Series[];
  readonly hidden: ReadonlySet<string>;
  readonly windows: readonly TimeWindow[];
  /** What the values are in, as Keel names it. */
  readonly unit: string;
}

/** A series, and how it is drawn. */
interface Line extends Series {
  readonly mark: Mark;
}

const KEY_WIDTH = 24;
const KEY_HEIGHT = 8;
const KEY_MIDDLE = 4;

/** The stroke of a series, beside its name. */
export function LineKey({ mark }: { readonly mark: Mark }): ReactElement {
  return (
    <svg
      aria-hidden="true"
      width={KEY_WIDTH}
      height={KEY_HEIGHT}
      viewBox={`0 0 ${KEY_WIDTH} ${KEY_HEIGHT}`}
      className="shrink-0"
    >
      <line
        x1={0}
        x2={KEY_WIDTH}
        y1={KEY_MIDDLE}
        y2={KEY_MIDDLE}
        stroke={mark.color}
        strokeDasharray={mark.dash}
        strokeWidth={2}
      />
    </svg>
  );
}

const PLOT_BOTTOM = PLOT.height - PLOT.bottom;
const PLOT_RIGHT = PLOT.width - PLOT.right;
/** The gaps between a text and what it is about. */
const TICK_GAP = 8;
const AXIS_GAP = 18;
const LINE_GAP = 6;
const WINDOW_GAP = 4;
const WINDOW_TOP = 12;
/** From the middle of a text of this size to its baseline. */
const BASELINE = 4;

function Axes({
  scales: { x, y, xTicks, yTicks },
  format,
}: {
  readonly scales: Scales;
  readonly format: (value: number) => string;
}): ReactElement {
  return (
    <g className="fill-muted-foreground text-[11px] tabular-nums">
      {yTicks.map((v) => (
        <g key={v}>
          <line x1={PLOT.left} x2={PLOT_RIGHT} y1={y(v)} y2={y(v)} className="stroke-border" />
          <text x={PLOT.left - TICK_GAP} y={y(v) + BASELINE} textAnchor="end">
            {format(v)}
          </text>
        </g>
      ))}
      {xTicks.map((t) => (
        <text key={t} x={x(t)} y={PLOT_BOTTOM + AXIS_GAP} textAnchor="middle">
          {formatNumber(t)}
        </text>
      ))}
      <text x={PLOT_RIGHT} y={PLOT.height - WINDOW_GAP} textAnchor="end">
        {text.time}
      </text>
    </g>
  );
}

function Windows({
  windows,
  scales: { x },
}: {
  readonly windows: readonly TimeWindow[];
  readonly scales: Scales;
}): ReactElement {
  return (
    <g>
      {windows.map((w) => (
        <g key={`${w.label} ${w.from}`} data-window={w.label}>
          <rect
            x={x(w.from)}
            y={PLOT.top}
            width={Math.max(1, x(w.to) - x(w.from))}
            height={PLOT_BOTTOM - PLOT.top}
            className="fill-muted"
          />
          <text
            x={x(w.from) + WINDOW_GAP}
            y={PLOT.top + WINDOW_TOP}
            className="fill-muted-foreground text-[11px]"
          >
            {w.label}
          </text>
        </g>
      ))}
    </g>
  );
}

const DOT_RADIUS = 4;

/** The line at a time, and a dot on each series there. */
function Crosshair({
  lines,
  scales: { x, y },
  time,
}: {
  readonly lines: readonly Line[];
  readonly scales: Scales;
  readonly time: number;
}): ReactElement {
  return (
    <g data-crosshair>
      <line
        x1={x(time)}
        x2={x(time)}
        y1={PLOT.top}
        y2={PLOT_BOTTOM}
        className="stroke-muted-foreground"
      />
      {lines.map((line) => {
        const at = sampleAt(line, time);
        return at ? (
          <circle
            key={line.key}
            cx={x(at[0])}
            cy={y(at[1])}
            r={DOT_RADIUS}
            fill={line.mark.color}
            strokeWidth={2}
            className="stroke-card"
          />
        ) : null;
      })}
    </g>
  );
}

const PERCENT = 100;
const MIDDLE = 0.5;

/** The values at the time read, on the side of the plot that has room. */
function Readout({
  lines,
  scales,
  time,
  format,
}: {
  readonly lines: readonly Line[];
  readonly scales: Scales;
  readonly time: number;
  readonly format: (value: number) => string;
}): ReactElement {
  const share = scales.x(time) / PLOT.width;
  const side =
    share > MIDDLE ? { right: `${(1 - share) * PERCENT}%` } : { left: `${share * PERCENT}%` };
  return (
    <div
      style={side}
      className="pointer-events-none absolute top-6 z-10 mx-3 max-w-[60%] rounded-md border bg-popover p-2 text-xs text-popover-foreground shadow-md"
    >
      <p className="mb-1 text-muted-foreground">{text.at(formatNumber(time))}</p>
      <ul className="space-y-0.5">
        {lines.map((line) => {
          const at = sampleAt(line, time);
          return (
            <li key={line.key} className="flex items-center gap-2">
              <LineKey mark={line.mark} />
              <span className="font-semibold tabular-nums">{at ? format(at[1]) : "–"}</span>
              <span className="text-muted-foreground">{line.name}</span>
            </li>
          );
        })}
      </ul>
    </div>
  );
}

type Move = (at: number, last: number) => number;

const PAGE = 10;

/** The keys that move the time read, by samples. */
const MOVES: Readonly<Record<string, Move>> = {
  ArrowRight: (at, last) => Math.min(at + 1, last),
  ArrowUp: (at, last) => Math.min(at + 1, last),
  ArrowLeft: (at) => Math.max(at - 1, 0),
  ArrowDown: (at) => Math.max(at - 1, 0),
  PageUp: (at, last) => Math.min(at + PAGE, last),
  PageDown: (at) => Math.max(at - PAGE, 0),
  Home: () => 0,
  End: (_at, last) => last,
};

function valuesAt(lines: readonly Line[], time: number, format: (value: number) => string): string {
  const values = lines.map((line) => {
    const at = sampleAt(line, time);
    return text.value(line.name, at ? format(at[1]) : "–");
  });
  return [text.at(formatNumber(time)), ...values].join("; ");
}

function ValuesTable({
  title,
  series,
  times,
  format,
}: {
  readonly title: string;
  readonly series: readonly Series[];
  readonly times: readonly number[];
  readonly format: (value: number) => string;
}): ReactElement {
  const columns = series.map((s) => ({ key: s.key, values: new Map(s.points) }));
  return (
    <div className="max-h-80 overflow-auto" tabIndex={0} role="region" aria-label={title}>
      <Table aria-label={title}>
        <TableHeader>
          <TableRow>
            <TableHead className="text-right">{text.time}</TableHead>
            {series.map((s) => (
              <TableHead key={s.key} className="text-right">
                {s.name}
              </TableHead>
            ))}
          </TableRow>
        </TableHeader>
        <TableBody className="tabular-nums">
          {times.map((t) => (
            <TableRow key={t}>
              <TableHead scope="row" className="text-right font-normal">
                {formatNumber(t)}
              </TableHead>
              {columns.map(({ key, values }) => {
                const value = values.get(t);
                return (
                  <TableCell key={key} className="text-right">
                    {value === undefined ? "–" : format(value)}
                  </TableCell>
                );
              })}
            </TableRow>
          ))}
        </TableBody>
      </Table>
    </div>
  );
}

export function LineChart({
  title,
  about,
  series,
  hidden,
  windows,
  unit,
}: LineChartProps): ReactElement {
  const id = useId();
  const [read, setRead] = useState<number | null>(null);
  const [open, setOpen] = useState(false);
  const times = useMemo(() => timesOf(series), [series]);
  const lines = useMemo(
    () => series.map((s, i): Line => ({ ...s, mark: markOf(i) })).filter((s) => !hidden.has(s.key)),
    [series, hidden],
  );
  const scales = useMemo(() => scalesOf(series, lines, unitAt(unit)), [series, lines, unit]);
  const format = formatIn(unit);
  const at = read ?? 0;
  const time = times[at] ?? 0;

  const point = (e: PointerEvent<SVGSVGElement>): void => {
    const { left, width } = e.currentTarget.getBoundingClientRect();
    if (width) setRead(nearest(times, scales.time(((e.clientX - left) / width) * PLOT.width)));
  };
  const move = (e: KeyboardEvent): void => {
    const to = MOVES[e.key];
    if (!to) return;
    e.preventDefault();
    setRead(to(at, times.length - 1));
  };

  return (
    <figure aria-labelledby={id} className="w-full max-w-4xl space-y-1">
      <figcaption id={id} className="text-sm">
        <span className="font-medium">{title}</span>
        {about ? <span className="text-muted-foreground"> · {about}</span> : null}
      </figcaption>
      <div
        role="slider"
        tabIndex={0}
        aria-label={text.explore(title)}
        aria-valuemin={times[0] ?? 0}
        aria-valuemax={times.at(-1) ?? 0}
        aria-valuenow={time}
        aria-valuetext={lines.length ? valuesAt(lines, time, format) : text.allHidden}
        onKeyDown={move}
        onFocus={() => setRead(at)}
        onBlur={() => setRead(null)}
        className="relative rounded-md outline-none focus-visible:ring-[3px] focus-visible:ring-ring/50"
      >
        <svg
          viewBox={`0 0 ${PLOT.width} ${PLOT.height}`}
          aria-hidden="true"
          onPointerMove={point}
          onPointerDown={point}
          onPointerLeave={() => setRead(null)}
          className="block w-full"
        >
          <Windows windows={windows} scales={scales} />
          <Axes scales={scales} format={format} />
          {lines.map((line) => (
            <path
              key={line.key}
              data-series={line.key}
              d={linePath(line.points, scales)}
              stroke={line.mark.color}
              strokeDasharray={line.mark.dash}
              strokeWidth={2}
              strokeLinejoin="round"
              strokeLinecap="round"
              fill="none"
            />
          ))}
          {endLabels(lines, scales).map(({ key, name, x, y }) => (
            <text
              key={key}
              x={x}
              y={y - LINE_GAP}
              textAnchor="end"
              className="fill-foreground text-[11px]"
            >
              {name}
            </text>
          ))}
          {read === null || !lines.length ? null : (
            <Crosshair lines={lines} scales={scales} time={time} />
          )}
        </svg>
        {read === null || !lines.length ? null : (
          <Readout lines={lines} scales={scales} time={time} format={format} />
        )}
      </div>
      <details onToggle={(e) => setOpen(e.currentTarget.open)} className="text-sm">
        <summary className="cursor-pointer text-muted-foreground">{text.table(title)}</summary>
        {open ? (
          <ValuesTable title={text.table(title)} series={series} times={times} format={format} />
        ) : null}
      </details>
    </figure>
  );
}
