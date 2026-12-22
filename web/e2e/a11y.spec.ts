// axe-core on every screen, in the light theme and the dark one (A4, A17): no violation of
// WCAG 2.1 A and AA. Each screen is checked once its content is there (the matrix, the
// code a step cites, the hypotheses' citations, a run's candidates and its charts), what folds unfolded.
import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "./fixtures";
import { simulatedRun } from "./runs";

const WCAG = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"];
const THEMES = ["light", "dark"] as const;

interface ScreenCase {
  readonly name: string;
  /** Its address, given a finished run whose designs were simulated. */
  readonly path: (run: string) => string;
  /** What shows that the screen has its content. */
  readonly ready: string;
}

const SCREENS: readonly ScreenCase[] = [
  { name: "the matrix", path: () => "/d/presence-2/matrix", ready: "[data-verdict]" },
  {
    name: "a counterexample",
    path: () => "/d/presence-2/cex/separate%2Bloaded/conv%2Fnone?step=3",
    ready: "[data-cited]",
  },
  { name: "the hypotheses", path: () => "/d/presence-2/hypotheses", ready: "[data-cited]" },
  { name: "the first screen", path: () => "/", ready: "[data-run-status]" },
  { name: "the form of a new run", path: () => "/r/new", ready: "tbody input" },
  { name: "the problem of a run", path: (run) => `/r/${run}/problem`, ready: "fieldset input" },
  {
    name: "the candidates of a run",
    path: (run) => `/r/${run}/candidates`,
    ready: "tbody th a",
  },
  {
    name: "a rejected candidate",
    path: (run) => `/r/${run}/candidates/dual-write-db-first`,
    ready: "tbody [data-engine-verdict]",
  },
  {
    name: "the simulation of a run",
    path: (run) => `/r/${run}/simulation`,
    ready: "path[data-series]",
  },
  {
    name: "the decision of a run",
    path: (run) => `/r/${run}/decision`,
    ready: "[data-option]",
  },
];

THEMES.forEach((theme) => {
  SCREENS.forEach((s) => {
    test(`finds no accessibility violation on ${s.name}, ${theme} theme (A4, A17)`, async ({
      page,
      request,
    }) => {
      await page.emulateMedia({ reducedMotion: "reduce" });
      await page.addInitScript((t) => globalThis.localStorage.setItem("keel-theme", t), theme);
      await page.goto(s.path(await simulatedRun(request)));
      await page.locator(s.ready).first().waitFor();
      await page.evaluate(() =>
        document.querySelectorAll("details").forEach((d) => d.toggleAttribute("open", true)),
      );
      const isDark = await page.evaluate(() => document.documentElement.classList.contains("dark"));
      expect(isDark).toBe(theme === "dark");
      const result = await new AxeBuilder({ page }).withTags(WCAG).analyze();
      const found = result.violations.map(
        (v) => `${v.id}: ${v.nodes.map((n) => n.html).join(", ")}`,
      );
      expect(found).toEqual([]);
    });
  });
});
