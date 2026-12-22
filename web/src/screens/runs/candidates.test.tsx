// The candidates of a run against what Keel answered (A15): the outcome and the counts, the
// minimal designs, what to relax, why candidates were rejected, the rules, and the table.
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { CANDIDATE_VERDICTS } from "@/components/engine-verdict";
import { runsText } from "@/messages/runs";
import type { CandidateRow, Counterexample, RejectionGroup, Synthesis } from "@/runs/types";
import { diagramText } from "@/runs/words";
import { ok, renderApp } from "@/test/app";
import { recordedPage, recordedRun, recordedSynthesis, type RunCase } from "@/test/runs";

const text = runsText.candidates;
const CASES: readonly RunCase[] = [
  "solutions",
  "conditional",
  "no-solution",
  "unknown",
  "inconclusive",
];
/** Longer than the filter waits before it asks the server. */
const PAST_DEBOUNCE_MS = 400;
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

/** The text of every cell of a section's table, row by row. */
const rowsOf = (name: string): (string | null)[][] =>
  [...document.querySelectorAll(`table[aria-label="${name}"] tbody tr`)].map((row) =>
    [...row.children].map((c) => c.textContent),
  );

/** What the table says of a candidate, in the order of its columns. */
const cellsOf = (c: CandidateRow): string[] => [
  c.id,
  c.verdict,
  c.violated.join(", "),
  c.states.toLocaleString("en"),
  c.minimal ? text.minimalMark : "",
  c.recognition.patterns.join(" + "),
  c.equivalent_to ?? "",
];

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
    expect(outcome).toHaveTextContent(text.search(s.search.max_steps, s.search.step_variants));
    expect(outcome).toHaveTextContent(
      text.pruned(
        s.search.sequences_pruned,
        s.search.sequences_considered,
        s.search.combinations_pruned,
        s.search.combinations_considered,
      ),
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
      [
        d.recognition.patterns.join(" + ") || text.unnamed,
        d.report.verdict,
        ...d.recognition.tactics,
        text.states(d.report.exploration.states),
        ...(d.extensions ? [text.extensions(d.extensions)] : []),
        ...(d.equivalents.length ? [text.identical(d.equivalents.length)] : []),
        ...(d.report.verdict === "CONDITIONAL" ? d.report.reasons : []),
      ].forEach((shown) => expect(card).toHaveTextContent(shown));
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
      expect(groups[i]).toHaveTextContent(`${g.property} ${g.title}`);
      expect(groups[i]).toHaveTextContent(g.example.protocol.id);
      expect(groups[i]).toHaveTextContent(text.rejected(g.count));
      const cx = shownCounterexample(g);
      const rows = groups[i]?.querySelectorAll("tbody tr") ?? [];
      expect(rows).toHaveLength(cx ? traceLength(cx) : 0);
    });
  });

  it("list the pruning rules with their counts", async () => {
    await open(name);
    const { pruning } = recordedSynthesis(name);
    expect(rowsOf(text.pruning)).toEqual(
      pruning.map((p) => [p.rule, p.level, p.reason, p.count.toLocaleString("en"), p.example]),
    );
  });
});

describe("a search that did not see everything", () => {
  it.each([
    ["truncated", text.truncated],
    ["cancelled", text.cancelled],
  ] as const)("says that it was %s", async (reason, warning) => {
    const run = recordedRun("solutions");
    const synthesis = recordedSynthesis("solutions");
    const partial = { ...synthesis, search: { ...synthesis.search, [reason]: true } };
    renderApp(`/r/${run.id}/candidates`, (_, url) =>
      url === `/runs/${run.id}`
        ? ok({ ...run, results: { ...run.results, synthesis: partial } })
        : undefined,
    );
    expect(await screen.findByText(warning)).toBeInTheDocument();
  });

  it("is not said of a complete one", async () => {
    await open("solutions");
    expect(screen.queryByText(text.truncated)).not.toBeInTheDocument();
    expect(screen.queryByText(text.cancelled)).not.toBeInTheDocument();
  });
});

describe("the table of all candidates", () => {
  const run = "run-00001";
  const FIRST = "verdict=&q=&offset=0&limit=50";
  const SECOND = "verdict=&q=&offset=50&limit=50";
  const FILTERED = "verdict=REJECTED&q=LIV-01&offset=0&limit=50";

  const expected = (query: string): string[][] => recordedPage(run, query).items.map(cellsOf);

  it("shows a page as Keel answers it, and goes to the next", async () => {
    const user = userEvent.setup();
    const app = await open("solutions");
    await waitFor(() => expect(rowsOf(text.all)).toEqual(expected(FIRST)));
    expect(screen.getByRole("button", { name: text.previous })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: text.next }));
    await waitFor(() => expect(rowsOf(text.all)).toEqual(expected(SECOND)));
    expect(app.url()).toBe(`/r/${run}/candidates?page=2`);
  });

  it("filters by verdict and text, and keeps the filter in the address", async () => {
    const user = userEvent.setup();
    const app = await open("solutions", "?page=2");
    await user.selectOptions(await screen.findByLabelText(text.filterVerdict), "REJECTED");
    await user.type(screen.getByLabelText(text.filterText), "LIV-01");
    await waitFor(() => expect(rowsOf(text.all)).toEqual(expected(FILTERED)));
    expect(app.url()).toBe(`/r/${run}/candidates?verdict=REJECTED&q=LIV-01`);
    const { total } = recordedPage(run, FILTERED);
    expect(region(text.all)).toHaveTextContent(text.matches(total, 1, total));
  });

  it("opens with the filter its address gives", async () => {
    await open("solutions", "?verdict=REJECTED&q=LIV-01");
    await waitFor(() => expect(rowsOf(text.all)).toEqual(expected(FILTERED)));
    expect(screen.getByLabelText(text.filterText)).toHaveValue("LIV-01");
  });

  it("follows the browser's Back and Forward, the filter typed before among them", async () => {
    const user = userEvent.setup();
    const app = await open("solutions");
    await user.click(await screen.findByRole("button", { name: text.next }));
    const box = screen.getByLabelText(text.filterText);
    await user.type(box, "LIV-01");
    const filtered = `/r/${run}/candidates?q=LIV-01`;
    await waitFor(() => expect(app.url()).toBe(filtered));
    app.go(-1);
    await waitFor(() => expect(box).toHaveValue(""));
    expect(app.url()).toBe(`/r/${run}/candidates`);
    app.go(1);
    await waitFor(() => expect(app.url()).toBe(filtered));
    await new Promise((done) => setTimeout(done, PAST_DEBOUNCE_MS));
    expect(box).toHaveValue("LIV-01");
    expect(app.url()).toBe(filtered);
  });

  it("says which candidates behave like another", async () => {
    await open("unknown", "?verdict=UNKNOWN");
    const page = recordedPage(recordedRun("unknown").id, "verdict=UNKNOWN&q=&offset=0&limit=50");
    expect(page.items.some((c) => c.equivalent_to)).toBe(true);
    await waitFor(() => expect(rowsOf(text.all)).toEqual(page.items.map(cellsOf)));
  });

  it("links each candidate to its page", async () => {
    const user = userEvent.setup();
    const app = await open("solutions", "?verdict=REJECTED&q=LIV-01");
    await waitFor(() => expect(rowsOf(text.all)).toEqual(expected(FILTERED)));
    const id = recordedPage(run, FILTERED).items[0]?.id ?? "";
    await user.click(within(region(text.all)).getByRole("link", { name: id }));
    expect(app.path()).toBe(`/r/${run}/candidates/${encodeURIComponent(id)}`);
  });
});
