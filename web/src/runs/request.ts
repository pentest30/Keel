// The inputs of a run: how the form reads and changes them. The form edits the request it
// sends, so a field it does not show is sent as it came.
import type { Meta, OutageWindow, Problem, RunRequest, Tri, Workload } from "./types";

/** What a new run starts from, as the previous interface did. */
export const DEFAULT_TEMPLATE = "db-first";
const DEFAULT_PRESET = "outage-benchmark";

export function startingRequest(meta: Meta, template: string): RunRequest | undefined {
  const problem = meta.scenarios[template];
  if (!problem) return undefined;
  return {
    problem,
    workload: meta.workload_presets[DEFAULT_PRESET] ?? null,
    objectives: [],
    weights: [],
    workload_sensitivity: false,
    include: [],
  };
}

function ordered(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(ordered);
  if (typeof value !== "object" || value === null) return value;
  return Object.entries(value)
    .filter(([, v]) => v !== undefined)
    .toSorted(([a], [b]) => (a < b ? -1 : 1))
    .map(([k, v]) => [k, ordered(v)]);
}

/** Whether two JSON values hold the same, the order of their fields aside. */
function same(a: unknown, b: unknown): boolean {
  return JSON.stringify(ordered(a)) === JSON.stringify(ordered(b));
}

const nameOf = (among: Readonly<Record<string, unknown>>, value: unknown): string | undefined =>
  Object.keys(among).find((name) => same(among[name], value));

/** The template a problem is, when it is one unchanged. */
export function templateOf(meta: Meta, problem: Problem): string | undefined {
  return nameOf(meta.scenarios, problem);
}

/** The preset a workload is, when it is one unchanged. */
export function presetOf(meta: Meta, workload: Workload | null): string | undefined {
  return workload ? nameOf(meta.workload_presets, workload) : undefined;
}

/** A number typed in a field; none when the text is not one. */
export function parseNumber(text: string): number | undefined {
  const n = Number(text);
  return text.trim() && Number.isFinite(n) ? n : undefined;
}

const isCount = (n: number | undefined): n is number =>
  n !== undefined && Number.isSafeInteger(n) && n >= 0;

/** A whole number from 0, typed in a field. */
export function parseCount(text: string): number | undefined {
  const n = parseNumber(text);
  return isCount(n) ? n : undefined;
}

/** Whole numbers from 0, separated by commas or spaces. */
export function parseNumbers(text: string): readonly number[] | undefined {
  const counts = text.replaceAll(",", " ").split(" ").filter(Boolean).map(parseCount);
  return counts.every(isCount) ? counts : undefined;
}

export function formatNumbers(numbers: readonly number[] = []): string {
  return numbers.join(", ");
}

const isWindow = (w: OutageWindow | undefined): w is OutageWindow => w !== undefined;

function parseWindow(text: string): OutageWindow | undefined {
  const [start, end, ...rest] = text.split("-").map(parseNumber);
  if (start === undefined || end === undefined || rest.length) return undefined;
  return { start_s: start, end_s: end };
}

/** Times as `60-120, 200-210`, in seconds. */
export function parseWindows(text: string): readonly OutageWindow[] | undefined {
  const windows = text
    .split(",")
    .map((w) => w.trim())
    .filter(Boolean)
    .map(parseWindow);
  return windows.every(isWindow) ? windows : undefined;
}

export function formatWindows(windows: readonly OutageWindow[] = []): string {
  return windows.map((w) => `${w.start_s}-${w.end_s}`).join(", ");
}

/** The metrics a run compares the designs on. */
export function objectivesOf(meta: Meta, request: RunRequest): readonly string[] {
  return request.objectives.length ? request.objectives : meta.default_objectives;
}

/** Adds or removes an objective, and its weight with it. The default ones are sent as none. */
export function withObjective(
  meta: Meta,
  request: RunRequest,
  key: string,
  on: boolean,
): RunRequest {
  const before = objectivesOf(meta, request);
  const chosen = meta.metrics
    .map((m) => m.key)
    .filter((k) => (k === key ? on : before.includes(k)));
  const isDefault =
    chosen.length === meta.default_objectives.length &&
    chosen.every((k) => meta.default_objectives.includes(k));
  return {
    ...request,
    objectives: isDefault ? [] : chosen,
    weights: request.weights.filter(([k]) => chosen.includes(k)),
  };
}

