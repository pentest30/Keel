// One candidate, verified in full: every property's verdict, the counterexamples, and what
// the verdict rests on, against what Keel answered.
import { render, screen, within } from "@testing-library/react";
import { runsText } from "@/messages/runs";
import type { CandidateDetail, LivenessTrace, PropertyResult } from "@/runs/types";
import { diagramText } from "@/runs/words";
import { contains, renderApp, startsWith } from "@/test/app";
import { recordedCandidate } from "@/test/runs";
import { TraceTable } from "./trace-table";

const text = runsText.candidate;
const CASES: readonly (readonly [string, string, string])[] = [
  ["verified", "run-00001", "db:C.ceo|orelay|dedup"],
  ["rejected by a safety property", "run-00001", "dual-write-db-first"],
  ["rejected by a liveness property", "run-00001", "db:S>C.ce>L|-|dedup"],
  ["unknown", "run-00006", "db:C.ceo|orelay|dedup"],
];

async function open(run: string, id: string): Promise<CandidateDetail> {
  renderApp(`/r/${run}/candidates/${encodeURIComponent(id)}`);
  const d = recordedCandidate(run, id);
  await screen.findByRole("heading", {
    level: 1,
    name: d.recognition.patterns.join(" + ") || runsText.candidates.unnamed,
  });
  return d;
}

const items = (name: string): (string | null)[] =>
  within(screen.getByRole("region", { name }))
    .getAllByRole("listitem")
    .map((i) => i.textContent);

describe.each(CASES)("the page of a candidate %s", (_, run, id) => {
  it("gives the verdict of every property", async () => {
    const { report } = await open(run, id);
    report.properties.forEach((p: PropertyResult) => {
      const row = screen.getByRole("row", { name: startsWith(`${p.id} `) });
      expect(row).toHaveTextContent(p.title);
      expect(row).toHaveTextContent(p.formula);
      expect(row).toHaveTextContent(p.verdict.replace("_", " "));
      expect(row).toHaveTextContent(p.detail);
    });
    const shown = screen.queryAllByRole("table", { name: startsWith(text.counterexample("")) });
    expect(shown).toHaveLength(report.properties.filter((p) => p.counterexample).length);
  });

  it("draws the design and says how far it was explored", async () => {
    const { report } = await open(run, id);
    expect(screen.getByRole("img", { name: diagramText(report.protocol) })).toBeInTheDocument();
    expect(screen.getByText(report.signature)).toBeInTheDocument();
    const { states, transitions, operations, max_crashes } = report.exploration;
    expect(screen.getByText(startsWith(text.explored(states, transitions)))).toHaveTextContent(
      text.scope(operations, max_crashes),
    );
  });

  it("lists what the verdict rests on", async () => {
    const { report } = await open(run, id);
    expect(items(text.dependsOn)).toEqual(report.depends_on);
    expect(items(text.assumptions)).toEqual(report.assumptions);
    expect(items(text.capabilities)).toHaveLength(report.capabilities.length);
    report.reasons.forEach((r) => expect(screen.getByText(r)).toBeInTheDocument());
  });
});

describe("a counterexample's trace", () => {
  it("says the violation and counts the steps after the initial state", async () => {
    const { report } = await open("run-00001", "dual-write-db-first");
    const cx = report.properties.find((p) => p.counterexample?.kind === "safety")?.counterexample;
    if (cx?.kind !== "safety") throw new Error("no safety counterexample recorded");
    expect(screen.getAllByText(cx.violation).length).toBeGreaterThan(0);
    expect(
      screen.getAllByText(contains(text.shortest(cx.trace.length - 1))).length,
    ).toBeGreaterThan(0);
  });

  it("says that nothing more happens when no step repeats", async () => {
    await open("run-00001", "db:S>C.ce>L|-|dedup");
    expect(screen.getAllByText(text.stops).length).toBeGreaterThan(0);
    expect(document.querySelector("[data-repeating]")).toBeNull();
  });

  // No recorded design has such a counterexample: the shape is that of
  // `Counterexample::Liveness` (src/verify.rs).
  it("marks the steps that repeat forever", () => {
    const cycle: LivenessTrace = {
      kind: "liveness",
      op: "op1",
      prefix: [{ action: "initial state", state: "s0" }],
      cycle: [
        { action: "a", state: "s1" },
        { action: "b", state: "s0" },
      ],
      stutters: false,
      until: ["an operator restarts the relay"],
    };
    render(<TraceTable property="LIV-01" counterexample={cycle} />);
    const repeating = [...document.querySelectorAll("[data-repeating]")];
    expect(repeating.map((r) => r.textContent)).toEqual([
      `1a (${text.repeating})s1`,
      `2b (${text.repeating})s0`,
    ]);
    expect(screen.getByText(text.repeats(cycle.cycle.length))).toBeInTheDocument();
    expect(screen.getByText("an operator restarts the relay")).toBeInTheDocument();
    expect(screen.queryByText(text.stops)).not.toBeInTheDocument();
  });
});
