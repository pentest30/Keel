// The journeys in the real binary: from the dossiers to the code a step cites with the
// keyboard alone (A3); every overlay opened under the Content-Security-Policy; a deep link;
// the previous interface under /classic/ (A6); no request off the origin anywhere (A5); a
// run, from the list to one of its candidates, and its cancellation; a new run, the same run
// again and the import of its bundle, with the inputs the previous interface sends (A14).
import { expect, foreign, tabUntil, test } from "./fixtures";
import { finishedRun, idle, sentBy, startRun, templates } from "./runs";

const AS_BUILT_CRASH = "/d/presence-1/cex/separate%2Bloaded/conv%2Fcrash";
const ANNOTATED = "/d/presence-1/cex/separate%2Bloaded/manual";
const NARROW_WIDTH = 760;
const NARROW_HEIGHT = 900;
/** Keel enumerates the designs again to verify one: seconds here, more on a busy machine. */
const VERIFY_MS = 60_000;
/** The views of a run still in the previous interface, and what shows that each is there. */
const CLASSIC_VIEWS = [
  { view: "Simulation", shows: "No simulation results." },
  { view: "Decision", shows: "Download ADR (Markdown)" },
] as const;

test("goes from the dossiers to the code a step cites, with the keyboard alone (A3)", async ({
  page,
}) => {
  await page.goto("/");
  await page.getByRole("link", { name: "Presence, 1 connection (demo)" }).waitFor();
  await tabUntil(page, 'a[href="/d/presence-1/matrix"]');
  await page.keyboard.press("Enter");
  await page.getByRole("grid").waitFor();
  await tabUntil(page, "[data-verdict]");
  // The as-built row fails under conv/crash, its third column: two steps right.
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL((url) => url.pathname === AS_BUILT_CRASH);

  await tabUntil(page, "[data-step]");
  await expect(page.locator(":focus")).toHaveAttribute("data-step", "1");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowDown");
  await expect(page.locator(":focus")).toHaveAttribute("data-step", "4");
  await page.keyboard.press("Enter");
  await expect(page.locator(":focus")).toHaveText("Step 4 of 6");

  await tabUntil(page, '[role="region"][aria-label^="Code of "]');
  await expect(page.locator(":focus [data-cited]").first()).toBeVisible();
});

test("opens the palette, the popovers, the hover cards, the tooltips and the sheet under the CSP", async ({
  page,
}) => {
  await page.goto("/d/presence-2/matrix");
  await page.getByRole("grid").waitFor();

  await page.keyboard.press("Control+k");
  await expect(page.getByRole("dialog")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog")).toBeHidden();

  await page.locator('button[data-verdict="holds"]').first().click();
  await expect(page.getByRole("dialog")).toBeVisible();
  await page.keyboard.press("Escape");

  // A hover card opens on focus as on hover; focus does not depend on where the pointer was.
  await page.getByRole("button", { name: "heartbeat_write_before_close" }).first().focus();
  await expect(page.getByText("Supported by the sources · assumed").first()).toBeVisible();

  await page.locator('a[data-verdict="fails"]').first().hover();
  await expect(page.getByRole("tooltip").first()).toBeVisible();

  await page.setViewportSize({ width: NARROW_WIDTH, height: NARROW_HEIGHT });
  await page.goto(`${ANNOTATED}?set=none`);
  await page.locator('[data-step="3"]').click();
  await expect(page.getByRole("dialog")).toBeVisible();
  await expect(
    page.getByRole("dialog").getByRole("complementary", { name: "Analyst's note" }),
  ).toBeVisible();
});

test("renders the interface at a deep link", async ({ page }) => {
  await page.goto("/d/presence-2/hypotheses?set=combined");
  await expect(page.getByRole("heading", { level: 1, name: "Hypotheses" })).toBeVisible();
  await expect(page.getByRole("radio", { name: "Combined", exact: false })).toBeChecked();
});

test("goes from the runs to a candidate's counterexample, with the keyboard alone (A17)", async ({
  page,
  request,
}) => {
  const run = await finishedRun(request);
  await page.goto("/");
  await tabUntil(page, `a[href="/r/${run}/candidates"]`);
  await page.keyboard.press("Enter");
  await expect(page.getByRole("heading", { name: "Verified designs found" })).toBeVisible();
  await page.getByRole("combobox", { name: "Verdict" }).selectOption("REJECTED");
  await page.getByRole("searchbox").fill("LIV-01");
  await expect(page).toHaveURL((url) => url.search === "?verdict=REJECTED&q=LIV-01");
  await page.getByRole("searchbox").focus();
  await tabUntil(page, "tbody th a");
  const candidate = await page.locator(":focus").textContent();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL((url) => url.pathname.startsWith(`/r/${run}/candidates/`));
  await expect(page.getByRole("table", { name: "Counterexample to LIV-01" })).toBeVisible({
    timeout: VERIFY_MS,
  });
  await expect(page.getByText(candidate ?? "", { exact: true }).last()).toBeVisible();
  await page.goBack();
  await expect(page.getByRole("searchbox")).toHaveValue("LIV-01");
});

test("cancels a run that waits for its turn", async ({ page, request }) => {
  const before = [await startRun(request), await startRun(request)];
  const waiting = await startRun(request);
  await page.goto(`/r/${waiting}/candidates`);
  await page.getByRole("button", { name: "Cancel the run" }).click();
  await expect(page.locator('[data-run-status="cancelled"]')).toBeVisible();
  await expect(page.getByText("cancelled before it started")).toBeVisible();
  await Promise.all(before.map((id) => request.post(`/runs/${id}/cancel`)));
  await idle(request);
});

test("starts a run from a template, without a simulation, with the keyboard alone (A14)", async ({
  page,
}) => {
  await page.goto("/");
  await tabUntil(page, 'a[href="/r/new"]');
  await page.keyboard.press("Enter");
  await page.getByRole("heading", { level: 1, name: "New run" }).waitFor();
  await page.getByLabel("Name", { exact: true }).focus();
  await page.keyboard.type(" again");
  await page.getByLabel("Preset").focus();
  await page.keyboard.press("Home");
  await expect(page.getByText("no design is simulated")).toBeVisible();
  await page.getByRole("button", { name: "Validate the problem" }).focus();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("table", { name: "The problem is valid" })).toBeVisible();
  await page.getByRole("button", { name: "Start the run" }).focus();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL((url) => url.pathname.endsWith("/candidates"));
  await expect(page.getByRole("region", { name: "Run", exact: true })).toContainText("again");
  await expect(page.getByRole("heading", { name: "Verified designs found" })).toBeVisible({
    timeout: VERIFY_MS,
  });
});

