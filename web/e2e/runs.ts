// Runs for the tests, started through the API of the binary under test.
import { type APIRequestContext, expect } from "@playwright/test";

const TEMPLATE = "db-first";
/** A verification takes seconds here, and longer on a small machine. */
const RUN_MS = 90_000;

interface Summary {
  readonly id: string;
  readonly status: string;
  readonly outcome: string | null;
}

async function runs(request: APIRequestContext): Promise<readonly Summary[]> {
  const answer = (await (await request.get("/runs")).json()) as { runs: Summary[] };
  return answer.runs;
}

/** Starts a verification of the first template, without a simulation. */
export async function startRun(request: APIRequestContext): Promise<string> {
  const meta = (await (await request.get("/meta")).json()) as {
    scenarios: Record<string, unknown>;
  };
  const answer = await request.post("/runs", { data: { problem: meta.scenarios[TEMPLATE] } });
  expect(answer.ok(), await answer.text()).toBe(true);
  return ((await answer.json()) as Summary).id;
}

/** A finished run with verified designs: one a test before made, or a new one. */
export async function finishedRun(request: APIRequestContext): Promise<string> {
  const solved = async (): Promise<string | undefined> =>
    (await runs(request)).find((r) => r.outcome === "solutions")?.id;
  const known = await solved();
  if (known) return known;
  await startRun(request);
  await expect.poll(solved, { timeout: RUN_MS }).toBeTruthy();
  return (await solved()) ?? "";
}
