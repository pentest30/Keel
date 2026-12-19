// The grid past VIRTUAL_FROM rows: its body is virtualized and the arrows still move
// from cell to cell.
import { render } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { Row, Scenario } from "@/report/types.gen";
import { Grid, VIRTUAL_FROM } from "./grid";

const EXTRA_ROWS = 50;
/** The height jsdom, which lays nothing out, is told the scrolled box has. */
const VIEW_HEIGHT = 600;
const VIEW_WIDTH = 800;
const SCENARIOS: Scenario[] = [
  { name: "a", property: "p", faults: [], actors: [] },
  { name: "b", property: "p", faults: [], actors: [] },
];

function rows(n: number): Row[] {
  return Array.from({ length: n }, (_, i) => ({ code: `d${i}`, changes: i, as_built: !i }));
}

function renderGrid(n: number): void {
  render(
    <Grid
      rows={rows(n)}
      scenarios={SCENARIOS}
      sortBy="changes"
      label="grid"
      rowHead={(r) => r.code}
      cell={(r, s, f) => (
        <button
          type="button"
          ref={f.ref}
          tabIndex={f.tabIndex}
          onFocus={f.onFocus}
          data-cell={`${r.code}/${s.name}`}
        >
          {r.code}
        </button>
      )}
    />,
  );
}

describe("the grid", () => {
  beforeEach(() => {
    vi.spyOn(Element.prototype, "clientHeight", "get").mockReturnValue(VIEW_HEIGHT);
    vi.spyOn(Element.prototype, "clientWidth", "get").mockReturnValue(VIEW_WIDTH);
  });
  afterEach(() => vi.restoreAllMocks());

  it("draws every row up to VIRTUAL_FROM", () => {
    renderGrid(VIRTUAL_FROM);
    expect(document.querySelectorAll("tbody tr[data-index]").length).toBe(VIRTUAL_FROM);
  });

  it("draws only the rows in view past VIRTUAL_FROM", () => {
    renderGrid(VIRTUAL_FROM + EXTRA_ROWS);
    const drawn = document.querySelectorAll("tbody tr[data-index]").length;
    expect(drawn).toBeGreaterThan(0);
    expect(drawn).toBeLessThan(VIRTUAL_FROM);
  });

  it("keeps one cell in the tab order and moves it with the arrows", async () => {
    const user = userEvent.setup();
    renderGrid(VIRTUAL_FROM + EXTRA_ROWS);
    const tabbable = document.querySelectorAll('[data-cell][tabindex="0"]');
    expect(tabbable.length).toBe(1);
    await user.tab();
    expect(document.activeElement).toHaveAttribute("data-cell", "d0/a");
    await user.keyboard("{ArrowRight}{ArrowDown}{ArrowDown}");
    expect(document.activeElement).toHaveAttribute("data-cell", "d2/b");
    await user.keyboard("{Home}");
    expect(document.activeElement).toHaveAttribute("data-cell", "d2/a");
    await user.keyboard("{Control>}{Home}{/Control}");
    expect(document.activeElement).toHaveAttribute("data-cell", "d0/a");
  });
});
