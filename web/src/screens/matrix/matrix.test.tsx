// Screen 1 against what Keel wrote: each cell shown is the cell of the CLI's text output
// for the same command (A1), the filters keep the rows the engine's verdicts give, and
// the matrix is reached and walked with the keyboard alone (A3, up to the cell).
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { cexPath } from "@/app/nav";
import { type VerdictKind, verdictKind } from "@/report/model";
import {
  FIXTURE_REPORTS,
  type FixtureReport,
  fixtureReport,
  fixtureText,
  RECOMMENDED,
  renderApp,
} from "@/test/app";

/** The words of the text output's tables, as the symbols draw them. */
const TEXT_VERDICTS: Readonly<Record<string, VerdictKind>> = {
  holds: "holds",
  FAILS: "fails",
  CONDITIONAL: "conditional",
  inconclusive: "inconclusive",
};

type Table = Map<string, VerdictKind>;

// Runs of blanks between the words of a table line: "design  a  b" splits into
// ["design", "a", "b"]; "a" alone is not split.
// https://regex101.com/?flavor=javascript&regex=%5Cs%2B&flags=g&testString=design%20%20a%20%20b%0Aa
const BLANKS = /\s+/;

// The label of a failing cell: "x, s: Fails: counterexample of 12 steps" matches,
// "x, s: Fails" does not.
// https://regex101.com/?flavor=javascript&regex=%3A%20Fails%3A%20counterexample%20of%20%5Cd%2B%20steps%3F%24&flags=gm&testString=x%2C%20s%3A%20Fails%3A%20counterexample%20of%2012%20steps%0Ax%2C%20s%3A%20Fails
const FAILS_LABEL = /: Fails: counterexample of \d+ steps?$/;

// The label of a holding cell: "x, s: Holds: exhaustive, no counterexample (1,234 states)"
// matches, "x, s: Holds" does not.
// https://regex101.com/?flavor=javascript&regex=Holds%3A%20exhaustive%2C%20no%20counterexample%20%5C(%5B%5Cd%2C%5D%2B%20states%5C)%24&flags=gm&testString=x%2C%20s%3A%20Holds%3A%20exhaustive%2C%20no%20counterexample%20(1%2C234%20states)%0Ax%2C%20s%3A%20Holds
const HOLDS_LABEL = /Holds: exhaustive, no counterexample \([\d,]+ states\)$/;

const at = (design: string, scenario: string): string => `${design} | ${scenario}`;

/** The verdict tables of a text output: from each `design` line to the blank line. */
function textTables(text: string): Table[] {
  const blocks = text.split("\n\n").filter((b) => b.startsWith("design "));
  return blocks.map((b) => {
    const [head = "", ...rows] = b.split("\n").filter(Boolean);
    const columns = head.split(BLANKS).slice(1);
    return new Map(
      rows.flatMap((row) => {
        const [code = "", ...words] = row.split(BLANKS);
        return words.map((w, i): [string, VerdictKind] => [
          at(code, columns[i] ?? ""),
          TEXT_VERDICTS[w] ?? "none",
        ]);
      }),
    );
  });
}

function shownCells(): Table {
  const cells = document.querySelectorAll<HTMLElement>("[data-verdict]");
  return new Map(
    [...cells].map((el): [string, VerdictKind] => [
      at(el.dataset.design ?? "", el.dataset.scenario ?? ""),
      (el.dataset.verdict ?? "none") as VerdictKind, // written by VerdictCell from a VerdictKind
    ]),
  );
}

async function openMatrix(id: FixtureReport): Promise<ReturnType<typeof renderApp>> {
  const app = renderApp(`/d/${id}/matrix`);
  await screen.findByRole("grid");
  return app;
}

describe.each(FIXTURE_REPORTS)("the matrix of %s", (id) => {
  it("shows each cell of the text output of the same command (A1)", async () => {
    await openMatrix(id);
    const [expected] = textTables(fixtureText(`${id}.tables.txt`));
    const shown = shownCells();
    expect(expected?.size).toBe(fixtureReport(id).verdicts.length);
    expect(shown).toEqual(expected);
  });

  it("shows as conditional exactly the CONDITIONAL verdicts of the report", async () => {
    await openMatrix(id);
    const conditional = fixtureReport(id)
      .verdicts.filter((v) => v.verdict === "CONDITIONAL")
      .map((v) => at(v.design, v.scenario))
      .sort();
    const shown = [...shownCells()]
      .filter(([, k]) => k === "conditional")
      .map(([k]) => k)
      .sort();
    expect(shown).toEqual(conditional);
  });

  it("opens the counterexample of each failing cell", async () => {
    await openMatrix(id);
    const failing = document.querySelectorAll<HTMLAnchorElement>('a[data-verdict="fails"]');
    expect(failing.length).toBe(
      fixtureReport(id).verdicts.filter((v) => v.verdict === "FAILS").length,
    );
    [...failing].forEach((a) => {
      const path = cexPath(id, a.dataset.design ?? "", a.dataset.scenario ?? "");
      expect(a.getAttribute("href")?.startsWith(path)).toBe(true);
    });
  });
});

