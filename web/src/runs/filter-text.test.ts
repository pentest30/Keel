import { act, renderHook } from "@testing-library/react";
import { DEBOUNCE_MS, useFilterText } from "./filter-text";

/** The filter's text over an address the test moves itself, later than the text asks for it. */
function setup() {
  const asked: string[] = [];
  const ask = (q: string): void => void asked.push(q);
  const hook = renderHook(({ q }: { readonly q: string }) => useFilterText(q, ask), {
    initialProps: { q: "" },
  });
  return {
    asked,
    text: (): string => hook.result.current[0],
    type: (typed: string): void => {
      act(() => hook.result.current[1](typed));
      act(() => vi.advanceTimersByTime(DEBOUNCE_MS));
    },
    address: (q: string): void => hook.rerender({ q }),
  };
}

describe("the text of the candidates' filter", () => {
  beforeEach(() => void vi.useFakeTimers());
  afterEach(() => void vi.useRealTimers());

  it("asks once the typing pauses", () => {
    const f = setup();
    f.type("LIV");
    expect(f.asked).toEqual(["LIV"]);
  });

  it("keeps what is typed when the address follows late", () => {
    const f = setup();
    f.type("LIV");
    f.type("LIV-");
    f.address("LIV");
    expect(f.text()).toBe("LIV-");
    f.address("LIV-");
    expect(f.text()).toBe("LIV-");
    expect(f.asked).toEqual(["LIV", "LIV-"]);
  });

  it("follows the address when it goes back, to a text asked for before too", () => {
    const f = setup();
    f.type("LIV");
    f.address("LIV");
    f.type("INV");
    f.address("INV");
    f.address("LIV");
    expect(f.text()).toBe("LIV");
    f.address("");
    expect(f.text()).toBe("");
  });

  it("follows the address past the texts it never showed", () => {
    const f = setup();
    f.type("LIV");
    f.type("LIV-");
    f.address("LIV-");
    f.address("LIV");
    expect(f.text()).toBe("LIV");
  });
});
