// Screen 2 against what Keel wrote: each counterexample shows the steps of its export, in
// order and in its actors' columns (A1; tests/sketch_report.rs checks that the report's
// exports are those of `--export`), the chosen step's panel shows the code its kind
// cites, and the steps are walked, and a citation reached, with the keyboard alone (A3).
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { renderToStaticMarkup } from "react-dom/server";
import { cexPath, matrixPath } from "@/app/nav";
import { WIDE_QUERY } from "@/hooks/use-media-query";
import { indexReport, verdictKind } from "@/report/model";
import { changesOf, sequence } from "@/report/sequence";
import { ANNOTATION, FIXTURE_REPORTS, fixtureReport, renderApp } from "@/test/app";
import { tabUntil } from "@/test/keys";
import { SequenceDiagram } from "./sequence-diagram";

const noop = (): void => undefined;

/** Matches a text, or an accessible name, that starts with a prefix. */
const startsWith =
  (prefix: string) =>
  (text: string): boolean =>
    text.startsWith(prefix);

/** Makes the window wide (the sequence and the step's panel side by side) or narrow. */
function screenWidth(wide: boolean): void {
  vi.spyOn(window, "matchMedia").mockImplementation((query: string): MediaQueryList => ({
    matches: wide && query === WIDE_QUERY,
    media: query,
    onchange: null,
    addEventListener: noop,
    removeEventListener: noop,
    addListener: noop,
    removeListener: noop,
    dispatchEvent: () => false,
  }));
}

afterEach(() => vi.restoreAllMocks());

const AS_BUILT_CRASH = cexPath("presence-1", "separate+loaded", "conv/crash");
const CYCLE = { design: "separate+loaded+excl", scenario: "conv/none", set: "none" } as const;

describe.each(FIXTURE_REPORTS)("the counterexamples of %s (A1)", (id) => {
  it("show the steps of each export, in order, each in its actor's column", () => {
    const ix = indexReport(fixtureReport(id));
    ix.report.counterexamples.forEach((cx) => {
      const seq = sequence(ix, cx, []);
      // Static markup: the same elements, without the cost of mounting 300 diagrams.
      const container = document.createElement("div");
      container.innerHTML = renderToStaticMarkup(
        <SequenceDiagram
          seq={seq}
          selected={1}
          onSelect={noop}
          onActivate={noop}
          onEscape={noop}
          cycleOpen
          onCycleOpenChange={noop}
        />,
      );
      const shown = [...container.querySelectorAll("li")].map((li) => {
        const cells = [...li.children];
        const column = cells.findIndex((c) => c.querySelector("button")) - 1;
        return {
          actor: cx.export.actors[column],
          text: li.querySelector("[data-step-text]")?.textContent,
        };
      });
      const steps = [...cx.export.steps, ...(cx.export.cycle ?? [])];
      expect(shown, cx.id).toEqual(steps.map((s) => ({ actor: s.actor, text: s.text })));
    });
  });
});

describe("a step's changes", () => {
  it("are the fields whose value differs from the step before", () => {
    const before = [
      { name: "row", value: "offline" },
      { name: "connected", value: "c1" },
    ];
    const after = [
      { name: "row", value: "online" },
      { name: "connected", value: "c1" },
    ];
    expect(changesOf(before, after)).toEqual([{ name: "row", before: "offline", after: "online" }]);
    expect(changesOf(undefined, after)).toEqual([]);
  });
});

