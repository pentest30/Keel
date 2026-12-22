// Renders the whole interface at a path, its API answered from the test fixtures that Keel
// wrote (tests/fixtures/report, tests/fixtures/run): the Rust tests check the same files.
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, render, type RenderResult } from "@testing-library/react";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import type { ReactElement } from "react";
import { MemoryRouter, useLocation, useNavigate, useRoutes } from "react-router";
import { routes } from "@/app/routes";
import { ThemeProvider } from "@/app/theme";
import { TooltipProvider } from "@/components/ui/tooltip";
import type { Annotation, DossierDetail, DossierList, Excerpt } from "@/lib/api";
import type { Report } from "@/report/types.gen";
import { recordedAnswers } from "./runs";
// The interface loads these when a run opens: loaded here first, so that no test waits for it.
import "@/screens/runs";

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

/** A report of each dossier other than its latest: the same fixture, by another id. */
export const OLDER_REPORT = "older";

/** The dossier with an annotations file, and its one note (as e2e/demo-dossiers.mjs). */
export const ANNOTATED: FixtureReport = "presence-1";
const ANNOTATED_STEP = 3;
export const ANNOTATION: Annotation = {
  design: "separate+loaded",
  scenario: "manual",
  step: ANNOTATED_STEP,
  text: "Demo annotation: the analyst's note on this step, shown as theirs.",
  author: "analyst",
};

/** Lines shown around a citation's, as `keel serve` does. */
const CONTEXT_LINES = 3;
const REPOSITORY_SEPARATOR = "@";
const PATH_SEPARATOR = ":";

/** A citation's excerpt read from the demo code bases the fixtures cite, as `keel serve`
 * reads it from their clones: the plain paths in demo-code at v1, the others in their
 * repository at the revision they name. */
export function fakeExcerpt(report: Report, id: string): Excerpt | undefined {
  const c = report.citations.find((x) => x.id === id);
  if (!c || c.line === undefined) return undefined;
  const named = c.source.includes(REPOSITORY_SEPARATOR);
  const [where = "", path = c.source] = named ? c.source.split(PATH_SEPARATOR) : ["", c.source];
  const [repository, revision = "v1"] = named ? where.split(REPOSITORY_SEPARATOR) : [];
  const dir = repository ?? "demo-code";
  const all = fixtureText(`${dir}/${path}`).split("\n");
  const from = c.line;
  const to = c.end_line ?? c.line;
  const first = Math.max(from - CONTEXT_LINES, 1);
  const last = Math.min(to + CONTEXT_LINES, all.length);
  return {
    citation: c,
    repository: repository ?? null,
    revision,
    path,
    language: "typescript",
    first,
    lines: all.slice(first - 1, last),
    highlight: { from, to },
    quote: null,
    check: { id: c.id, fact: c.fact, citation: c.text, state: "found", lines: [], detail: "" },
    state: "found",
  };
}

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
    annotations: id === ANNOTATED,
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

export const ok = (body: unknown): Response =>
  new Response(JSON.stringify(body), {
    status: HTTP_OK,
    headers: { "Content-Type": "application/json" },
  });

const HTTP_NOT_FOUND = 404;

/** The API of `keel serve --dossiers`, for the two fixture dossiers, and that of the runs. */
export function fakeApi(url: string): Response {
  const recorded = recordedAnswers()[url];
  if (recorded !== undefined) return ok(recorded);
  const [rawPath = "", query = ""] = url.split("?");
  const path = decodeURIComponent(rawPath);
  const citation = new URLSearchParams(query).get("citation") ?? "";
  const parts = path.split("/").filter(Boolean);
  const [, , id, what, report] = parts;
  const known = FIXTURE_REPORTS.find((f) => f === id);
  const answers: readonly [boolean, () => unknown][] = [
    [path === "/api/dossiers", dossierList],
    [known !== undefined && what === undefined, () => dossierDetail(known ?? "presence-1")],
    [
      known !== undefined && what === "reports" && (report === known || report === OLDER_REPORT),
      () => fixtureReport(known ?? "presence-1"),
    ],
    [
      known !== undefined && what === "annotations",
      () => ({ annotations: known === ANNOTATED ? [ANNOTATION] : [] }),
    ],
    [
      known !== undefined &&
        what === "excerpt" &&
        fakeExcerpt(fixtureReport(known), citation) !== undefined,
      () => fakeExcerpt(fixtureReport(known ?? "presence-1"), citation),
    ],
  ];
  const hit = answers.find(([match]) => match);
  return hit ? ok(hit[1]()) : new Response('{"errors":["not found"]}', { status: HTTP_NOT_FOUND });
}

/** Matches an accessible name, or a text, by how it starts. */
export function startsWith(start: string): (text: string) => boolean {
  return (text) => text.startsWith(start);
}

/** Matches an accessible name by a part of it. */
export function contains(part: string): (text: string) => boolean {
  return (text) => text.includes(part);
}

/** Answers a request in place of the fixtures, or leaves it to them. The body is what a POST
 * sends, as text. */
export type Answer = (method: string, url: string, body: string) => Response | undefined;

export interface App extends RenderResult {
  /** The path the interface shows now. */
  readonly path: () => string;
  /** The path and the query the interface shows now. */
  readonly url: () => string;
  /** The browser's Back (-1) and Forward (1). */
  readonly go: (delta: number) => void;
}

interface Seen {
  path: string;
  url: string;
  go: (delta: number) => void;
}

/** The routes in a memory router: a data router would build fetch Requests, whose
 * AbortSignal jsdom and Node do not share. */
function Routed({ seen }: { readonly seen: Seen }): ReactElement | null {
  const element = useRoutes(routes);
  // Read by the test after each step: a plain object written during render.
  const { pathname, search } = useLocation();
  const navigate = useNavigate();
  Object.assign(seen, {
    path: pathname,
    url: `${pathname}${search}`,
    go: (delta: number) => void navigate(delta),
  });
  return element;
}

export function renderApp(path: string, answer: Answer = () => undefined): App {
  vi.stubGlobal(
    "fetch",
    async (input: RequestInfo | URL, init?: RequestInit): Promise<Response> =>
      answer(init?.method ?? "GET", String(input), String(init?.body ?? "")) ??
      fakeApi(String(input)),
  );
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const seen: Seen = { path, url: path, go: () => undefined };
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
  return {
    ...render(ui),
    path: () => seen.path,
    url: () => seen.url,
    go: (delta) => act(() => seen.go(delta)),
  };
}
