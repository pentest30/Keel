// The runs of the decision workflow, through the API at the root (src/server.rs).
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { getJson, postJson } from "@/lib/http";
import type { CandidateDetail, CandidatePage, Run, RunStatus, RunSummary } from "./types";

const enc = encodeURIComponent;

/** How often an unfinished run is read again. */
const POLL_MS = 800;

/** The candidates a page of the table holds. */
export const PAGE_SIZE = 50;

export interface CandidateFilter {
  readonly verdict: string;
  readonly q: string;
  /** Counted from 1. */
  readonly page: number;
}

const UNFINISHED: readonly RunStatus[] = ["queued", "running"];

export function unfinished(status: RunStatus): boolean {
  return UNFINISHED.includes(status);
}

function candidatesUrl(run: string, f: CandidateFilter): string {
  const offset = (f.page - 1) * PAGE_SIZE;
  return `/runs/${enc(run)}/candidates?verdict=${enc(f.verdict)}&q=${enc(f.q)}&offset=${offset}&limit=${PAGE_SIZE}`;
}

const RUNS_KEY = ["runs"] as const;
const runKey = (id: string | undefined): readonly unknown[] => ["run", id];

/** Every run, the latest first; read again while one is unfinished. */
export function useRuns() {
  return useQuery({
    queryKey: RUNS_KEY,
    queryFn: async () => (await getJson<{ readonly runs: readonly RunSummary[] }>("/runs")).runs,
    refetchInterval: (q) => (q.state.data?.some((r) => unfinished(r.status)) ? POLL_MS : false),
  });
}

/** One run, read again until it finishes. */
export function useRun(id: string | undefined) {
  return useQuery({
    queryKey: runKey(id),
    queryFn: () => getJson<Run>(`/runs/${enc(id ?? "")}`),
    enabled: id !== undefined,
    refetchInterval: (q) => (q.state.data && unfinished(q.state.data.status) ? POLL_MS : false),
  });
}

export function useCandidates(run: string, filter: CandidateFilter) {
  return useQuery({
    queryKey: ["candidates", run, filter],
    queryFn: () => getJson<CandidatePage>(candidatesUrl(run, filter)),
    placeholderData: (before) => before,
  });
}

/** One candidate, verified in full: Keel computes it when it is asked for. */
export function useCandidate(run: string, candidate: string) {
  return useQuery({
    queryKey: ["candidate", run, candidate],
    queryFn: () => getJson<CandidateDetail>(`/runs/${enc(run)}/candidates/${enc(candidate)}`),
    staleTime: Infinity,
    retry: false,
  });
}

/** Asks for a run to stop; what it finished is kept. */
export function useCancelRun(id: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: () => postJson<RunSummary>(`/runs/${enc(id)}/cancel`),
    onSettled: async () => {
      await client.invalidateQueries({ queryKey: runKey(id) });
      await client.invalidateQueries({ queryKey: RUNS_KEY });
    },
  });
}
