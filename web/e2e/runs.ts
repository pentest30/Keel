// Runs for the tests, started through the API of the binary under test.
import { type APIRequestContext, expect, type Page } from "@playwright/test";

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

/** The names of the templates Keel has. */
export async function templates(request: APIRequestContext): Promise<readonly string[]> {
  const meta = (await (await request.get("/meta")).json()) as { scenarios: object };
  return Object.keys(meta.scenarios);
}

const HTTP_ACCEPTED = 202;

/** What a page sends to start a run. It does not reach Keel: a run there answers for it. */
export async function sentBy(
  page: Page,
  run: string,
  start: () => Promise<void>,
): Promise<unknown> {
  const answer = (await runs(page.request)).find((r) => r.id === run);
  const starts = (url: URL): boolean => url.pathname === "/runs";
  await page.route(starts, async (route) =>
    route.request().method() === "POST"
      ? route.fulfill({ status: HTTP_ACCEPTED, json: answer })
      : route.fallback(),
  );
  const sent = page.waitForRequest((r) => r.method() === "POST" && starts(new URL(r.url())));
  await start();
  const body = (await sent).postDataJSON() as unknown;
  await page.unroute(starts);
  return body;
}
