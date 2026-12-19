// Renders the whole interface at a path, its API answered from the test fixtures that
// Keel wrote (tests/fixtures/report): the same reports the Rust tests check.
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, type RenderResult } from "@testing-library/react";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import type { ReactElement } from "react";
import { MemoryRouter, useLocation, useRoutes } from "react-router";
import { routes } from "@/app/routes";
import { ThemeProvider } from "@/app/theme";
import { TooltipProvider } from "@/components/ui/tooltip";
import type { DossierDetail, DossierList } from "@/lib/api";
import type { Report } from "@/report/types.gen";

export const FIXTURES = resolve(import.meta.dirname, "../../../tests/fixtures/report");

export const FIXTURE_REPORTS = ["presence-1", "presence-2"] as const;
export type FixtureReport = (typeof FIXTURE_REPORTS)[number];

/** A fixture's text, its line ends taken as "\n" (a Windows checkout may have "\r\n"). */
export function fixtureText(name: string): string {
  return readFileSync(resolve(FIXTURES, name), "utf8").replaceAll("\r\n", "\n");
}

const reports = new Map<string, Report>();

export function fixtureReport(id: FixtureReport): Report {
  const cached = reports.get(id);
  if (cached) return cached;
  // The fixture is a report Keel wrote: the schema test checks its shape.
  const r = JSON.parse(fixtureText(`${id}.report.json`)) as Report;
  reports.set(id, r);
  return r;
}

const TITLES: Readonly<Record<FixtureReport, string>> = {
  "presence-1": "Presence, 1 connection (demo)",
  "presence-2": "Presence, 2 connections (demo)",
};

export const RECOMMENDED = "separate+guarded+rec";

export function dossierDetail(id: FixtureReport): DossierDetail {
  const r = fixtureReport(id);
  return {
    id,
    title: TITLES[id],
    codebase: "demo-code",
    repositories: ["demo-framework"],
    sources: {
      digest: r.identity.sources?.digest ?? "",
      about: "demo",
      commit: "v1",
      citations: r.citations.length,
    },
    recommended: [RECOMMENDED],
    annotations: false,
    predictions: false,
    latest: { id, created_at: r.identity.created_at },
    reports: [
      {
        id,
        schema: 1,
        sketch: r.identity.sketch,
        created_at: r.identity.created_at,
        sets: r.sets.map((s) => ({ id: s.id, label: s.label, role: s.role })),
        reference: r.reference,
        sources_match: true,
      },
    ],
  };
}

function dossierList(): DossierList {
  return {
    configured: true,
    dossiers: FIXTURE_REPORTS.map((id) => ({
      id,
      title: TITLES[id],
      codebase: "demo-code",
      revision: "v1",
      reports: 1,
      latest: { id, created_at: fixtureReport(id).identity.created_at },
    })),
  };
}

const HTTP_OK = 200;

const ok = (body: unknown): Response =>
  new Response(JSON.stringify(body), {
    status: HTTP_OK,
    headers: { "Content-Type": "application/json" },
  });

const HTTP_NOT_FOUND = 404;

/** The API of `keel serve --dossiers`, for the two fixture dossiers. */
export function fakeApi(url: string): Response {
  const path = decodeURIComponent(url.split("?")[0] ?? "");
  const parts = path.split("/").filter(Boolean);
  const [, , id, what, report] = parts;
  const known = FIXTURE_REPORTS.find((f) => f === id);
  const answers: readonly [boolean, () => unknown][] = [
    [path === "/api/dossiers", dossierList],
    [known !== undefined && what === undefined, () => dossierDetail(known ?? "presence-1")],
    [
      known !== undefined && what === "reports" && report === known,
      () => fixtureReport(known ?? "presence-1"),
    ],
    [known !== undefined && what === "annotations", () => ({ annotations: [] })],
  ];
  const hit = answers.find(([match]) => match);
  return hit ? ok(hit[1]()) : new Response('{"errors":["not found"]}', { status: HTTP_NOT_FOUND });
}

export interface App extends RenderResult {
  /** The path the interface shows now. */
  readonly path: () => string;
}

/** The routes in a memory router: a data router would build fetch Requests, whose
 * AbortSignal jsdom and Node do not share. */
function Routed({ seen }: { readonly seen: { path: string } }): ReactElement | null {
  const element = useRoutes(routes);
  // Read by the test after each step: a plain object written during render.
  Object.assign(seen, { path: useLocation().pathname });
  return element;
}

export function renderApp(path: string): App {
  vi.stubGlobal("fetch", async (input: RequestInfo | URL): Promise<Response> =>
    fakeApi(String(input)),
  );
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const seen = { path };
  const ui: ReactElement = (
    <ThemeProvider>
      <QueryClientProvider client={client}>
        <TooltipProvider delayDuration={0}>
          <MemoryRouter initialEntries={[path]}>
            <Routed seen={seen} />
          </MemoryRouter>
        </TooltipProvider>
      </QueryClientProvider>
    </ThemeProvider>
  );
  return { ...render(ui), path: () => seen.path };
}
