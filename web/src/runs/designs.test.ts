import { recordedRun } from "@/test/runs";
import { namedDesigns } from "./designs";
import type { ComparedDesign } from "./types";

const designs = recordedRun("solutions").results.comparison?.designs ?? [];
const names = (of: readonly ComparedDesign[]): readonly string[] =>
  namedDesigns(of).map((d) => d.name);

describe("the names of the compared designs", () => {
  it("tell a design from the same one with a bounded retention", () =>
    expect(names(designs)).toEqual([
      "Transactional Outbox",
      "Transactional Outbox + retention",
      "CDC + deterministic event reconstruction",
      "CDC + deterministic event reconstruction + retention",
      "Commit-Gated Messaging",
    ]));

  it("add the id when two would be the same", () => {
    const [outbox, , cdc] = designs;
    if (!outbox || !cdc) throw new Error("the run compares fewer designs");
    expect(names([outbox, { ...cdc, label: outbox.label }])).toEqual([
      `Transactional Outbox (${outbox.id})`,
      `Transactional Outbox (${cdc.id})`,
    ]);
  });

  it("are the id when Keel recognizes no pattern", () => {
    const [outbox] = designs;
    if (!outbox) throw new Error("the run compares no design");
    expect(names([{ ...outbox, label: "" }])).toEqual([outbox.id]);
  });
});