describe("the counterexample screen", () => {
  it("names the property, the verdict, the design, the scenario and the values", async () => {
    screenWidth(true);
    renderApp(AS_BUILT_CRASH);
    const title = await screen.findByRole("heading", { level: 1 });
    expect(title).toHaveTextContent("Counterexample to converge: separate+loaded · conv/crash");
    const ix = indexReport(fixtureReport("presence-1"));
    const statement = ix.report.properties.find((p) => p.name === "converge")?.statement ?? "";
    expect(screen.getByText(statement)).toBeInTheDocument();
    expect(screen.getByText("Fails: counterexample of 6 steps")).toBeInTheDocument();
    expect(screen.getByText(startsWith("Ends with row "))).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Kinds of step with no source" })).toBeVisible();
    expect(screen.getByText("fault.crash")).toBeInTheDocument();
  });

  it("shows the chosen step's state and the code its kind cites", async () => {
    screenWidth(true);
    renderApp(`${AS_BUILT_CRASH}?step=4`);
    const panel = await screen.findByRole("region", { name: "Step 4 of 6" });
    expect(within(panel).getByText("c1 open handler saves online")).toBeInTheDocument();
    const code = await within(panel).findByRole("region", {
      name: startsWith("Code of src/hub.ts"),
    });
    const cited = code.querySelectorAll("[data-cited]");
    expect(cited.length).toBeGreaterThan(0);
    const changed = panel.querySelectorAll("tr[data-changed]");
    expect([...changed].map((r) => r.querySelector("th")?.textContent)).toEqual(["row"]);
  });

  it("moves from step to step with the arrows and the buttons", async () => {
    screenWidth(true);
    const user = userEvent.setup();
    const app = renderApp(AS_BUILT_CRASH);
    await screen.findByRole("region", { name: "Step 1 of 6" });
    const first = document.querySelector<HTMLElement>('[data-step="1"]');
    first?.focus();
    await user.keyboard("{ArrowDown}{ArrowDown}");
    await screen.findByRole("region", { name: "Step 3 of 6" });
    expect(document.activeElement).toHaveAttribute("data-step", "3");
    await user.keyboard("{End}");
    await screen.findByRole("region", { name: "Step 6 of 6" });
    await user.click(screen.getByRole("button", { name: "Previous step" }));
    await screen.findByRole("region", { name: "Step 5 of 6" });
    expect(app.path()).toBe(AS_BUILT_CRASH);
  });

  it("returns to the matrix on Escape, its cell focused", async () => {
    screenWidth(true);
    const user = userEvent.setup();
    const app = renderApp(AS_BUILT_CRASH);
    await screen.findByRole("region", { name: "Step 1 of 6" });
    document.querySelector<HTMLElement>('[data-step="1"]')?.focus();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(app.path()).toBe(matrixPath("presence-1")));
    await waitFor(() =>
      expect(document.activeElement).toHaveAttribute("data-scenario", "conv/crash"),
    );
    expect(document.activeElement).toHaveAttribute("data-design", "separate+loaded");
  });

  it("shows the analyst's note as theirs", async () => {
    screenWidth(true);
    renderApp(`${cexPath("presence-1", ANNOTATION.design, ANNOTATION.scenario)}?step=3`);
    const note = await screen.findByRole("complementary", { name: "Analyst's note" });
    expect(note).toHaveTextContent(ANNOTATION.text);
    expect(note).toHaveTextContent(ANNOTATION.author ?? "");
    const step = document.querySelector('[data-step="3"]');
    expect(step).toHaveTextContent("Annotated by the analyst");
  });

  it("folds the cycle that repeats forever", async () => {
    screenWidth(true);
    const user = userEvent.setup();
    renderApp(`${cexPath("presence-2", CYCLE.design, CYCLE.scenario, CYCLE.set)}`);
    const fold = await screen.findByRole("button", {
      name: startsWith("Repeating forever: 2 steps"),
    });
    expect(document.querySelector('[data-step="15"]')).toHaveTextContent("Step repeating forever");
    await user.click(fold);
    expect(document.querySelector('[data-step="15"]')).toBeNull();
    expect(screen.getByText(startsWith("Repeats forever with"))).toBeInTheDocument();
  });

  it("copies the trace as Markdown, with the characters of section 4 and the citations", async () => {
    screenWidth(true);
    const user = userEvent.setup();
    const writeText = vi.fn(async (): Promise<void> => undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    renderApp(AS_BUILT_CRASH);
    await user.click(await screen.findByRole("button", { name: "Copy as Markdown" }));
    await screen.findByRole("button", { name: "Copied" });
    const text = String(writeText.mock.calls.at(0)?.at(0) ?? "");
    expect(text).toContain("# Counterexample to converge: separate+loaded · conv/crash");
    expect(text).toContain("- ✗ Fails: counterexample of 6 steps");
    expect(text).toContain("1. ● c1 client: c1 opens [src/client.ts:10]");
    expect(text).toContain("◆ c1 open handler");
    expect(text).toContain("⚡");
    expect(text).toContain("## Kinds of step with no source");
  });

  it("opens the step's panel in a sheet on a narrow screen", async () => {
    screenWidth(false);
    const user = userEvent.setup();
    renderApp(AS_BUILT_CRASH);
    const step = await screen.findByText("c1 open handler saves online");
    await user.click(step);
    const sheet = await screen.findByRole("dialog", { name: "Step 4 of 6" });
    expect(
      await within(sheet).findByRole("region", { name: startsWith("Code of src/hub.ts") }),
    ).toBeVisible();
  });

  it("offers each set of values the cell fails under", async () => {
    screenWidth(true);
    const user = userEvent.setup();
    const app = renderApp(AS_BUILT_CRASH);
    await screen.findByRole("heading", { level: 1 });
    const group = screen.getByRole("radiogroup", { name: startsWith("Counterexample under") });
    const sets = within(group).getAllByRole("radio");
    expect(sets).toHaveLength(fixtureReport("presence-1").sets.length);
    const second = fixtureReport("presence-1").sets[1]?.label ?? "";
    await user.click(sets[1] ?? group);
    expect(app.path()).toBe(AS_BUILT_CRASH);
    // The screen draws the counterexample of the set chosen: its radio is the checked one.
    await waitFor(() =>
      expect(screen.getByRole("radio", { checked: true })).toHaveTextContent(second),
    );
  });
});

