// The names of a design's steps and workers, from the fields the engine gives. Every field
// that changes what a step or a worker does has its words: two designs never look the same.
import type { Protocol, ProtocolStep, ProtocolWorker } from "./types";

export interface StepWords {
  readonly title: string;
  readonly detail: string;
}

/** The words whose condition holds. */
function present(words: readonly (readonly [boolean | undefined, string])[]): string[] {
  return words.filter(([on]) => on).map(([, text]) => text);
}

function commitDetail(s: ProtocolStep): string {
  const parts = present([
    [s.check, "check"],
    [s.effect, "effect"],
    [s.outbox, "outbox row"],
    [s.history, "change history"],
  ]).join(" + ");
  return [parts || "commit", ...present([[s.swallows_errors, "a failed write ignored"]])].join(
    ", ",
  );
}

const guardDetail = (s: ProtocolStep): string => (s.guard ? "expected-version guard" : "unguarded");

const STEP_DETAILS: Readonly<Record<string, (s: ProtocolStep) => string>> = {
  read_check: () => "unlocked read",
  db_commit: commitDetail,
  append: guardDetail,
  journal: guardDetail,
  publish: () => "send event to broker",
  stage: () => "invisible staged event",
  release: () => "make staged event visible",
  dispatch: () => "row read and sent on the request path",
};

export function stepWords(s: ProtocolStep): StepWords {
  return { title: s.primitive.toUpperCase(), detail: STEP_DETAILS[s.primitive]?.(s) ?? "" };
}

/** A relay that replays from a position keeps the order by it. */
function relayMode(w: ProtocolWorker): string[] {
  return w.positional ? ["replay from position"] : present([[w.ordered, "ordered"]]);
}

function resolverMode(w: ProtocolWorker): string {
  if (w.fence) return "fenced";
  return w.wait ? "waits for evidence" : "discards on timeout";
}

interface WorkerWords {
  readonly name: string;
  readonly notes: readonly string[];
}

const expiry = (name: string, bounded: boolean | undefined, after: string): WorkerWords => ({
  name,
  notes: [bounded ? after : "unsafe"],
});

const WORKERS: Readonly<Record<string, (w: ProtocolWorker) => WorkerWords>> = {
  outbox_relay: (w) => ({
    name: "outbox relay",
    notes: [
      ...relayMode(w),
      ...present([
        [w.unconfirmed, "sends unconfirmed"],
        [w.gives_up, "gives up"],
        [w.skips_aged, "skips aged rows"],
      ]),
    ],
  }),
  outbox_cleanup: (w) => expiry("outbox cleanup", w.require_sent, "after send"),
  log_expiry: (w) => expiry("log expiry", w.require_projected, "after projection"),
  history_relay: (w) => ({ name: "history relay, CDC", notes: relayMode(w) }),
  history_expiry: (w) => expiry("history expiry", w.require_published, "after publish"),
  resolver: (w) => ({
    name: "resolver",
    notes: [
      resolverMode(w),
      ...present([
        [w.cleanup, "marker deleted after publish"],
        [w.ordered, "ordered"],
      ]),
    ],
  }),
  journal_relay: (w) => ({
    name: "journal relay",
    notes: present([
      [w.after_projection, "after projection"],
      [w.ordered, "ordered"],
    ]),
  }),
  journal_expiry: (w) => expiry("journal expiry", w.require_done, "after projection + publish"),
};

export function workerWords(w: ProtocolWorker): string {
  const { name, notes } = WORKERS[w.worker]?.(w) ?? {
    name: w.worker.replaceAll("_", " "),
    notes: [],
  };
  return notes.length ? `${name} (${notes.join(", ")})` : name;
}

/** The primitive by which each source of truth records its decision. */
const COMMIT_POINTS: Readonly<Record<string, string>> = {
  database: "db_commit",
  broker: "append",
  journal: "journal",
};

/** Whether the step is where the source of truth decides. */
export function isCommitPoint(authority: string, s: ProtocolStep): boolean {
  return COMMIT_POINTS[authority] === s.primitive;
}

/** A design's diagram in words, for those who cannot see it. */
export function diagramText(p: Protocol): string {
  const steps = p.steps.map((s) => {
    const { title, detail } = stepWords(s);
    const named = detail ? `${title} (${detail})` : title;
    return isCommitPoint(p.authority, s) ? `${named}, where the decision is made` : named;
  });
  const path = `Request path: ${steps.join(", then ")}.`;
  return p.workers.length
    ? `${path} In the background: ${p.workers.map(workerWords).join(", ")}.`
    : path;
}
