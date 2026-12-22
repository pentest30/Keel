// The simulation of a run: what is on the screen is what Keel answered (A13, A15).
import { act, fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { runsText } from "@/messages/runs";
import { simulationText as text } from "@/messages/simulation";
import { namedDesigns } from "@/runs/designs";
import { formatBytes, formatNumber, formatStat } from "@/runs/figures";
import { runViewPath } from "@/runs/paths";
import { PLOT } from "@/runs/plot";
import type { Comparison, Run } from "@/runs/types";
import { type App, ok, renderApp } from "@/test/app";
import { recordedMeta, recordedRun, type RunCase } from "@/test/runs";

const units = new Map(recordedMeta().metrics.map((m) => [m.key, m.unit]));

function comparisonOf(run: Run): Comparison {
  const { comparison } = run.results;
  if (!comparison) throw new Error(`the run ${run.id} has no comparison`);
  return comparison;
}

async function open(run: Run): Promise<App> {
  const app = renderApp(runViewPath(run.id, "simulation"), (_method, url) =>
    url === `/runs/${run.id}` ? ok(run) : undefined,
  );
  await screen.findByRole("table", { name: text.metrics });
  return app;
}

/** The run of a case, with its comparison changed. */
function withComparison(name: RunCase, change: (c: Comparison) => Partial<Comparison>): Run {
  const run = recordedRun(name);
  const c = comparisonOf(run);
  return { ...run, results: { ...run.results, comparison: { ...c, ...change(c) } } };
}

const rowsOf = (table: HTMLElement): readonly (readonly string[])[] =>
  [...table.querySelectorAll("tbody tr")].map((tr) =>
    [...tr.querySelectorAll("th, td")].map((cell) => cell.textContent ?? ""),
  );
const table = (name: string): HTMLElement => screen.getByRole("table", { name });
const section = (name: string): HTMLElement => screen.getByRole("region", { name });

const nameIn = (run: "solutions" | "saturated", id: string): string | undefined =>
  namedDesigns(comparisonOf(recordedRun(run)).designs).find((d) => d.design.id === id)?.name;

describe.each(["solutions", "saturated"] as const)("the simulation of %s", (name) => {
  const run = recordedRun(name);
  const c = comparisonOf(run);
  const designs = namedDesigns(c.designs);

  it("shows every metric of every design, and whether it is on the frontier", async () => {
    await open(run);
    const shown = rowsOf(table(text.metrics));
    expect(shown).toHaveLength(designs.length);
    designs.forEach(({ design, name: title }, i) => {
      const [head = "", pareto, ...values] = shown[i] ?? [];
      expect(head).toBe(`${title}${design.id}${design.role}`);
      expect(pareto).toBe(c.pareto.frontier.includes(design.id) ? text.frontier : text.dominated);
      expect(values.map((v) => v.replace(` (${text.best})`, ""))).toEqual(
        c.pareto.objectives.map((o) =>
          formatStat(design.simulation.summary[o.metric], units.get(o.metric) ?? ""),
        ),
      );
    });
  });

  it("shows the analytical check of every design", async () => {
    await open(run);
    const seconds = (v: number | null, none: string): string =>
      v === null ? none : text.seconds(formatNumber(v));
    expect(rowsOf(table(text.analytic))).toEqual(
      designs.flatMap(({ design, name: title }) => {
        const a = design.simulation.analytic;
        return a
          ? [
              [
                title,
                a.resource,
                formatNumber(a.expected_backlog),
                formatNumber(a.simulated_backlog),
                seconds(a.expected_clearance_s, text.never),
                seconds(a.simulated_recovery_s, text.notRecovered),
              ],
            ]
          : [];
      }),
    );
  });

  it("shows the frontier, the dominated designs, and the sensitivity to the priorities", async () => {
    await open(run);
    const frontier = screen.getByRole("list", { name: text.paretoTitle });
    expect(within(frontier).getAllByRole("listitem")).toHaveLength(c.pareto.frontier.length);
    c.pareto.frontier.forEach((id) => expect(frontier).toHaveTextContent(id));
    c.pareto.dominated.forEach(({ id, dominated_by }) =>
      expect(section(text.paretoTitle)).toHaveTextContent(
        `${id} ${text.dominatedBy} ${dominated_by.join(", ")}`,
      ),
    );
    expect(rowsOf(table(text.prioritySensitivity))).toEqual(
      c.priority_sensitivity.map((p) => [
        p.emphasis,
        `${p.winners.map((id) => nameIn(name, id)).join("")}${p.winners.length > 1 ? text.tie : ""}`,
      ]),
    );
  });
});

const SCORE_DIGITS = 3;

describe("the simulation of a run", () => {
  it("says what the workload is", async () => {
    await open(recordedRun("solutions"));
    const { workload } = comparisonOf(recordedRun("solutions")).request;
    const shown = section(text.workload);
    expect(shown).toHaveTextContent(workload.name);
    expect(shown).toHaveTextContent("constant arrivals at 500/s");
    expect(shown).toHaveTextContent("40 s, after a warm-up of");
    expect(shown).toHaveTextContent("2 repetitions from seed 1");
    expect(shown).toHaveTextContent("Broker outage from 10 to 20 s");
  });

  it("puts the best observed mean of each objective in bold, ties included", async () => {
    await open(recordedRun("saturated"));
    const bold = (metric: string): readonly string[] => {
      const at = comparisonOf(recordedRun("saturated")).pareto.objectives.findIndex(
        (o) => o.metric === metric,
      );
      return [...table(text.metrics).querySelectorAll("tbody tr")]
        .filter((tr) => tr.querySelectorAll("td")[at + 1]?.querySelector("strong"))
        .map((tr) => tr.getAttribute("data-design") ?? "");
    };
    // An infinite recovery is never the best one.
    expect(bold("recovery_time")).toEqual(["db:S>C.ce|res+|dedup"]);
    const { designs } = comparisonOf(recordedRun("saturated"));
    const rates = designs.map((d) => d.simulation.summary.acceptance_rate?.mean ?? 0);
    expect(bold("acceptance_rate")).toHaveLength(
      rates.filter((r) => r === Math.max(...rates)).length,
    );
  });

  it("ranks the frontier by the weights given, and says when none were", async () => {
    const { unmount } = await open(recordedRun("solutions"));
    const { ranking } = comparisonOf(recordedRun("solutions"));
    expect(rowsOf(table(text.ranking))).toEqual(
      ranking?.scores.map((s) => [nameIn("solutions", s.id), (s.score ?? 0).toFixed(SCORE_DIGITS)]),
    );
    expect(section(text.priorities)).toHaveTextContent("peak backlog 67%, peak storage 33%");
    expect(section(text.priorities)).toHaveTextContent(ranking?.normalization ?? "");
    unmount();
    await open(recordedRun("saturated"));
    expect(screen.getByText(text.noWeights)).toBeInTheDocument();
  });

  it("shows how the frontier changes with the workload", async () => {
    const run = withComparison("solutions", (c) => ({
      workload_sensitivity: c.workload_sensitivity.map((v, i) => ({ ...v, frontier_changed: !i })),
    }));
    await open(run);
    expect(rowsOf(table(text.workloadSensitivity))).toEqual(
      comparisonOf(run).workload_sensitivity.map((v, i) => [
        v.variant,
        v.frontier.map((id) => nameIn("solutions", id)).join(""),
        i ? text.same : text.changed,
      ]),
    );
  });

  it("names the designs not simulated, with the reason", async () => {
    await open(recordedRun("solutions"));
    comparisonOf(recordedRun("solutions")).skipped.forEach(({ id, reason }) =>
      expect(section(text.skipped)).toHaveTextContent(`${id}: ${reason}`),
    );
  });

  it("says what could not be compared, and what does not apply", async () => {
    const run = withComparison("solutions", (c) => ({
      pareto: {
        ...c.pareto,
        not_applicable: [["recovery_time", "no outage"]],
        incomparable: [{ a: "one", b: "two", metric: "peak_backlog", reason: "nothing accepted" }],
      },
      ranking: c.ranking && {
        ...c.ranking,
        scores: [{ id: "one", score: null, excluded_reason: "peak_backlog is missing" }],
      },
    }));
    await open(run);
    expect(section(text.metrics)).toHaveTextContent("recovery time: no outage");
    expect(section(text.paretoTitle)).toHaveTextContent(
      "one against two on peak backlog: nothing accepted",
    );
    expect(rowsOf(table(text.ranking))).toEqual([
      ["one", text.notScored("peak_backlog is missing")],
    ]);
  });

  it("says why there is none", async () => {
    renderApp(runViewPath(recordedRun("conditional").id, "simulation"));
    expect(await screen.findByText(text.none)).toBeInTheDocument();
    expect(
      screen.getByText("no workload given: simulation and Pareto comparison not requested"),
    ).toBeInTheDocument();
  });

  it("waits for a run that is not finished", async () => {
    const run: Run = { ...recordedRun("cancelled"), status: "running" };
    renderApp(runViewPath(run.id, "simulation"), (_method, url) =>
      url === `/runs/${run.id}` ? ok(run) : undefined,
    );
    expect(await screen.findByText(runsText.notReady("Running"))).toBeInTheDocument();
  });
});

const CHARTS = 2;
/** One PageUp, then one more sample. */
const READ_AT = 11;
/** The middle of the plot, between its margins. */
const MIDDLE_X = 388;

describe("the values over time", () => {
  const run = recordedRun("solutions");
  const designs = namedDesigns(comparisonOf(run).designs);
  const slider = (title: string): HTMLElement =>
    screen.getByRole("slider", { name: text.explore(title) });
  const samples = designs[0]?.design.simulation.runs[0]?.series ?? [];

  it("draws a line per design, and the outages, in both charts", async () => {
    await open(run);
    [text.gap, text.storage].forEach((title) => {
      const chart = slider(title);
      expect(
        [...chart.querySelectorAll("[data-series]")].map((p) => p.getAttribute("data-series")),
      ).toEqual(designs.map(({ design }) => design.id));
      expect(chart.querySelectorAll("[data-window]")).toHaveLength(1);
      expect(chart).toHaveTextContent(text.outage.broker_outages);
    });
  });

  it("hides a design in both, and shows it again", async () => {
    const user = userEvent.setup();
    await open(run);
    const [first] = designs;
    const toggle = screen.getByRole("button", { name: first?.name });
    const lines = (): number => document.querySelectorAll("[data-series]").length;
    expect(toggle).toHaveAttribute("aria-pressed", "true");
    await user.click(toggle);
    expect(toggle).toHaveAttribute("aria-pressed", "false");
    expect(lines()).toBe((designs.length - 1) * CHARTS);
    expect(document.querySelector(`[data-series="${first?.design.id}"]`)).toBeNull();
    await user.click(toggle);
    expect(lines()).toBe(designs.length * CHARTS);
  });

  it("are read at a time with the keyboard", async () => {
    const user = userEvent.setup();
    await open(run);
    const chart = slider(text.storage);
    const read = (t: number): string =>
      [
        text.at(formatNumber(t)),
        ...designs.map(({ design, name }) =>
          text.value(
            name,
            formatBytes(
              design.simulation.runs[0]?.series?.find((p) => p.t_s === t)?.storage_bytes ?? null,
            ),
          ),
        ),
      ].join("; ");
    act(() => chart.focus());
    expect(chart).toHaveAttribute("aria-valuetext", read(0));
    await user.keyboard("{PageUp}{ArrowRight}{ArrowRight}{ArrowLeft}");
    expect(chart).toHaveAttribute("aria-valuetext", read(READ_AT));
    expect(chart).toHaveAttribute("aria-valuenow", "11");
    expect(within(chart).getByText(text.at("11"))).toBeInTheDocument();
    await user.keyboard("{End}");
    expect(chart).toHaveAttribute("aria-valuetext", read(samples.at(-1)?.t_s ?? 0));
    await user.tab();
    expect(within(chart).queryByText(text.at("60"))).toBeNull();
  });

  it("are read under the pointer", async () => {
    await open(run);
    const chart = slider(text.gap);
    const svg = chart.querySelector("svg") ?? chart;
    vi.spyOn(svg, "getBoundingClientRect").mockReturnValue(
      new DOMRect(0, 0, PLOT.width, PLOT.height),
    );
    // jsdom has no PointerEvent: a mouse event of that type has the same coordinates.
    fireEvent(svg, new MouseEvent("pointermove", { bubbles: true, clientX: MIDDLE_X }));
    expect(chart).toHaveAttribute("aria-valuenow", "30");
    expect(chart.querySelectorAll("[data-crosshair] circle")).toHaveLength(designs.length);
    fireEvent.pointerLeave(svg);
    expect(chart.querySelector("[data-crosshair]")).toBeNull();
  });

  it("are in a table too", async () => {
    await open(run);
    const summary = screen.getByText(text.table(text.gap));
    const details = summary.closest("details");
    if (details) details.open = true;
    fireEvent(details ?? summary, new Event("toggle"));
    const values = await screen.findByRole("table", { name: text.table(text.gap) });
    expect(rowsOf(values)).toEqual(
      samples.map(({ t_s }, i) => [
        formatNumber(t_s),
        ...designs.map(({ design }) =>
          formatNumber(design.simulation.runs[0]?.series?.[i]?.outstanding_gap ?? null),
        ),
      ]),
    );
  });
});
