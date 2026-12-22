// The geometry of a time chart: its scales, its ticks, its lines, and the sample nearest to a
// time. The interface draws the points Keel recorded, and computes none.

export type Point = readonly [x: number, y: number];

export interface Series {
  readonly key: string;
  readonly name: string;
  readonly points: readonly Point[];
}

const WIDTH = 720;
const HEIGHT = 280;
/** The margins hold the axes. */
const LEFT = 72;
const RIGHT = 16;
const TOP = 12;
const BOTTOM = 40;

/** The plot, in the units of the SVG's viewBox. */
export const PLOT = {
  width: WIDTH,
  height: HEIGHT,
  left: LEFT,
  right: RIGHT,
  top: TOP,
  bottom: BOTTOM,
} as const;

const TEN = 10;
/** The steps a reader counts by, up to the next power of ten. */
const STEPS: readonly number[] = "1 2 2.5 5 10".split(" ").map(Number);
const ROUNDING = 1e-9;

/** The smallest step of these at or above a length. */
function stepFrom(length: number): number {
  const power = TEN ** Math.floor(Math.log10(length));
  return power * (STEPS.find((s) => length / power <= s + ROUNDING) ?? TEN);
}

/** Ticks from 0, a round step apart. `cover`: up to the first one at or past the maximum. */
export function ticks(max: number, count: number, cover: boolean): readonly number[] {
  const step = stepFrom(max / count);
  const steps = max / step;
  const last = cover ? Math.ceil(steps - ROUNDING) : Math.floor(steps + ROUNDING);
  return Array.from({ length: last + 1 }, (_, i) => i * step);
}

const Y_TICKS = 4;
const X_TICKS = 6;

export interface Scales {
  readonly x: (value: number) => number;
  readonly y: (value: number) => number;
  readonly xTicks: readonly number[];
  readonly yTicks: readonly number[];
  /** The time at an abscissa of the viewBox. */
  readonly time: (x: number) => number;
}

/** The scales of the visible series. The time axis is that of all of them: hiding a series
 * does not move the others along it. `unitAt`: what the values up to a maximum are counted in. */
export function scalesOf(
  all: readonly Series[],
  visible: readonly Series[],
  unitAt: (max: number) => number = () => 1,
): Scales {
  const max = (series: readonly Series[], axis: 0 | 1): number =>
    series.reduce((most, s) => s.points.reduce((m, p) => Math.max(m, p[axis]), most), 1);
  const xMax = max(all, 0);
  const highest = max(visible, 1);
  const unit = unitAt(highest);
  const yTicks = ticks(highest / unit, Y_TICKS, true).map((t) => t * unit);
  const yMax = yTicks.at(-1) ?? 1;
  const width = PLOT.width - PLOT.left - PLOT.right;
  const height = PLOT.height - PLOT.top - PLOT.bottom;
  return {
    x: (value) => PLOT.left + (value / xMax) * width,
    y: (value) => PLOT.top + height - (value / yMax) * height,
    xTicks: ticks(xMax, X_TICKS, false),
    yTicks,
    time: (x) => Math.min(Math.max((x - PLOT.left) / width, 0), 1) * xMax,
  };
}

export function linePath(points: readonly Point[], { x, y }: Scales): string {
  return points
    .map(([t, v], i) => `${i ? "L" : "M"}${x(t).toFixed(1)},${y(v).toFixed(1)}`)
    .join("");
}

/** Every time a series has a sample at, in order. */
export function timesOf(series: readonly Series[]): readonly number[] {
  return [...new Set(series.flatMap((s) => s.points.map(([t]) => t)))].toSorted((a, b) => a - b);
}

/** The place, in a list, of the time nearest to another. */
export function nearest(times: readonly number[], time: number): number {
  return times.reduce(
    (best, t, i) => (Math.abs(t - time) < Math.abs((times[best] ?? 0) - time) ? i : best),
    0,
  );
}

/** The sample of a series nearest to a time. */
export function sampleAt({ points }: Series, time: number): Point | undefined {
  return points[
    nearest(
      points.map(([t]) => t),
      time,
    )
  ];
}

export interface EndLabel {
  readonly key: string;
  readonly name: string;
  readonly x: number;
  readonly y: number;
}

const MOST_LABELS = 4;
/** The height a label needs between two lines' ends. */
const LABEL_HEIGHT = 16;

/** The names at the ends of the lines, when they are few and their ends are apart: labels
 * pushed away from their lines would not say which is which. */
export function endLabels(visible: readonly Series[], { x, y }: Scales): readonly EndLabel[] {
  const labels = visible.flatMap(({ key, name, points }) => {
    const end = points.at(-1);
    return end ? [{ key, name, x: x(end[0]), y: y(end[1]) }] : [];
  });
  const heights = labels.map((l) => l.y).toSorted((a, b) => a - b);
  const apart = heights.every((h, i) => !i || h - (heights[i - 1] ?? 0) >= LABEL_HEIGHT);
  return labels.length <= MOST_LABELS && apart ? labels : [];
}

const COLORS = 8;
/** Beyond the colours there are, a second sign: the same colours again, the lines dashed. */
const DASHES = [undefined, "7 4", "2 4", "10 3 2 3"] as const;

export interface Mark {
  readonly color: string;
  readonly dash: string | undefined;
}

/** How the series at a place is drawn: it keeps it when others are hidden. */
export function markOf(place: number): Mark {
  return {
    color: `var(--series-${(place % COLORS) + 1})`,
    dash: DASHES[Math.floor(place / COLORS) % DASHES.length],
  };
}
