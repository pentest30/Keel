// The first screen: the dossiers and the runs, side by side (D14), and the ways to a run from
// the sidebar and the palette. The runs are those Keel recorded (tests/fixtures/run).
import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { problemText } from "@/messages/problem";
import { runsText } from "@/messages/runs";
import type { RunSummary } from "@/runs/types";
import { type Answer, contains, ok, renderApp, startsWith } from "@/test/app";
import { recordedRuns } from "@/test/runs";

const noDossiers: Answer = (_, url) =>
  url === "/api/dossiers" ? ok({ configured: false, dossiers: [] }) : undefined;

const SECTION_LEVEL = 2;

const sectionTitles = (): (string | null)[] =>
  screen.getAllByRole("heading", { level: SECTION_LEVEL }).map((h) => h.textContent);

async function runRow(id: string): Promise<HTMLElement> {
  const link = await screen.findByRole("link", { name: startsWith(id) });
  const row = link.closest("tr");
  if (!row) throw new Error(`no row for ${id}`);
  return row;
}

const bundleText = (r: RunSummary): string => {
  if (!r.reproduction) return "";
  return r.reproduction.identical ? runsText.identical : runsText.differs;
};

/** What the row of a run says after its id, up to its date. */
const cellsOf = (r: RunSummary): string[] => [
  r.name,
  r.workload ?? runsText.noWorkload,
  `${runsText.statusOf[r.status]}${r.partial ? runsText.partial : ""}`,
  r.outcome ? runsText.outcomeOf[r.outcome] : "",
  r.decision ?? "",
  bundleText(r),
];

describe("the first screen", () => {
  it("lists every run with its status, outcome, decision and bundle", async () => {
    renderApp("/");
    await runRow("run-00001");
    const rows = [
      ...screen.getByRole("table", { name: runsText.title }).querySelectorAll("tbody tr"),
    ];
    const shown = rows.map((row) => [...row.children].map((c) => c.textContent).slice(0, -1));
    expect(shown).toEqual(recordedRuns().map((r) => [r.id, ...cellsOf(r)]));
  });

  it("opens a run's candidates", async () => {
    const user = userEvent.setup();
    const app = renderApp("/");
    await user.click(within(await runRow("run-00005")).getByRole("link"));
    expect(app.path()).toBe("/r/run-00005/candidates");
  });

  it("puts the dossiers first when Keel serves some", async () => {
    renderApp("/");
    await screen.findByRole("link", { name: "Presence, 1 connection (demo)" });
    expect(sectionTitles()).toEqual(["Dossiers", "Runs"]);
  });

  it("puts the runs first when Keel serves no dossier, and says how to serve some", async () => {
    renderApp("/", noDossiers);
    await runRow("run-00001");
    expect(sectionTitles()).toEqual(["Runs", "Dossiers"]);
    expect(screen.getByText(contains("keel serve --dossiers"))).toBeInTheDocument();
  });

  it("says that there is no run yet, and how to start one", async () => {
    renderApp("/", (_, url) => (url === "/runs" ? ok({ runs: [] }) : undefined));
    expect(await screen.findByText(runsText.none)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: problemText.new })).toHaveAttribute("href", "/r/new");
  });
});

describe("the ways to a run", () => {
  it("offers the runs in the sidebar's switcher", async () => {
    const user = userEvent.setup();
    const app = renderApp("/d/presence-1/matrix");
    await user.click(await screen.findByRole("button", { name: contains("Switch") }));
    await user.click(await screen.findByRole("menuitem", { name: contains("run-00004") }));
    expect(app.path()).toBe("/r/run-00004/candidates");
  });

  it("offers the runs in the palette", async () => {
    const user = userEvent.setup();
    const app = renderApp("/");
    await runRow("run-00001");
    await user.keyboard("{Control>}k{/Control}");
    await user.click(await screen.findByRole("option", { name: contains("run-00006") }));
    expect(app.path()).toBe("/r/run-00006/candidates");
  });
});
