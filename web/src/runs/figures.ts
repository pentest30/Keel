// How the simulation's numbers are written: in full while they are short, and with a unit a
// reader can compare.
import type { Stat } from "./types";

const NONE = "–";
const INFINITE = "∞";

const SCIENTIFIC_FROM = 1e6;
const SCIENTIFIC_BELOW = 1e-3;
const SCIENTIFIC_DIGITS = 2;
/** From here, one decimal is enough. */
const LARGE_FROM = 100;
const LARGE = new Intl.NumberFormat("en-US", { maximumFractionDigits: 1 });
const SMALL_DIGITS = 3;
const SMALL = new Intl.NumberFormat("en-US", { maximumFractionDigits: SMALL_DIGITS });

export function formatNumber(value: number | null): string {
  if (value === null) return NONE;
  const size = Math.abs(value);
  if (size && (size >= SCIENTIFIC_FROM || size < SCIENTIFIC_BELOW)) {
    return value.toExponential(SCIENTIFIC_DIGITS);
  }
  return (size >= LARGE_FROM ? LARGE : SMALL).format(value);
}

const BYTES_PER_UNIT = 1024;
const UNITS = ["B", "KB", "MB", "GB", "TB"] as const;

/** The place, among the units, of the one a size is written in. */
function unitOf(size: number): number {
  const power = size ? Math.floor(Math.log(Math.abs(size)) / Math.log(BYTES_PER_UNIT)) : 0;
  return Math.min(Math.max(power, 0), UNITS.length - 1);
}

export function formatBytes(value: number | null): string {
  if (value === null) return NONE;
  const at = unitOf(value);
  const scaled = value / BYTES_PER_UNIT ** at;
  return `${at ? scaled.toFixed(1) : formatNumber(scaled)} ${UNITS[at]}`;
}

const BYTES = "bytes";

/** A value in the unit Keel gives its metric. */
export function formatIn(unit: string): (value: number | null) => string {
  return unit === BYTES ? formatBytes : formatNumber;
}

/** What an axis up to a maximum counts in, for its ticks to be round once written. */
export function unitAt(unit: string): (max: number) => number {
  return unit === BYTES ? (max) => BYTES_PER_UNIT ** unitOf(max) : () => 1;
}

function infiniteText({ n, infinite_runs }: Stat): string {
  return n ? `${INFINITE} (${infinite_runs} of ${n + infinite_runs})` : INFINITE;
}

/** The mean and the deviation over the repetitions; ∞ as soon as one never recovered. */
export function formatStat(stat: Stat | undefined, unit: string): string {
  if (!stat) return NONE;
  if (stat.infinite_runs) return infiniteText(stat);
  if (!stat.n) return "n/a";
  const format = formatIn(unit);
  const mean = format(stat.mean);
  return stat.n > 1 && stat.std_dev ? `${mean} ± ${format(stat.std_dev)}` : mean;
}

/** The mean the best observed value is picked from; none when a repetition has no value. */
export function comparable(stat: Stat | undefined): number | null {
  return stat && stat.n && !stat.infinite_runs ? stat.mean : null;
}
