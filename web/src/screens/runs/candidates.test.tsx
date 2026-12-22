// The candidates of a run against what Keel answered (A15): the outcome and the counts, the
// minimal designs, what to relax, why candidates were rejected, the rules, and the table.
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { CANDIDATE_VERDICTS } from "@/components/engine-verdict";
import { runsText } from "@/messages/runs";
import type { Counterexample, RejectionGroup, Synthesis } from "@/runs/types";
import { diagramText } from "@/runs/words";
import { renderApp } from "@/test/app";
import { recordedPage, recordedRun, recordedSynthesis, type RunCase } from "@/test/runs";

const text = runsText.candidates;
const CASES: readonly RunCase[] = [
  "solutions",
  "conditional",
  "no-solution",
  "unknown",
  "inconclusive",
];
const COUNT_KEYS = {
  VERIFIED: "verified",
  CONDITIONAL: "conditional",
  UNKNOWN: "unknown",
  INCONCLUSIVE: "inconclusive",
  REJECTED: "rejected",
} as const satisfies Record<(typeof CANDIDATE_VERDICTS)[number], keyof Synthesis["counts"]>;

async function open(name: RunCase, query = ""): Promise<ReturnType<typeof renderApp>> {
  const app = renderApp(`/r/${recordedRun(name).id}/candidates${query}`);
  await screen.findByRole("heading", { level: 1, name: text.title });
  return app;
}

const region = (name: string): HTMLElement => screen.getByRole("region", { name });

const traceLength = (c: Counterexample): number =>
  c.kind === "safety" ? c.trace.length : c.prefix.length + c.cycle.length;

const shownCounterexample = (g: RejectionGroup): Counterexample | null | undefined =>
  g.example.properties.find((p) => p.verdict === "REJECTED" && p.counterexample)?.counterexample;

describe.each(CASES)("the candidates of the run %s", (name) => {
  it("give the outcome and the count of every verdict", async () => {
    await open(name);
    const s = recordedSynthesis(name);
    const outcome = region(runsText.outcomeOf[s.outcome]);
    CANDIDATE_VERDICTS.forEach((v) => {
      const shown = `${s.counts[COUNT_KEYS[v]].toLocaleString("en")} ${v}`;
      expect(within(outcome).getByText(shown)).toBeInTheDocument();
    });
    expect(outcome).toHaveTextContent(
      text.checked(s.search.verified_models, s.search.distinct_models),
    );
  });

  it("show each minimal design with its diagram", async () => {
    await open(name);
    const s = recordedSynthesis(name);
    const designs = [...s.minimal_verified, ...s.minimal_conditional];
    designs.forEach((d) => {
      const id = d.report.protocol.id;
      const card = screen
        .getByRole("link", { name: text.evidenceOf(id) })
        .closest<HTMLElement>("[data-design]");
      expect(card).toHaveTextContent(d.recognition.patterns.join(" + "));
      expect(card).toHaveTextContent(d.report.verdict);
      expect(
        within(card ?? document.body).getByRole("img", { name: diagramText(d.report.protocol) }),
      ).toBeInTheDocument();
    });
    expect(document.querySelectorAll("[data-design]")).toHaveLength(designs.length);
  });

  it("say what to relax when no design is valid", async () => {
    await open(name);
    const { conflicts } = recordedSynthesis(name);
    if (!conflicts.length) {
      expect(screen.queryByRole("region", { name: text.relaxations })).not.toBeInTheDocument();
      return;
    }
    const items = within(region(text.relaxations)).getAllByRole("listitem");
    expect(items.map((i) => i.textContent)).toEqual(
      conflicts.map(
        (c) => `${text.relax} ${c.relax.join(" and ")} → ${text.admits} ${c.example} (${c.label})`,
      ),
    );
  });

  it("group the rejections by property, each with a counterexample", async () => {
    await open(name);
    const { rejections } = recordedSynthesis(name);
    const groups = within(region(text.rejections)).getAllByRole("group");
    expect(groups).toHaveLength(rejections.length);
    rejections.forEach((g, i) => {
      expect(groups[i]).toHaveTextContent(g.property);
      expect(groups[i]).toHaveTextContent(text.rejected(g.count));
      const cx = shownCounterexample(g);
      const rows = groups[i]?.querySelectorAll("tbody tr") ?? [];
      expect(rows).toHaveLength(cx ? traceLength(cx) : 0);
    });
  });

  it("list the pruning rules with their counts", async () => {
    await open(name);
    const { pruning } = recordedSynthesis(name);
    const rows = [...region(text.pruning).querySelectorAll("tbody tr")];
    expect(rows).toHaveLength(pruning.length);
    pruning.forEach((p, i) => {
      expect(rows[i]).toHaveTextContent(p.rule);
      expect(rows[i]).toHaveTextContent(p.count.toLocaleString("en"));
    });
  });
});

describe("the table of all candidates", () => {
  const run = "run-00001";
  const FIRST = "verdict=&q=&offset=0&limit=50";
  const SECOND = "verdict=&q=&offset=50&limit=50";
  const FILTERED = "verdict=REJECTED&q=LIV-01&offset=0&limit=50";

  const shownIds = (): (string | null)[] =>
    [...region(text.all).querySelectorAll("tbody th")].map((c) => c.textContent);
  const ids = (query: string): string[] => recordedPage(run, query).items.map((c) => c.id);

  it("shows a page as Keel answers it, and goes to the next", async () => {
    const user = userEvent.setup();
    const app = await open("solutions");
    await waitFor(() => expect(shownIds()).toEqual(ids(FIRST)));
    expect(screen.getByRole("button", { name: text.previous })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: text.next }));
    await waitFor(() => expect(shownIds()).toEqual(ids(SECOND)));
    expect(app.url()).toBe(`/r/${run}/candidates?page=2`);
  });

  it("filters by verdict and text, and keeps the filter in the address", async () => {
    const user = userEvent.setup();
    const app = await open("solutions", "?page=2");
    await user.selectOptions(await screen.findByLabelText(text.filterVerdict), "REJECTED");
    await user.type(screen.getByLabelText(text.filterText), "LIV-01");
    await waitFor(() => expect(shownIds()).toEqual(ids(FILTERED)));
    expect(app.url()).toBe(`/r/${run}/candidates?verdict=REJECTED&q=LIV-01`);
    const { total } = recordedPage(run, FILTERED);
    expect(region(text.all)).toHaveTextContent(text.matches(total, 1, total));
  });

  it("opens with the filter its address gives", async () => {
    await open("solutions", "?verdict=REJECTED&q=LIV-01");
    await waitFor(() => expect(shownIds()).toEqual(ids(FILTERED)));
    expect(screen.getByLabelText(text.filterText)).toHaveValue("LIV-01");
  });

  it("links each candidate to its page", async () => {
    const user = userEvent.setup();
    const app = await open("solutions", "?verdict=REJECTED&q=LIV-01");
    await waitFor(() => expect(shownIds()).toEqual(ids(FILTERED)));
    const id = ids(FILTERED)[0] ?? "";
    await user.click(within(region(text.all)).getByRole("link", { name: id }));
    expect(app.path()).toBe(`/r/${run}/candidates/${encodeURIComponent(id)}`);
  });
});
