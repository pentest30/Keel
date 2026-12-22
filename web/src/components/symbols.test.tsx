// The symbols of section 4: character, icon, label and tooltip of each, and a chip that
// names its verdict to assistive technology.
import { render, screen } from "@testing-library/react";
import { ENGINE_VERDICTS } from "./engine-verdict";
import { Legend } from "./legend";
import {
  CITATION_SYMBOLS,
  HYPOTHESIS_SYMBOLS,
  STEP_SYMBOLS,
  VERDICT_SYMBOLS,
  VerdictChip,
  verdictTip,
} from "./symbols";

const STATES = 1234;
const STEPS = 12;

describe("the symbols", () => {
  it("give each verdict its character and label", () => {
    const chars = Object.fromEntries(Object.entries(VERDICT_SYMBOLS).map(([k, v]) => [k, v.char]));
    expect(chars).toEqual({
      holds: "✓",
      fails: "✗",
      conditional: "?",
      inconclusive: "…",
      none: "–",
    });
  });

  it("give the engine's verdicts the characters of the matrix, and UNKNOWN its own", () => {
    const chars = Object.fromEntries(Object.entries(ENGINE_VERDICTS).map(([k, v]) => [k, v.char]));
    expect(chars).toEqual({
      VERIFIED: VERDICT_SYMBOLS.holds.char,
      REJECTED: VERDICT_SYMBOLS.fails.char,
      CONDITIONAL: VERDICT_SYMBOLS.conditional.char,
      INCONCLUSIVE: VERDICT_SYMBOLS.inconclusive.char,
      UNKNOWN: "◐",
      NOT_EVALUATED: VERDICT_SYMBOLS.none.char,
    });
  });

  it("give the step kinds, hypotheses and citations characters of their own", () => {
    const steps = Object.values(STEP_SYMBOLS).map((s) => s.char);
    const hyps = Object.values(HYPOTHESIS_SYMBOLS).map((s) => s.char);
    const cites = Object.values(CITATION_SYMBOLS).map((s) => s.char);
    expect(steps).toEqual(["●", "◆", "⚡", "↻", "!"]);
    expect(hyps).toEqual(["+", "−", "±"]);
    expect(cites).toEqual(["=", "≈", "∅", "◌"]);
    const verdicts: readonly string[] = Object.values(VERDICT_SYMBOLS).map((s) => s.char);
    expect(hyps.filter((c) => verdicts.includes(c))).toEqual([]);
  });

  it("word the tooltips as section 4 does", () => {
    expect(verdictTip("holds", { states: STATES })).toBe(
      "Holds: exhaustive, no counterexample (1,234 states)",
    );
    expect(verdictTip("fails", { steps: STEPS })).toBe("Fails: counterexample of 12 steps");
    expect(verdictTip("conditional", { restsOn: ["a", "b"] })).toBe("Depends on: a and b");
    expect(verdictTip("inconclusive", { states: STATES })).toBe(
      "State budget reached (1,234 states)",
    );
    expect(verdictTip("none", {})).toBe("Not checked");
  });

  it("name a chip's verdict even when it shows another text", () => {
    render(<VerdictChip kind="none" text="conv/none" />);
    expect(screen.getByText("conv/none").parentElement).toHaveTextContent("conv/none: Not checked");
    expect(document.querySelector("svg")).toHaveAttribute("aria-hidden", "true");
  });

  it("list every verdict in the legend, not checked included", () => {
    render(<Legend groups={["verdicts", "steps", "hypotheses"]} />);
    Object.values(VERDICT_SYMBOLS).forEach((v) =>
      expect(screen.getByText(v.label)).toBeInTheDocument(),
    );
    Object.values(STEP_SYMBOLS).forEach((v) =>
      expect(screen.getByText(v.label)).toBeInTheDocument(),
    );
    Object.values(HYPOTHESIS_SYMBOLS).forEach((v) =>
      expect(screen.getByText(v.label)).toBeInTheDocument(),
    );
  });
});
