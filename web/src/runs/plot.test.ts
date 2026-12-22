import {
  endLabels,
  linePath,
  markOf,
  nearest,
  PLOT,
  type Point,
  sampleAt,
  scalesOf,
  type Series,
  ticks,
  timesOf,
} from "./plot";

/** A series from its points as text: "time value, time value". */
const series = (key: string, points: string): Series => ({
  key,
  name: key,
  points: points
    ? points.split(", ").map((p): Point => {
        const [t = 0, v = 0] = p.split(" ").map(Number);
        return [t, v];
      })
    : [],
});
const LAST = 60;
const MIDWAY = 30;
const flat = (key: string, height: number): Series => series(key, `0 ${height}, ${LAST} ${height}`);
const numbers = (text: string): readonly number[] => text.split(" ").map(Number);

describe("the ticks", () => {
  it.each([
    ["5000", "4", "past", "0 2000 4000 6000"],
    ["8001", "4", "past", "0 2500 5000 7500 10000"],
    ["1", "4", "past", "0 0.25 0.5 0.75 1"],
    ["60", "6", "within", "0 10 20 30 40 50 60"],
    ["65", "6", "within", "0 20 40 60"],
  ])("up to %s, about %s of them, %s it: %s", (max, count, where, expected) =>
    expect(ticks(Number(max), Number(count), where === "past")).toEqual(numbers(expected)),
  );
});

it("puts the ticks at round values of a unit", () => {
  const MB = 1048576;
  const PEAK = 96_000_000;
  const peak = flat("peak", PEAK);
  const { yTicks } = scalesOf([peak], [peak], () => MB);
  expect(yTicks.map((t) => t / MB)).toEqual(numbers("0 25 50 75 100"));
});

describe("the scales", () => {
  const LOW = 1;
  const HIGH = 100;
  const low = flat("low", LOW);
  const high = flat("high", HIGH);

  it("put 0 on the axes, and the last tick at the top", () => {
    const { x, y, yTicks } = scalesOf([high], [high]);
    expect(x(0)).toBe(PLOT.left);
    expect(x(LAST)).toBe(PLOT.width - PLOT.right);
    expect(y(0)).toBe(PLOT.height - PLOT.bottom);
    expect(y(yTicks.at(-1) ?? 0)).toBe(PLOT.top);
  });

  it("follow the visible series in height, and all of them in time", () => {
    const later = LAST + LAST;
    const { x, yTicks } = scalesOf([low, series("longer", `0 100, ${later} 100`)], [low]);
    expect(yTicks.at(-1)).toBe(LOW);
    expect(x(later)).toBe(PLOT.width - PLOT.right);
  });

  it("read a time back, within the plot", () => {
    const { x, time } = scalesOf([high], [high]);
    expect(time(x(MIDWAY))).toBeCloseTo(MIDWAY);
    expect(time(0)).toBe(0);
    expect(time(PLOT.width)).toBe(LAST);
  });

  it("hold for a simulation of any length", () => {
    const SAMPLES = 300_000;
    const points = Array.from({ length: SAMPLES }, (_, i): Point => [i, i]);
    const long = { key: "long", name: "long", points };
    expect(scalesOf([long], [long]).x(SAMPLES - 1)).toBe(PLOT.width - PLOT.right);
  });

  it("hold when there is nothing to draw", () => {
    const scales = scalesOf([], []);
    expect([scales.x(0), scales.y(0)].every(Number.isFinite)).toBe(true);
    expect(linePath([], scales)).toBe("");
  });
});

describe("the samples", () => {
  const s = series("s", "0 5, 1 6, 2 7");

  it.each([
    ["1.4", "1 6"],
    ["1.6", "2 7"],
  ])("are read at the time nearest to %s", (time, expected) => {
    expect(nearest(timesOf([s]), Number(time))).toBe(Number(expected.split(" ")[0]));
    expect(sampleAt(s, Number(time))).toEqual(numbers(expected));
  });

  it("are none of a series without points", () =>
    expect(sampleAt(series("empty", ""), 1)).toBeUndefined());

  it("give every time once, in order", () =>
    expect(timesOf([series("late", "3 0"), s, s])).toEqual(numbers("0 1 2 3")));
});

describe("the names at the ends of the lines", () => {
  const labels = (heights: string): readonly string[] => {
    const all = numbers(heights).map((h) => flat(`${h}`, h));
    return endLabels(all, scalesOf(all, all)).map((l) => l.name);
  };

  it("are there when the ends are apart", () =>
    expect(labels("0 50 100")).toEqual(["0", "50", "100"]));

  it("are left to the legend when two ends meet", () => expect(labels("0 1 100")).toEqual([]));

  it("are left to the legend when there are many", () =>
    expect(labels("0 25 50 75 100")).toEqual([]));
});

const MANY = 24;

it("tells apart by a dash the series that share a colour", () => {
  const marks = Array.from({ length: MANY }, (_, i) => markOf(i));
  expect(new Set(marks.map((m) => `${m.color} ${m.dash}`)).size).toBe(marks.length);
  expect(markOf(0)).toEqual({ color: "var(--series-1)", dash: undefined });
});
