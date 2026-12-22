// The form that starts a run, for its tests: opened at a path, with what it sends recorded.
import { screen } from "@testing-library/react";
import userEvent, { type UserEvent } from "@testing-library/user-event";
import { problemText as text } from "@/messages/problem";
import { type Answer, type App, ok, renderApp } from "./app";
import { recordedMeta, recordedPost, recordedRuns } from "./runs";

const meta = recordedMeta();

/** What the previous interface sent for a template left as it is. */
export const untouched = (template: string): unknown => ({
  problem: meta.scenarios[template],
  workload: meta.workload_presets["outage-benchmark"],
  objectives: [],
  weights: [],
  workload_sensitivity: false,
  include: [],
});

export interface Sent {
  readonly url: string;
  readonly body: unknown;
}

export interface Form extends App {
  readonly user: UserEvent;
  /** The POSTs so far, the last one last. */
  readonly sent: readonly Sent[];
}

/** A button by its text: a search by role reads the whole form each time. */
const BUTTON = { selector: "button" };

const runPost: Answer = () => ok(recordedRuns().find((r) => r.id === "run-00001"));

/** The form at a path; what it sends is recorded, then answered. */
export async function form(path: string, answer: Answer = runPost): Promise<Form> {
  const sent: Sent[] = [];
  const user = userEvent.setup();
  const app = renderApp(path, (method, url, body) => {
    if (method !== "POST") return undefined;
    sent.push({ url, body: JSON.parse(body) as unknown });
    return answer(method, url, body);
  });
  await screen.findByText(text.validate, BUTTON);
  return { ...app, user, sent };
}

export const click = async (f: Form, name: string): Promise<void> =>
  f.user.click(screen.getByText(name, BUTTON));

/** Sends the form, which Keel refuses, and gives what it sent. */
export async function sending(f: Form, button: string = text.start): Promise<unknown> {
  await click(f, button);
  return f.sent.at(-1)?.body;
}

export type Path = readonly string[];

/** A copy with one value set, or removed when it is undefined. */
export function withAt(value: unknown, [key = "", ...rest]: Path, to: unknown): unknown {
  const before = value as Readonly<Record<string, unknown>>; // the paths below name objects
  const next = rest.length ? withAt(before[key], rest, to) : to;
  const others = Object.entries(before).filter(([k]) => k !== key);
  return Object.fromEntries(next === undefined ? others : [...others, [key, next]]);
}

/** Keel refuses the run: the form stays, and can send again. */
export const refuse: Answer = () => recordedPost("an invalid run");
