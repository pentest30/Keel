import { recordedRun } from "@/test/runs";
import { startingForm, toDecision } from "./decision";

const { decisions } = recordedRun("solutions");

describe("the form of a decision", () => {
  it("is empty before the first one", () =>
    expect(startingForm([])).toEqual({
      chosen: "",
      rationale: "",
      whyNot: {},
      unresolved: "",
      decidedBy: "",
    }));

  it("starts from the latest one, except for its reasons", () =>
    expect(startingForm(decisions)).toEqual({
      chosen: decisions[0]?.chosen,
      rationale: "",
      whyNot: {},
      unresolved: "Retention window",
      decidedBy: "review board",
    }));

  it("sends the reasons that are written, but none against the chosen design", () =>
    expect(
      toDecision({
        chosen: "a",
        rationale: " kept as it is ",
        whyNot: { a: "chosen since", b: "slower", c: "  " },
        unresolved: "one\n\n two \n",
        decidedBy: " ",
      }),
    ).toEqual({
      chosen: "a",
      rationale: " kept as it is ",
      rejected: [{ id: "b", rationale: "slower" }],
      unresolved: ["one", "two"],
      decided_by: null,
    }));
});
