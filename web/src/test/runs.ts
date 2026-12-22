// What the runs' API answered when Keel recorded it (tests/fixtures/run): one file per case,
// each a map from a request's path to its answer. tests/run_fixtures.rs writes and checks them.
import { readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import type { CandidateDetail, CandidatePage, Run, RunSummary, Synthesis } from "@/runs/types";

const DIR = resolve(import.meta.dirname, "../../../tests/fixtures/run");

type Answers = Readonly<Record<string, unknown>>;

export type RunCase =
  | "solutions"
  | "cancelled"
  | "saturated"
  | "conditional"
  | "no-solution"
  | "unknown"
  | "inconclusive"
  | "reproduced"
  | "differs";

const read = (file: string): Answers =>
  JSON.parse(readFileSync(resolve(DIR, file), "utf8")) as Answers; // a map, by construction

const cache = new Map<string, Answers>();

function answersOf(file: string): Answers {
  const known = cache.get(file);
  if (known) return known;
  const answers = read(file);
  cache.set(file, answers);
  return answers;
}

/** Every recorded answer, by its path. */
export function recordedAnswers(): Answers {
  const known = cache.get("");
  if (known) return known;
  const all: Answers = Object.assign({}, ...readdirSync(DIR).map(answersOf));
  cache.set("", all);
  return all;
}

const RUN_PATH_PARTS = 3;

/** The run of a case, as `GET /runs/{id}` answered it. */
export function recordedRun(name: RunCase): Run {
  const answers = answersOf(`${name}.json`);
  const path = Object.keys(answers).find(
    (p) => p.split("/").length === RUN_PATH_PARTS && !p.includes("?"),
  );
  return answers[path ?? ""] as Run; // recorded from that route
}

export function recordedSynthesis(name: RunCase): Synthesis {
  const synthesis = recordedRun(name).results.synthesis;
  if (!synthesis) throw new Error(`the run ${name} has no synthesis`);
  return synthesis;
}

export function recordedRuns(): readonly RunSummary[] {
  const answer = answersOf("server.json")["/runs"] as { readonly runs: readonly RunSummary[] };
  return answer.runs;
}

export function recordedCandidate(run: string, id: string): CandidateDetail {
  const path = `/runs/${run}/candidates/${encodeURIComponent(id)}`;
  return recordedAnswers()[path] as CandidateDetail; // recorded from that route
}

export function recordedPage(run: string, query: string): CandidatePage {
  return recordedAnswers()[`/runs/${run}/candidates?${query}`] as CandidatePage;
}