test("runs the inputs of a run again under the same input hash (A14)", async ({
  page,
  request,
}) => {
  const run = await finishedRun(request);
  const { input_hash } = (await (await request.get(`/runs/${run}`)).json()) as {
    input_hash: string;
  };
  await page.goto(`/r/${run}/problem`);
  await page.getByRole("button", { name: "Run again with these inputs" }).click();
  await expect(page).toHaveURL((url) => url.pathname.endsWith("/candidates"));
  await expect(page).not.toHaveURL((url) => url.pathname.includes(run));
  await expect(page.getByRole("region", { name: "Run", exact: true })).toContainText(input_hash);
});

test("imports the bundle of a run, and finds the results identical", async ({ page, request }) => {
  test.slow();
  const run = await finishedRun(request);
  await idle(request);
  const buffer = await (await request.get(`/runs/${run}/export?format=json`)).body();
  await page.goto("/");
  const chooser = page.waitForEvent("filechooser");
  await page.getByRole("button", { name: "Import bundle" }).click();
  await (await chooser).setFiles({ name: "bundle.json", mimeType: "application/json", buffer });
  const header = page.getByRole("region", { name: "Run", exact: true });
  await expect(header).toContainText("Reproduction of a bundle");
  await expect(header.getByText("Identical", { exact: true })).toBeVisible({ timeout: VERIFY_MS });
});

test("sends what the previous interface sends, for every template (A14)", async ({
  page,
  request,
}) => {
  const run = await finishedRun(request);
  await (
    await templates(request)
  ).reduce(async (before, template) => {
    await before;
    const classic = await sentBy(page, run, async () => {
      await page.goto("/classic/#/problem");
      await page.reload();
      await page.locator("main select").first().selectOption(template);
      await page.getByRole("button", { name: "Synthesize, verify & simulate" }).click();
    });
    const now = await sentBy(page, run, async () => {
      await page.goto(`/r/new?template=${template}`);
      await page.getByRole("button", { name: "Start the run" }).click();
    });
    expect(classic).toHaveProperty("problem.name");
    expect(now, template).toEqual(classic);
  }, Promise.resolve());
});

test("keeps the previous interface under /classic/, linked from the new one (A6)", async ({
  page,
  request,
}) => {
  await page.goto("/");
  await page.getByRole("link", { name: "Previous interface", exact: true }).click();
  await expect(page).toHaveURL((url) => url.pathname === "/classic/");
  await expect(page.locator("#new-run")).toBeVisible();
  await expect(page.locator("#engine-version")).not.toBeEmpty();

  // A run's views that this interface does not have open there at the same run.
  const run = await finishedRun(request);
  await CLASSIC_VIEWS.reduce(async (before, { view, shows }) => {
    await before;
    await page.goto(`/r/${run}/candidates`);
    await page.getByRole("link", { name: `${view} (previous interface)` }).click();
    await expect(page).toHaveURL((url) => url.hash === `#/${view.toLowerCase()}/${run}`);
    await expect(page.locator("#run-bar")).toContainText(run);
    await expect(page.getByText(shows).first()).toBeVisible();
  }, Promise.resolve());
});

test("makes no request off the origin, through every screen and the download (A5)", async ({
  page,
  request,
  watched,
  baseURL,
}) => {
  await page.goto(`/r/${await finishedRun(request)}/candidates`);
  await page.locator("tbody th a").first().click();
  await page.getByRole("table", { name: "Properties" }).waitFor();
  await page.goto("/");
  await page.getByRole("link", { name: "Presence, 2 connections (demo)" }).click();
  await page.getByRole("grid").waitFor();
  await page.locator('a[data-verdict="fails"]').first().click();
  await page.locator('[data-step="2"]').click();
  await page.locator("[data-cited]").first().waitFor();
  const download = page.waitForEvent("download");
  await page.getByRole("button", { name: "Download the JSON export" }).click();
  await download;
  await page.getByRole("link", { name: "Hypotheses" }).first().click();
  await page.getByRole("radio", { name: "Combined", exact: false }).click();
  await page.getByRole("link", { name: "Counterexamples" }).first().click();
  await page.getByRole("table").waitFor();
  await page.goto("/classic/");
  await page.locator("#new-run").waitFor();

  expect(watched.requests.length).toBeGreaterThan(0);
  expect(foreign(watched.requests, new URL(baseURL ?? "").origin)).toEqual([]);
});
