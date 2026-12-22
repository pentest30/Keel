// The header every screen of a run shows: what the run is, how far it is, its cancellation,
// and how it compares with the bundle it reproduces.
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { en } from "@/messages/en";
import { runsText } from "@/messages/runs";
import { RUN_NAV } from "@/runs/paths";
import type { Run } from "@/runs/types";
import { ok, renderApp } from "@/test/app";
import { recordedRun } from "@/test/runs";

const DONE = 1200;
const TOTAL = 3636;
const HTTP_CONFLICT = 409;

const RUNNING: Run = {
  ...recordedRun("no-solution"),
  status: "running",
  elapsed_ms: null,
  progress: { phase: "verifying candidates", done: DONE, total: TOTAL },
  results: { synthesis: null, comparison: null, comparison_errors: [], partial: false },
};
const RUN_URL = `/runs/${RUNNING.id}`;
const PAGE = `/r/${RUNNING.id}/candidates`;

const header = async (): Promise<HTMLElement> =>
  screen.findByRole("region", { name: runsText.run });

describe("the header of a run", () => {
  it("says what the run is", async () => {
    const run = recordedRun("solutions");
    renderApp(`/r/${run.id}/candidates`);
    const h = within(await header());
    const created = runsText.date(run.created_at_unix_s);
    [run.id, run.input_hash, run.engine_version, created, "Completed", "3.6 s"].forEach((t) =>
      expect(h.getByText(t)).toBeInTheDocument(),
    );
    expect(h.getByText(run.request.problem.name)).toBeInTheDocument();
    expect(h.queryByRole("button", { name: runsText.cancel })).not.toBeInTheDocument();
  });

  it("follows a running run, and shows its results when it finishes", async () => {
    const seen = { reads: 0 };
    renderApp(PAGE, (_, url) => {
      if (url !== RUN_URL) return undefined;
      seen.reads += 1;
      return seen.reads === 1 ? ok(RUNNING) : undefined;
    });
    const h = within(await header());
    const bar = h.getByRole("progressbar", { name: runsText.progress });
    expect(bar).toHaveAttribute("value", String(DONE));
    expect(bar).toHaveAttribute("max", String(TOTAL));
    expect(h.getByText("verifying candidates: 1,200 of 3,636")).toBeInTheDocument();
    expect(screen.getByText(runsText.notReady("Running"))).toBeInTheDocument();

    expect(
      await screen.findByRole("heading", { name: runsText.outcomeOf.no_valid_solution }),
    ).toBeInTheDocument();
    expect(screen.queryByRole("progressbar")).not.toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveTextContent(`${RUNNING.id}: completed`);
  });

  it("asks Keel to cancel a running run", async () => {
    const posts: string[] = [];
    const user = userEvent.setup();
    renderApp(PAGE, (method, url) => {
      if (method === "POST") {
        posts.push(url);
        return ok({ ...RUNNING });
      }
      return url === RUN_URL ? ok(RUNNING) : undefined;
    });
    await user.click(await screen.findByRole("button", { name: runsText.cancel }));
    expect(await screen.findByText(runsText.cancelling)).toBeInTheDocument();
    expect(posts).toEqual([`${RUN_URL}/cancel`]);
    expect(screen.getByRole("button", { name: runsText.cancel })).toBeDisabled();
  });

  it("says why a run cannot be cancelled", async () => {
    const user = userEvent.setup();
    const refused = "run already finished (Completed)";
    renderApp(PAGE, (method, url) => {
      if (method === "POST") {
        return new Response(JSON.stringify({ errors: [refused] }), { status: HTTP_CONFLICT });
      }
      return url === RUN_URL ? ok(RUNNING) : undefined;
    });
    await user.click(await screen.findByRole("button", { name: runsText.cancel }));
    expect(await screen.findByRole("alert")).toHaveTextContent(refused);
  });

  it("says that a cancelled run's results are partial", async () => {
    const run = recordedRun("cancelled");
    renderApp(`/r/${run.id}/candidates`);
    const h = within(await header());
    expect(h.getByText(runsText.partial)).toBeInTheDocument();
    expect(screen.getByText("cancelled before it started")).toBeInTheDocument();
  });

  it("shows the error of an interrupted run", async () => {
    const error = "the server stopped before this run finished";
    renderApp(PAGE, (_, url) =>
      url === RUN_URL
        ? ok({ ...RUNNING, status: "interrupted", progress: null, error })
        : undefined,
    );
    expect(await within(await header()).findByText(error)).toBeInTheDocument();
  });

  it.each([
    ["reproduced", runsText.identical],
    ["differs", runsText.differs],
  ] as const)("says how the bundle of the run %s compares", async (name, verdict) => {
    const run = recordedRun(name);
    renderApp(`/r/${run.id}/candidates`);
    const h = within(await header());
    expect(h.getByText(verdict)).toBeInTheDocument();
    run.reproduction?.differences.forEach((d) => expect(h.getByText(d)).toBeInTheDocument());
  });

  it("says that a run does not exist", async () => {
    renderApp("/r/run-99999/candidates");
    expect(await screen.findByRole("alert")).toHaveTextContent("run-99999");
  });
});

describe("the sections of a run", () => {
  it.each(RUN_NAV)("open the view $label", async ({ label }) => {
    renderApp("/r/run-00001/candidates");
    await header();
    const nav = within(screen.getByRole("navigation", { name: en.app.screens }));
    await userEvent.setup().click(nav.getByRole("link", { name: label }));
    expect(await screen.findByRole("heading", { level: 1, name: label })).toBeInTheDocument();
    expect(nav.getByRole("link", { name: label })).toHaveAttribute("aria-current", "page");
  });

  it("names the run and the screen in the breadcrumb", async () => {
    renderApp("/r/run-00001/candidates");
    const trail = await screen.findByRole("navigation", { name: "breadcrumb" });
    await waitFor(() => expect(trail).toHaveTextContent("run-00001"));
    expect(trail).toHaveTextContent("Candidates");
  });
});
