// Runs for the tests, started through the API of the binary under test.
import { type APIRequestContext, expect } from "@playwright/test";

const TEMPLATE = "db-first";
const PRESET = "outage-benchmark";
/** A verification takes seconds here, and longer on a small machine. */
const RUN_MS = 90_000;

interface Summary {
  readonly id: string;
  readonly status: string;
  readonly outcome: string | null;
  /** The name of its workload; none when nothing was simulated. */
  readonly workload: string | null;
}

async function runs(request: APIRequestContext): Promise<readonly Summary[]> {
  const answer = (await (await request.get("/runs")).json()) as { runs: Summary[] };
  return answer.runs;
}

/** Starts a verification of the first template, with a simulation when a preset is named. */
export async function startRun(request: APIRequestContext, preset?: string): Promise<string> {
  const meta = (await (await request.get("/meta")).json()) as {
    scenarios: Record<string, unknown>;
    workload_presets: Record<string, unknown>;
  };
  const answer = await request.post("/runs", {
    data: {
      problem: meta.scenarios[TEMPLATE],
      workload: preset ? meta.workload_presets[preset] : null,
    },
  });
  expect(answer.ok(), await answer.text()).toBe(true);
  return ((await answer.json()) as Summary).id;
}

/** A finished run with verified designs: one a test before made, or a new one. */
async function solvedRun(request: APIRequestContext, preset?: string): Promise<string> {
  const solved = async (): Promise<string | undefined> =>
    (await runs(request)).find((r) => r.outcome === "solutions" && (!preset || r.workload))?.id;
  const known = await solved();
  if (known) return known;
  await startRun(request, preset);
  await expect.poll(solved, { timeout: RUN_MS }).toBeTruthy();
  return (await solved()) ?? "";
}

export const finishedRun = (request: APIRequestContext): Promise<string> => solvedRun(request);

/** A finished run whose designs were simulated and compared. */
export const simulatedRun = (request: APIRequestContext): Promise<string> =>
  solvedRun(request, PRESET);

/** Waits until no run is queued or running: Keel verifies one at a time, so the next one
 * would wait for those the tests before started. */
export async function idle(request: APIRequestContext): Promise<void> {
  const busy = async (): Promise<number> =>
    (await runs(request)).filter((r) => ["queued", "running"].includes(r.status)).length;
  await expect.poll(busy, { timeout: RUN_MS }).toBe(0);
}