/** Sets the weight of an objective, or removes it. */
export function withWeight(
  request: RunRequest,
  key: string,
  weight: number | undefined,
): RunRequest {
  if (weight === undefined) {
    return { ...request, weights: request.weights.filter(([k]) => k !== key) };
  }
  const known = request.weights.some(([k]) => k === key);
  const weights = known
    ? request.weights.map(([k, w]) => [k, k === key ? weight : w] as const)
    : [...request.weights, [key, weight] as const];
  return { ...request, weights };
}

/** A value read from JSON, or the parts it lacks for the form to show it. */
export type Read<T> = { readonly value: T } | { readonly missing: readonly string[] };

const isObject = (v: unknown): v is Readonly<Record<string, unknown>> =>
  typeof v === "object" && v !== null && !Array.isArray(v);

type Check = (v: unknown) => boolean;

/** What a part must be, by its path. */
type Needs = Readonly<Record<string, Check>>;

const at = (value: unknown, path: string): unknown =>
  path.split(".").reduce<unknown>((v, key) => (isObject(v) ? v[key] : undefined), value);

const lacking = (value: unknown, needs: Needs): string[] =>
  Object.entries(needs)
    .filter(([path, holds]) => !holds(at(value, path)))
    .map(([path]) => path);

const isText: Check = (v) => typeof v === "string";
const isNumber: Check = (v) => typeof v === "number";
const isFlag: Check = (v) => typeof v === "boolean";
const TRI: readonly unknown[] = ["yes", "no", "unknown"] satisfies readonly Tri[];
const isTri: Check = (v) => TRI.includes(v);

const listOf =
  (holds: Check): Check =>
  (v) =>
    Array.isArray(v) && v.every(holds);
const valuesOf =
  (holds: Check): Check =>
  (v) =>
    isObject(v) && Object.values(v).every(holds);
/** An object with these texts or numbers in it. */
const withParts =
  (holds: Check, ...keys: readonly string[]): Check =>
  (v) =>
    isObject(v) && keys.every((key) => holds(v[key]));
/** A part Keel leaves out when it has none. */
const optional =
  (holds: Check): Check =>
  (v) =>
    v === undefined || holds(v);
/** A part that can also be written `null`, which the form reads as none. */
const nullable =
  (holds: Check): Check =>
  (v) =>
    v === null || optional(holds)(v);

const windows = listOf(withParts(isNumber, "start_s", "end_s"));

// A failure or a limit left out has a default of Keel's, which the form does not know: it
// asks for those Keel always writes.
const PROBLEM_NEEDS: Needs = {
  schema: isText,
  name: isText,
  allowed_authorities: listOf(isText),
  capabilities: valuesOf(isTri),
  requirements: valuesOf(isFlag),
  "domain.stock": isNumber,
  "domain.stock_max": nullable(isNumber),
  "domain.quantities": listOf(isNumber),
  "domain.keys": nullable(listOf(isNumber)),
  "failures.max_crashes": isNumber,
  "failures.client_retries": isFlag,
  "failures.lost_acks": isFlag,
  "failures.db_rollback": isFlag,
  "failures.broker_unavailable": isFlag,
  "failures.journal_unavailable": isFlag,
  "limits.max_steps": isNumber,
  "limits.max_states": isNumber,
  "limits.max_candidates": isNumber,
  assumes: optional(listOf(isText)),
  evidence: optional(isObject),
  contradicted_by: optional(isObject),
  exceptions: optional(listOf(withParts(isText, "property", "behavior"))),
};

const WORKLOAD_NEEDS: Needs = {
  name: isText,
  "arrival.kind": isText,
  "arrival.rate_per_s": isNumber,
  duration_s: isNumber,
  seed: isNumber,
  repetitions: isNumber,
  aggregates: nullable(isNumber),
  "failures.broker_outages": windows,
  "failures.db_outages": windows,
  "failures.journal_outages": nullable(windows),
};

function reading<T>(value: unknown, needs: Needs): Read<T> {
  const missing = lacking(value, needs);
  // Keel checks the rest when it reads the request: here, only what the form needs.
  return missing.length ? { missing } : { value: value as T };
}

export function asProblem(value: unknown): Read<Problem> {
  return reading<Problem>(value, PROBLEM_NEEDS);
}

export function asWorkload(value: unknown): Read<Workload> {
  return reading<Workload>(value, WORKLOAD_NEEDS);
}
