import { act, render, screen } from "@testing-library/react";
import { Table, TableBody, TableCell, TableRow } from "@/components/ui/table";

const BOX_WIDTH = 400;
const WIDE = 900;

let resized: () => void = () => undefined;

/** Calls back when it starts to observe, as a browser's does. */
class RecordedObserver {
  constructor(callback: () => void) {
    resized = callback;
  }
  observe(): void {
    resized();
  }
  unobserve(): void {}
  disconnect(): void {}
}

const contentIs = (width: number): void => {
  vi.spyOn(Element.prototype, "scrollWidth", "get").mockReturnValue(width);
};

const show = (): void => {
  render(
    <Table aria-label="Metrics">
      <TableBody>
        <TableRow>
          <TableCell>1</TableCell>
        </TableRow>
      </TableBody>
    </Table>,
  );
};

describe("a table", () => {
  beforeEach(() => {
    vi.stubGlobal("ResizeObserver", RecordedObserver);
    vi.spyOn(Element.prototype, "clientWidth", "get").mockReturnValue(BOX_WIDTH);
  });
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("can be scrolled with the keyboard when it is wider than its place", () => {
    contentIs(WIDE);
    show();
    expect(screen.getByRole("region", { name: "Metrics" })).toHaveAttribute("tabindex", "0");
  });

  it("is no stop of the Tab key when it fits", () => {
    contentIs(BOX_WIDTH);
    show();
    expect(screen.getByRole("table", { name: "Metrics" }).parentElement).not.toHaveAttribute(
      "tabindex",
    );
  });

  it("follows the size of its place", () => {
    contentIs(BOX_WIDTH);
    show();
    expect(screen.queryByRole("region")).toBeNull();
    contentIs(WIDE);
    act(() => resized());
    expect(screen.getByRole("region", { name: "Metrics" })).toBeVisible();
  });
});
