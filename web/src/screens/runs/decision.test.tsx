// The decision of a run: what the form sends, what Keel refuses, the history, and what the run
// exports (A13).
import { screen, waitFor, within } from "@testing-library/react";
import userEvent, { type UserEvent } from "@testing-library/user-event";
import { decisionText as text } from "@/messages/decision";
import { runsText } from "@/messages/runs";
import { namedDesigns } from "@/runs/designs";
import { runViewPath } from "@/runs/paths";
import type { Decision, Run } from "@/runs/types";
import { type App, ok, renderApp } from "@/test/app";
import {
  type PostCase,
  recordedDecision,
  recordedErrors,
  recordedPost,
  recordedRun,
} from "@/test/runs";

const ADR = "# ADR: a decision\n\nRecorded by Keel.\n";

interface Open extends App {
  readonly user: UserEvent;
  readonly sent: readonly unknown[];
}

/** The decision's screen of a run. Keel answers a decision as it did when recorded. */
async function open(run: Run, answer: PostCase = "a decision"): Promise<Open> {
  const sent: unknown[] = [];
  const recorded: Decision[] = [...run.decisions];
  const user = userEvent.setup();
  const app = renderApp(runViewPath(run.id, "decision"), (method, url, body) => {
    if (url === `/runs/${run.id}`) return ok({ ...run, decisions: recorded });
    if (url === `/runs/${run.id}/export?format=md`) return new Response(ADR);
    if (method !== "POST") return undefined;
    sent.push(JSON.parse(body));
    if (answer === "a decision") recorded.push(recordedDecision());
    return recordedPost(answer);
  });
  await screen.findByRole("heading", { level: 1, name: text.title });
  return { ...app, user, sent };
}

const solutions = recordedRun("solutions");
const undecided = recordedRun("saturated");
const dominated = undecided.choosable.find((c) => !c.frontier)?.id ?? "";
const best = undecided.choosable.find((c) => c.frontier)?.id ?? "";
const option = (id: string): HTMLElement => screen.getByRole("radio", { name: named(id) });
const named =
  (id: string) =>
  (name: string): boolean =>
    name.split(" ").includes(id);
const submit = (): HTMLElement => screen.getByRole("button", { name: text.submit });

describe("the form of a decision", () => {
  it("offers every design Keel lets choose, and says which are on the frontier", async () => {
    await open(undecided);
    const options = [...document.querySelectorAll("[data-option]")];
    expect(options.map((o) => o.getAttribute("data-option"))).toEqual(
      undecided.choosable.map((c) => c.id),
    );
    const names = namedDesigns(undecided.results.comparison?.designs ?? []);
    expect(new Set(names.map((n) => n.name)).size).toBe(undecided.choosable.length);
    undecided.choosable.forEach((c, i) => {
      expect(options[i]).toHaveTextContent(
        names.find((n) => n.design.id === c.id)?.name ?? "a name",
      );
      expect(options[i]).toHaveTextContent(c.frontier ? "frontier" : "dominated");
    });
  });

  it("does not speak of a frontier when nothing was compared", async () => {
    const { results } = undecided;
    await open({ ...undecided, results: { ...results, comparison: null } });
    expect(screen.getByText(text.notComparedText)).toBeInTheDocument();
    const first = document.querySelector("[data-option]");
    expect(first).toHaveTextContent(undecided.choosable[0]?.label ?? "a label");
    expect(first).not.toHaveTextContent("frontier");
  });

  it("sends the design, the reasons, the open items and who decided", async () => {
    const { user, sent } = await open(undecided);
    await user.click(option(best));
    await user.type(screen.getByLabelText(text.whyNot(dominated)), "Keeps every record.");
    await user.type(screen.getByLabelText(text.rationale), "Bounded storage.");
    await user.type(
      screen.getByRole("textbox", { name: `${text.unresolved} · ${text.unresolvedHint}` }),
      "Retention{Enter}Alerts",
    );
    await user.type(screen.getByLabelText(text.decidedBy), "Board");
    await user.click(submit());
    const { seq, chosen, rationale, rejected, unresolved, decided_by } = recordedDecision();
    expect(await screen.findByText(text.recorded(seq))).toBeInTheDocument();
    expect(sent).toEqual([{ chosen, rationale, rejected, unresolved, decided_by }]);
    const history = await screen.findByRole("table", { name: text.history });
    expect(history).toHaveTextContent("Bounded storage.");
    expect(screen.getByLabelText(text.rationale)).toHaveValue("");
  });

  it("asks for the design and the rationale before it sends", async () => {
    const { user, sent } = await open(undecided);
    await user.click(submit());
    const missing = screen.getByRole("alert");
    expect(missing).toHaveTextContent(text.chooseFirst);
    expect(missing).toHaveTextContent(text.explainFirst);
    await user.click(option(best));
    await user.type(screen.getByLabelText(text.rationale), "It is.");
    expect(screen.queryByRole("alert")).toBeNull();
    expect(sent).toEqual([]);
  });

  it("lists what Keel refuses, and keeps the form", async () => {
    const { user } = await open(undecided, "a refused decision");
    await user.click(option(dominated));
    await user.type(screen.getByLabelText(text.rationale), "Simple");
    await user.click(submit());
    const refused = await screen.findByRole("alert");
    recordedErrors("a refused decision").forEach((e) => expect(refused).toHaveTextContent(e));
    expect(option(dominated)).toBeChecked();
    expect(screen.getByLabelText(text.rationale)).toHaveValue("Simple");
  });

  it("is kept while another screen of the run is open", async () => {
    const { user } = await open(undecided);
    await user.type(screen.getByLabelText(text.rationale), "Bounded");
    await user.click(screen.getByRole("link", { name: runsText.sections.simulation }));
    await screen.findByRole("heading", { level: 1, name: runsText.sections.simulation });
    await user.click(screen.getByRole("link", { name: runsText.sections.decision }));
    expect(await screen.findByLabelText(text.rationale)).toHaveValue("Bounded");
  });

  it("starts from the latest decision", async () => {
    await open(solutions);
    const [last] = solutions.decisions;
    expect(option(last?.chosen ?? "")).toBeChecked();
    expect(screen.getByLabelText(text.decidedBy)).toHaveValue(last?.decided_by);
    expect(screen.getByLabelText(text.rationale)).toHaveValue("");
  });
});

