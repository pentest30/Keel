// The journeys, accessibility and network tests, run against the real binary (`keel serve`
// with the interface embedded) on the demo dossiers. The browser is Playwright's Chromium;
// PLAYWRIGHT_CHANNEL picks an installed one instead (msedge, chrome).
import { defineConfig } from "@playwright/test";

const PORT = process.env.KEEL_E2E_PORT ?? "4317";
/** The first test that needs a run waits for one to finish (e2e/runs.ts). */
const TEST_MS = 120_000;
const SERVER_MS = 120_000;
const ON_CI = Boolean(process.env.CI);

export default defineConfig({
  testDir: "e2e",
  workers: 1,
  forbidOnly: ON_CI,
  reporter: ON_CI ? [["github"], ["list"]] : "list",
  timeout: TEST_MS,
  use: {
    baseURL: `http://127.0.0.1:${PORT}`,
    channel: process.env.PLAYWRIGHT_CHANNEL || undefined,
    trace: "retain-on-failure",
  },
  webServer: {
    command: "node e2e/serve.mjs",
    url: `http://127.0.0.1:${PORT}/`,
    reuseExistingServer: false,
    timeout: SERVER_MS,
    env: { KEEL_E2E_PORT: PORT },
  },
});
