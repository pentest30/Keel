// Screen 3 against what Keel wrote (A2): under each set of values, the matrix shown is the
// table of the CLI's text output for the same values, and the cells outlined, and their
// count, are those where that table differs from the reference's. The hypotheses' cards,
// the switch of the changed rows and the dependence of the recommendation follow.
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { en } from "@/messages/en";
import { verdictKind } from "@/report/model";
import {
  FIXTURE_REPORTS,
  type FixtureReport,
  fixtureReport,
  fixtureText,
  OLDER_REPORT,
  RECOMMENDED,
  renderApp,
} from "@/test/app";
import {
  type Cells,
  at,
  changedCells,
  differing,
  headerValues,
  shownCells,
  textTables,
} from "@/test/tables";

interface SetTable {
  readonly id: string;
  readonly cells: Cells;
}

/** The CLI's table of each set of values of a report, found by the values its header gives. */
function setTables(id: FixtureReport): SetTable[] {
  const report = fixtureReport(id);
  const keys = report.hypotheses.map((h) => h.key);
  return textTables(fixtureText(`${id}.tables.txt`)).flatMap((t): SetTable[] => {
    const values = headerValues(t.header, keys);
    const set = values
      ? report.sets.find((s) => keys.every((k) => s.values[k] === values[k]))
      : undefined;
    return set ? [{ id: set.id, cells: t.cells }] : [];
  });
}

/** The set the others are compared with: the reference, or the first set when no source
 * settles the hypotheses. */
function baseOf(id: FixtureReport): string {
  const report = fixtureReport(id);
  return report.reference ?? report.sets[0]?.id ?? "";
}

async function openHypotheses(id: FixtureReport, set?: string): Promise<void> {
  const query = set ? `?set=${encodeURIComponent(set)}` : "";
  renderApp(`/d/${id}/hypotheses${query}`);
  await screen.findByRole("heading", { level: 1, name: "Hypotheses" });
  await screen.findByRole("grid");
}

describe.each(FIXTURE_REPORTS)("the hypotheses of %s (A2)", (id) => {
  it("finds in the text output a table for each set of values", () => {
    const found = setTables(id)
      .map((t) => t.id)
      .sort();
    expect(found).toEqual(
      fixtureReport(id)
        .sets.map((s) => s.id)
        .sort(),
    );
  });

  it("shows under each set the table of the CLI, and outlines the cells that differ", async () => {
    const tables = setTables(id);
    const base = tables.find((t) => t.id === baseOf(id));
    expect(base).toBeDefined();
    const user = userEvent.setup();
    await openHypotheses(id, tables[0]?.id);
    const sets = screen.getByRole("radiogroup", { name: "Sets of values explored" });
    await tables.reduce(async (before, t) => {
      await before;
      const label = fixtureReport(id).sets.find((s) => s.id === t.id)?.label ?? "";
      await user.click(
        within(sets).getByRole("radio", { name: (n) => n.startsWith(`${label} (`) }),
      );
      expect(shownCells()).toEqual(t.cells);
      const expected = differing(base?.cells ?? new Map(), t.cells).sort();
      expect(changedCells().sort()).toEqual(expected);
      const count = document.querySelector<HTMLElement>("[data-changes]");
      expect(count?.dataset.changes ?? "0").toBe(String(expected.length));
    }, Promise.resolve());
  });

  it("shows the combined matrix as the report's combined verdicts", async () => {
    await openHypotheses(id, "combined");
    const expected = new Map(
      fixtureReport(id).combined.map((c) => [at(c.design, c.scenario), verdictKind(c.verdict)]),
    );
    expect(shownCells()).toEqual(expected);
  });

  it("shows only the rows that change, with the switch", async () => {
    const tables = setTables(id);
    const other = tables.find((t) => t.id !== baseOf(id));
    const base = tables.find((t) => t.id === baseOf(id));
    const designs = new Set(
      differing(base?.cells ?? new Map(), other?.cells ?? new Map()).map((k) => k.split(" | ")[0]),
    );
    const user = userEvent.setup();
    await openHypotheses(id, other?.id);
    await user.click(screen.getByRole("switch", { name: "Only the rows that change" }));
    const rows = new Set([...shownCells().keys()].map((k) => k.split(" | ")[0]));
    expect(rows).toEqual(designs);
    const list = screen.queryByRole("list", { name: "Designs whose verdicts change" });
    const listed = list
      ? within(list)
          .getAllByRole("link")
          .map((a) => a.textContent)
      : [];
    expect(new Set(listed)).toEqual(designs);
  });

  it("gives each hypothesis a card with its statement, its state and its citations", async () => {
    await openHypotheses(id);
    fixtureReport(id).hypotheses.forEach((h) => {
      const card = document.querySelector<HTMLElement>(`[data-hypothesis="${h.key}"]`);
      expect(card).not.toBeNull();
      const inCard = within(card ?? document.body);
      expect(inCard.getByText(h.statement)).toBeInTheDocument();
      const cites = fixtureReport(id).citations.filter((c) => h.citations.includes(c.id));
      cites.forEach((c) => expect(inCard.getByText(c.text)).toBeInTheDocument());
      if (!cites.length) {
        expect(inCard.getByText(en.hypotheses.noCitation)).toBeInTheDocument();
      }
      h.implies.forEach((k) => expect(inCard.getByText(k)).toBeInTheDocument());
    });
  });

  it("says whether the recommended design's verdicts change with the set, as the CLI's tables do", async () => {
    await openHypotheses(id);
    const tables = setTables(id);
    const scenarios = fixtureReport(id).scenarios.map((s) => s.name);
    const changing = scenarios.filter(
      (s) => new Set(tables.map((t) => t.cells.get(at(RECOMMENDED, s)))).size > 1,
    );
    const item = document.querySelector<HTMLElement>(`[data-recommended="${RECOMMENDED}"]`);
    expect(item?.dataset.dependent).toBe(String(changing.length));
  });
});

describe("a report other than the dossier's latest", () => {
  const older = `report=${OLDER_REPORT}`;

  it("stays chosen in the trail, the matrix link and the palette", async () => {
    const app = renderApp(`/d/presence-2/hypotheses?${older}`);
    await screen.findByRole("heading", { level: 1, name: "Hypotheses" });
    const trail = screen.getByRole("navigation", { name: "breadcrumb" });
    const dossier = await within(trail).findByRole("link", {
      name: "Presence, 2 connections (demo)",
    });
    expect(dossier.getAttribute("href")).toBe(`/d/presence-2/matrix?${older}`);
    const matrices = screen.getAllByRole("link", { name: en.matrix.title });
    expect(matrices.map((a) => a.getAttribute("href"))).toEqual(
      matrices.map(() => `/d/presence-2/matrix?${older}`),
    );

    const user = userEvent.setup();
    await user.keyboard("{Control>}k{/Control}");
    const palette = await screen.findByRole("dialog");
    await user.click(within(palette).getByRole("option", { name: en.matrix.title }));
    await waitFor(() => expect(app.url()).toBe(`/d/presence-2/matrix?${older}`));
  });
});
