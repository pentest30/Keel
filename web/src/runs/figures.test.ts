import type { Stat } from "./types";
import { comparable, formatBytes, formatNumber, formatStat, unitAt } from "./figures";

const stat = (over: Partial<Stat>): Stat => ({
  n: 1,
  mean: 1,
  std_dev: null,
  min: 1,
  max: 1,
  infinite_runs: 0,
  missing_runs: 0,
  missing_reason: null,
  ...over,
});

const number = (json: string): number | null => JSON.parse(json) as number | null;

describe("a number", () => {
  it.each([
    ["0", "0"],
    ["-0.5", "-0.5"],
    ["19.19875", "19.199"],
    ["123.456", "123.5"],
    ["5000", "5,000"],
    ["1e6", "1.00e+6"],
    ["0.0001", "1.00e-4"],
    ["null", "–"],
  ])("%s is written %s", (json, text) => expect(formatNumber(number(json))).toBe(text));
});

describe("a size", () => {
  it.each([
    ["0", "0 B"],
    ["0.25", "0.25 B"],
    ["1023", "1,023 B"],
    ["1024", "1.0 KB"],
    ["12800000", "12.2 MB"],
    ["1152921504606846976", "1048576.0 TB"],
    ["null", "–"],
  ])("%s is written %s", (json, text) => expect(formatBytes(number(json))).toBe(text));
});

const SEVERAL = 2;
const KB = 1024;

describe("the unit an axis counts in", () => {
  it.each([
    ["bytes", "0", 1],
    ["bytes", "1023", 1],
    ["bytes", "96000000", KB * KB],
    ["ops", "96000000", 1],
  ])("in %s, up to %s", (unit, max, expected) => expect(unitAt(unit)(Number(max))).toBe(expected));
});

describe("a metric over the repetitions", () => {
  it.each([
    ["one repetition", "{}", "1"],
    ["several", '{"n": 2, "mean": 19.2, "std_dev": 0.0778}', "19.2 ± 0.078"],
    ["several, all the same", '{"n": 2, "std_dev": 0}', "1"],
    ["never recovered", '{"n": 0, "mean": null, "infinite_runs": 1}', "∞"],
    ["recovered once in three", '{"infinite_runs": 2}', "∞ (2 of 3)"],
    ["no value", '{"n": 0, "mean": null, "missing_runs": 1}', "n/a"],
  ])("%s", (_what, json, text) =>
    expect(formatStat(stat(JSON.parse(json) as Partial<Stat>), "s")).toBe(text),
  );

  it("is a dash when Keel gives none", () => expect(formatStat(undefined, "s")).toBe("–"));

  it("is in the unit of its metric", () =>
    expect(formatStat(stat({ n: SEVERAL, mean: SEVERAL * KB, std_dev: KB }), "bytes")).toBe(
      "2.0 KB ± 1.0 KB",
    ));

  it("has a mean to compare only when every repetition has a value", () => {
    expect(comparable(stat({}))).toBe(1);
    expect(comparable(stat({ infinite_runs: 1 }))).toBeNull();
    expect(comparable(stat({ n: 0, mean: null }))).toBeNull();
    expect(comparable(undefined)).toBeNull();
  });
});
