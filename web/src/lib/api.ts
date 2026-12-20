// The read-only API of `keel serve --dossiers` (src/dossier.rs). Every request goes to
// the page's own origin: the interface fetches nothing from anywhere else.
import { useQuery } from "@tanstack/react-query";
import type { Citation, Report } from "@/report/types.gen";

export class ApiError extends Error {
  readonly status: number;
  constructor(status: number, message: string) {
    super(message);
    this.status = status;
  }
}

async function getJson<T>(url: string): Promise<T> {
  const r = await fetch(url, { headers: { Accept: "application/json" } });
  if (!r.ok) {
    let message = `${r.status} ${r.statusText}`;
    try {
      const body = (await r.json()) as { errors?: string[] };
      if (body.errors?.length) message = body.errors.join("; ");
    } catch {
      // not JSON: keep the status line
    }
    throw new ApiError(r.status, message);
  }
  return (await r.json()) as T;
}

export interface LatestReport {
  id: string;
  created_at: string;
}

export interface DossierItem {
  id: string;
  title?: string;
  codebase?: string | null;
  revision?: string | null;
  reports?: number;
  latest?: LatestReport | null;
  error?: string;
}

export interface DossierList {
  configured: boolean;
  dossiers: DossierItem[];
}

export interface ReportSummary {
  id: string;
  schema?: number;
  sketch?: string;
  as_built?: string;
  created_at?: string;
  max_states?: number;
  designs?: number;
  scenarios?: number;
  sets?: { id: string; label: string; role: string }[];
  reference?: string | null;
  sources_digest?: string | null;
  sources_match?: boolean;
  error?: string;
}

export interface DossierDetail {
  id: string;
  title: string;
  codebase: string | null;
  repositories: string[];
  sources: { digest: string; about: string; commit: string | null; citations: number } | null;
  recommended: string[];
  annotations: boolean;
  predictions: boolean;
  latest: LatestReport | null;
  reports: ReportSummary[];
}

/** Where a citation's quote is: at the cited lines, elsewhere in the file, nowhere, or
 * not checked (no line or quote, or its file could not be read). */
export type CitationState = "found" | "elsewhere" | "missing" | "unreadable";

/** A citation checked, as `keel sources check --json` writes it (src/sourcing.rs). */
export interface CitationCheck {
  readonly id: string;
  readonly fact: string;
  /** As the text outputs write it: `src/a.ts:12-14`. */
  readonly citation: string;
  readonly state: CitationState;
  /** The lines the quote starts at when it is elsewhere. */
  readonly lines: readonly number[];
  /** Why it is not found, or why it could not be checked. */
  readonly detail: string;
}

export interface Excerpt {
  readonly citation: Citation;
  readonly repository: string | null;
  /** Where the file was read; null when the citation names no line or no revision. */
  readonly revision: string | null;
  readonly path: string | null;
  readonly language: string | null;
  /** The first line shown; null when no line is shown. */
  readonly first: number | null;
  readonly lines: readonly string[];
  readonly highlight: { readonly from: number; readonly to: number } | null;
  readonly quote: string | null;
  readonly check: CitationCheck;
  readonly state: CitationState;
}

export interface Annotation {
  design: string;
  scenario: string;
  set?: string;
  step: number;
  text: string;
  author?: string;
  date?: string;
}

const enc = encodeURIComponent;

/** How long a report no screen shows stays in memory. */
const REPORT_CACHE_MS = 600_000;

export const api = {
  dossiers: () => getJson<DossierList>("/api/dossiers"),
  dossier: (id: string) => getJson<DossierDetail>(`/api/dossiers/${enc(id)}`),
  report: (id: string, report: string) =>
    getJson<Report>(`/api/dossiers/${enc(id)}/reports/${enc(report)}`),
  excerpt: (id: string, citation: string, report: string) =>
    getJson<Excerpt>(
      `/api/dossiers/${enc(id)}/excerpt?citation=${enc(citation)}&report=${enc(report)}`,
    ),
  annotations: (id: string) =>
    getJson<{ annotations: Annotation[] }>(`/api/dossiers/${enc(id)}/annotations`),
};

export function useDossiers() {
  return useQuery({ queryKey: ["dossiers"], queryFn: api.dossiers });
}

export function useDossier(id: string | undefined) {
  return useQuery({
    queryKey: ["dossier", id],
    queryFn: () => api.dossier(id ?? ""),
    enabled: id !== undefined,
  });
}

/** A report never changes once written: it is fetched once. */
export function useReport(id: string | undefined, report: string | undefined) {
  return useQuery({
    queryKey: ["report", id, report],
    queryFn: () => api.report(id ?? "", report ?? ""),
    enabled: id !== undefined && report !== undefined,
    staleTime: Infinity,
    gcTime: REPORT_CACHE_MS,
  });
}

export function useExcerpt(id: string, citation: string | undefined, report: string) {
  return useQuery({
    queryKey: ["excerpt", id, report, citation],
    queryFn: () => api.excerpt(id, citation ?? "", report),
    enabled: citation !== undefined,
    staleTime: Infinity,
    retry: false,
  });
}

export function useAnnotations(id: string | undefined, enabled: boolean) {
  return useQuery({
    queryKey: ["annotations", id],
    queryFn: () => api.annotations(id ?? ""),
    enabled: id !== undefined && enabled,
  });
}