describe("a run without a decision to record", () => {
  it("has no form when Keel verified no design", async () => {
    await open(recordedRun("conditional"));
    expect(screen.getByRole("heading", { name: text.nothing })).toBeInTheDocument();
    expect(screen.queryByRole("radio")).toBeNull();
  });

  it("has no form when it was cancelled, but exports what it has", async () => {
    await open(recordedRun("cancelled"));
    expect(
      screen.getByRole("heading", { name: text.notCompleted("Cancelled") }),
    ).toBeInTheDocument();
    expect(screen.getByRole("link", { name: text.bundle })).toBeInTheDocument();
  });

  it("exports nothing before it finishes", async () => {
    await open({ ...recordedRun("cancelled"), status: "running" });
    expect(screen.getByText(runsText.notReady("Running"))).toBeInTheDocument();
    expect(screen.queryByRole("link", { name: text.bundle })).toBeNull();
  });
});

describe("the record of a run", () => {
  it("shows an open item written twice, twice", async () => {
    const report = vi.spyOn(console, "error");
    const [first] = solutions.decisions;
    if (!first) throw new Error("the run has no decision");
    await open({ ...solutions, decisions: [{ ...first, unresolved: ["Alerts", "Alerts"] }] });
    expect(
      within(screen.getByRole("table", { name: text.history })).getAllByText("Alerts"),
    ).toEqual([expect.anything(), expect.anything()]);
    expect(report).not.toHaveBeenCalled();
  });

  it("lists every decision, the latest first", async () => {
    const [first] = solutions.decisions;
    if (!first) throw new Error("the run has no decision");
    const later: Decision = { ...first, seq: first.seq + 1, rationale: "Changed", rejected: [] };
    await open({ ...solutions, decisions: [first, later] });
    const rows = within(screen.getByRole("table", { name: text.history })).getAllByRole("row");
    const [, latest, earliest, ...more] = rows;
    expect(more).toEqual([]);
    expect(latest).toHaveTextContent("Changed");
    [
      runsText.date(first.recorded_at_unix_s),
      first.chosen,
      first.rationale,
      ...first.rejected.map((r) => text.because(r.id, r.rationale)),
      ...first.unresolved,
      first.decided_by ?? "",
    ].forEach((shown) => expect(earliest).toHaveTextContent(shown));
  });

  it("downloads the ADR and the bundle, and previews the ADR", async () => {
    await open(solutions);
    const link = (name: string): HTMLElement => screen.getByRole("link", { name });
    expect(link(text.adr)).toHaveAttribute("href", "/runs/run-00001/export?format=md");
    expect(link(text.adr)).toHaveAttribute("download", "run-00001.adr.md");
    expect(link(text.bundle)).toHaveAttribute("href", "/runs/run-00001/export?format=json");
    expect(link(text.bundle)).toHaveAttribute("download", "run-00001.bundle.json");
    await waitFor(() =>
      expect(screen.getByRole("region", { name: text.preview }).textContent).toBe(ADR),
    );
  });

  it("says what the results are limited to", async () => {
    await open(solutions);
    const shown = screen.getByRole("region", { name: text.limitations });
    solutions.limitations.forEach((l) => expect(shown).toHaveTextContent(l));
  });
});
