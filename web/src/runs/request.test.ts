// What the form sends (A14): the pure part, on the templates and presets Keel gives.
import { withAt } from "@/test/form";
import { recordedMeta, recordedRun, RUN_CASES } from "@/test/runs";
import type { RunRequest } from "./types";
import {
  asProblem,
  asWorkload,
  formatWindows,
  objectivesOf,
  parseNumbers,
  parseWindows,
  presetOf,
  startingRequest,
  templateOf,
  withObjective,
  withWeight,
} from "./request";

const meta = recordedMeta();
const HEAVY = 3;

function starting(template: string): RunRequest {
  const request = startingRequest(meta, template);
  if (!request) throw new Error(`no template ${template}`);
  return request;
}

const start = starting("db-first");

describe("the lists of numbers", () => {
  it.each([
    ["60, 60", "[60,60]"],
    ["60 60,1", "[60,60,1]"],
    ["", "[]"],
    [" 7 ", "[7]"],
  ])("reads %j", (text, json) => expect(JSON.stringify(parseNumbers(text))).toBe(json));

  it.each(["60, x", "1.5", "-1", "1e400"])("refuses %j", (text) =>
    expect(parseNumbers(text)).toBeUndefined(),
  );
});

describe("the outages", () => {
  it.each([
    ["60-120, 200-210.5", '[{"start_s":60,"end_s":120},{"start_s":200,"end_s":210.5}]'],
    ["", "[]"],
  ])("reads %j", (text, json) => {
    const windows = parseWindows(text);
    expect(JSON.stringify(windows)).toBe(json);
    expect(formatWindows(windows)).toBe(text);
  });

  it.each(["60", "60-", "-60", "a-b", "1-2-3", "60 120"])("refuses %j", (text) =>
    expect(parseWindows(text)).toBeUndefined(),
  );
});

describe("the template and the preset", () => {
  it("start a run on the outage benchmark, with nothing else chosen", () => {
    expect(start).toEqual({
      problem: meta.scenarios["db-first"],
      workload: meta.workload_presets["outage-benchmark"],
      objectives: [],
      weights: [],
      workload_sensitivity: false,
      include: [],
    });
    expect(startingRequest(meta, "nothing")).toBeUndefined();
  });

  it("are known by what they hold, the order of the fields aside", () => {
    const { name, ...rest } = start.problem;
    expect(templateOf(meta, { ...rest, name })).toBe("db-first");
    expect(templateOf(meta, { ...start.problem, name: "Mine" })).toBeUndefined();
    expect(presetOf(meta, start.workload)).toBe("outage-benchmark");
    expect(presetOf(meta, null)).toBeUndefined();
  });
});

describe("the objectives", () => {
  it("are Keel's by default, sent as none", () => {
    expect(start.objectives).toEqual([]);
    expect(objectivesOf(meta, start)).toEqual(meta.default_objectives);
  });

  it("are sent in the order of the metrics once they differ, and as none when they are the default again", () => {
    const more = withObjective(meta, start, "accepted_throughput", true);
    const order = meta.metrics.map((m) => m.key);
    expect(more.objectives).toEqual(
      order.filter((k) => k === "accepted_throughput" || meta.default_objectives.includes(k)),
    );
    expect(withObjective(meta, more, "accepted_throughput", false).objectives).toEqual([]);
  });

  it("lose their weight with them, and keep the others' in place", () => {
    const once = withWeight(withWeight(start, "cost", 1), "peak_backlog", HEAVY);
    const weighted = withWeight(once, "cost", HEAVY);
    expect(weighted.weights).toEqual([
      ["cost", HEAVY],
      ["peak_backlog", HEAVY],
    ]);
    expect(withObjective(meta, weighted, "cost", false).weights).toEqual([["peak_backlog", HEAVY]]);
    expect(withWeight(weighted, "cost", undefined).weights).toEqual([["peak_backlog", HEAVY]]);
  });
});

describe("the JSON of a problem or a workload", () => {
  it.each([
    ...Object.entries(meta.scenarios),
    ...RUN_CASES.map((name) => [`the run ${name}`, recordedRun(name).request.problem] as const),
  ])("is taken as Keel writes it: %s", (_name, problem) =>
    expect(asProblem(problem)).toEqual({ value: problem }),
  );

  it.each([
    ...Object.entries(meta.workload_presets),
    ...RUN_CASES.map((name) => [`the run ${name}`, recordedRun(name).request.workload] as const),
  ])("of a workload is taken as Keel writes it: %s", (_name, workload) =>
    expect(workload && asWorkload(workload)).toEqual(workload && { value: workload }),
  );

  it("is refused with what it lacks", () => {
    const { failures, domain, ...rest } = start.problem;
    const known = Object.entries(failures).filter(([k]) => k !== "client_retries");
    const problem = {
      ...rest,
      failures: Object.fromEntries(known),
      domain: { ...domain, quantities: 1 },
    };
    expect(asProblem(problem)).toEqual({
      missing: ["domain.quantities", "failures.client_retries"],
    });
    expect(asProblem(null)).toHaveProperty("missing");
    expect(asWorkload({ ...start.workload, seed: "1", failures: {} })).toEqual({
      missing: ["seed", "failures.broker_outages", "failures.db_outages"],
    });
  });

  it.each([
    ["schema", '{"version": "0.1"}'],
    ["allowed_authorities", "[{}]"],
    ["capabilities", '{"durable_staging": 1}'],
    ["requirements", '{"per_key_order": "yes"}'],
    ["domain.quantities", '["60"]'],
    ["domain.keys", "[null]"],
    ["domain.stock_max", '"80"'],
    ["assumes", "{}"],
    ["assumes", "[1]"],
    ["assumes", "null"],
    ["exceptions", "[null]"],
    ["contradicted_by", "[]"],
    ["evidence", "null"],
  ])("is refused when %s is %s, which the form cannot show", (path, json) =>
    expect(asProblem(withAt(start.problem, path.split("."), JSON.parse(json)))).toEqual({
      missing: [path],
    }),
  );

  it.each([
    ["aggregates", '"2"'],
    ["failures.broker_outages", "[null]"],
    ["failures.db_outages", '[{"start_s": 1}]'],
    ["failures.journal_outages", '[{"start_s": 1, "end_s": "2"}]'],
  ])("of a workload is refused when %s is %s", (path, json) =>
    expect(asWorkload(withAt(start.workload, path.split("."), JSON.parse(json)))).toEqual({
      missing: [path],
    }),
  );

  it("is taken without the parts Keel does not always write", () => {
    const problem = ["assumes", "evidence", "contradicted_by", "exceptions"].reduce<unknown>(
      (p, key) => withAt(p, [key], undefined),
      start.problem,
    );
    expect(asProblem(problem)).toEqual({ value: problem });
    const workload = withAt(
      withAt(start.workload, ["failures", "journal_outages"], undefined),
      ["aggregates"],
      undefined,
    );
    expect(asWorkload(workload)).toEqual({ value: workload });
  });
});