describe("the list of counterexamples", () => {
  it("lists every cell that fails under a set in play", async () => {
    renderApp("/d/presence-1/cex");
    await screen.findByRole("heading", { name: "Counterexamples" });
    const ix = indexReport(fixtureReport("presence-1"));
    const failing = [...ix.cells.values()].filter((c) =>
      c.each.some((e) => e.cell.verdict === "FAILS"),
    );
    expect(screen.getByText(`${failing.length} of ${failing.length} cells`)).toBeInTheDocument();
    const conditional = failing.filter((c) => verdictKind(c.verdict) === "conditional");
    expect(screen.queryAllByText(startsWith("Depends on:"))).toHaveLength(conditional.length);
  });
});

describe("the keyboard alone (A3, up to the citation)", () => {
  it("goes from the dossiers to a failing cell, its steps and the code a step cites", async () => {
    screenWidth(true);
    const user = userEvent.setup();
    const app = renderApp("/");
    await screen.findByRole("link", { name: "Presence, 1 connection (demo)" });
    await tabUntil(user, (el) => el.textContent === "Presence, 1 connection (demo)");
    await user.keyboard("{Enter}");
    await screen.findByRole("grid");
    await tabUntil(user, (el) => el instanceof HTMLElement && el.dataset.verdict !== undefined);
    // The as-built row fails under conv/crash, its third column: two steps right.
    await user.keyboard("{ArrowRight}{ArrowRight}{Enter}");
    await waitFor(() => expect(app.path()).toBe(AS_BUILT_CRASH));

    await tabUntil(user, (el) => el instanceof HTMLElement && el.dataset.step !== undefined);
    expect(document.activeElement).toHaveAttribute("data-step", "1");
    await user.keyboard("{ArrowDown}{ArrowDown}{ArrowDown}");
    expect(document.activeElement).toHaveAttribute("data-step", "4");
    await user.keyboard("{Enter}");
    expect(document.activeElement).toHaveTextContent("Step 4 of 6");

    await tabUntil(
      user,
      (el) => el.getAttribute("role") === "region" && startsWith("Code of ")(el.ariaLabel ?? ""),
    );
    const code = document.activeElement as HTMLElement; // reached by the loop above
    expect(code.querySelector("[data-cited]")).not.toBeNull();
  });
});