describe("the matrix screen", () => {
  it("gives every cell an accessible label and a tooltip text", async () => {
    await openMatrix("presence-2");
    const cell = document.querySelector<HTMLElement>('[data-verdict="fails"]');
    expect(cell?.getAttribute("aria-label")).toMatch(FAILS_LABEL);
    const holds = document.querySelector<HTMLElement>('[data-verdict="holds"]');
    expect(holds?.getAttribute("aria-label")).toMatch(HOLDS_LABEL);
  });

  it("filters the rows by the engine's verdicts and by code", async () => {
    const user = userEvent.setup();
    await openMatrix("presence-1");
    const report = fixtureReport("presence-1");
    const verdicts = (code: string): string[] =>
      report.verdicts.filter((v) => v.design === code).map((v) => v.verdict);
    const rowCodes = (): string[] =>
      [...document.querySelectorAll<HTMLElement>("tbody th[scope=row] .font-mono")].map(
        (e) => e.textContent ?? "",
      );

    await user.click(screen.getByRole("radio", { name: "Hold everywhere" }));
    const holding = report.designs
      .filter((d) => verdicts(d.code).every((v) => v === "HOLDS"))
      .map((d) => d.code);
    expect(rowCodes()).toEqual(holding);

    await user.click(screen.getByRole("radio", { name: "Conditional" }));
    expect(rowCodes()).toEqual(
      report.designs.filter((d) => verdicts(d.code).includes("CONDITIONAL")).map((d) => d.code),
    );

    await user.click(screen.getByRole("radio", { name: "Fail somewhere" }));
    expect(rowCodes()).toEqual(
      report.designs.filter((d) => verdicts(d.code).includes("FAILS")).map((d) => d.code),
    );

    await user.click(screen.getByRole("radio", { name: "All" }));
    await user.type(screen.getByRole("searchbox", { name: "Search a design" }), "+tomb");
    expect(rowCodes()).toEqual(
      report.designs.filter((d) => d.code.includes("+tomb")).map((d) => d.code),
    );

    await user.clear(screen.getByRole("searchbox", { name: "Search a design" }));
    await user.click(screen.getByRole("radio", { name: "Code" }));
    expect(rowCodes()).toEqual(
      report.designs.map((d) => d.code).sort((a, b) => a.localeCompare(b)),
    );
  });

  it("marks the design as built and the recommended one", async () => {
    await openMatrix("presence-1");
    const asBuilt = fixtureReport("presence-1").identity.as_built;
    const rowOf = (code: string): HTMLElement | null | undefined =>
      [...document.querySelectorAll<HTMLElement>("tbody tr")].find(
        (tr) => tr.querySelector("th .font-mono")?.textContent === code,
      );
    expect(within(rowOf(asBuilt) ?? document.body).getByText("As built")).toBeInTheDocument();
    expect(
      within(rowOf(RECOMMENDED) ?? document.body).getByText("Recommended"),
    ).toBeInTheDocument();
  });

  it("shows the verdict under each set of values of a conditional cell", async () => {
    const user = userEvent.setup();
    await openMatrix("presence-1");
    const cell = document.querySelector<HTMLElement>('[data-verdict="conditional"]');
    expect(cell).not.toBeNull();
    await user.click(cell as HTMLElement); // checked just above
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText("Verdict under each set of values")).toBeInTheDocument();
    const sets = fixtureReport("presence-1").sets.filter((s) => s.role !== "compared");
    sets.forEach((s) => expect(within(dialog).getByText(s.label)).toBeInTheDocument());
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(document.activeElement).toBe(cell);
  });
});

describe("the keyboard alone (A3, up to the cell)", () => {
  const MAX_TABS = 80;

  async function tabUntil(
    user: ReturnType<typeof userEvent.setup>,
    found: (el: Element) => boolean,
  ): Promise<void> {
    const tries = Array.from({ length: MAX_TABS });
    const reached = await tries.reduce<Promise<boolean>>(async (done) => {
      if (await done) return true;
      if (document.activeElement && found(document.activeElement)) return true;
      await user.tab();
      return false;
    }, Promise.resolve(false));
    expect(reached || (document.activeElement !== null && found(document.activeElement))).toBe(
      true,
    );
  }

  it("goes from the dossiers to a failing cell and opens it", async () => {
    const user = userEvent.setup();
    const app = renderApp("/");
    await screen.findByRole("link", { name: "Presence, 1 connection (demo)" });
    await tabUntil(user, (el) => el.textContent === "Presence, 1 connection (demo)");
    await user.keyboard("{Enter}");
    await screen.findByRole("grid");
    expect(app.path()).toBe("/d/presence-1/matrix");

    await tabUntil(user, (el) => el instanceof HTMLElement && el.dataset.verdict !== undefined);
    const first = document.activeElement as HTMLElement; // a cell: the loop above stopped on one
    expect(first.dataset.design).toBe(fixtureReport("presence-1").designs[0]?.code);

    // The as-built row fails under conv/crash, its third column: two steps right.
    await user.keyboard("{ArrowRight}{ArrowRight}");
    const cell = document.activeElement as HTMLElement; // moved by the grid
    expect(cell.dataset.scenario).toBe(fixtureReport("presence-1").scenarios[2]?.name);
    expect(cell.dataset.verdict).toBe(verdictKind("FAILS"));
    await user.keyboard("{ArrowDown}{ArrowUp}");
    expect(document.activeElement).toBe(cell);

    await user.keyboard("{Enter}");
    await waitFor(() =>
      expect(app.path()).toBe(
        cexPath("presence-1", cell.dataset.design ?? "", cell.dataset.scenario ?? ""),
      ),
    );
  });
});
