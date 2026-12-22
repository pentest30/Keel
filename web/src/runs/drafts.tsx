// The inputs being prepared, by where they started: a template or a run. They last as long as
// the tab, so that another screen can be looked at meanwhile.
import { createContext, type ReactElement, type ReactNode, useContext, useState } from "react";
import type { Problem, RunRequest, Workload } from "./types";

/** What a text field holds while it is not the value it stands for. */
export interface Typed {
  readonly text: string;
  /** Why the text is not a value; none while it is one, or not read yet. */
  readonly error: string | null;
}

export interface Draft {
  readonly request: RunRequest;
  readonly typed: Readonly<Record<string, Typed>>;
}

/** The part of the request a field belongs to: its id starts with it. */
export type Part = "problem" | "workload" | "objectives";

type Drafts = Readonly<Record<string, Draft>>;

const DraftsContext = createContext<{
  readonly drafts: Drafts;
  readonly change: (to: (drafts: Drafts) => Drafts) => void;
}>({ drafts: {}, change: () => undefined });

export function DraftsProvider({ children }: { readonly children: ReactNode }): ReactElement {
  const [drafts, change] = useState<Drafts>({});
  return <DraftsContext value={{ drafts, change }}>{children}</DraftsContext>;
}

function omit<T>(from: Readonly<Record<string, T>>, drop: (key: string) => boolean) {
  return Object.fromEntries(Object.entries(from).filter(([key]) => !drop(key)));
}

/** What is wrong in the fields of these parts. Without a workload nothing is compared: the
 * objectives are not shown, and what their fields hold does not count. */
export function wrongIn({ typed, request }: Draft, parts: readonly Part[]): readonly string[] {
  const counted = parts.filter((part) => part !== "objectives" || request.workload);
  return Object.entries(typed)
    .filter(([id]) => counted.some((part) => id.startsWith(`${part}.`)))
    .flatMap(([, { error }]) => (error === null ? [] : [error]));
}

export interface Editor {
  readonly draft: Draft;
  readonly changed: boolean;
  /** Changes the request. */
  readonly edit: (to: (request: RunRequest) => RunRequest) => void;
  /** Keeps what a field holds, until it is settled. */
  readonly type: (field: string, typed: Typed) => void;
  /** Lets a field show its value again. */
  readonly settle: (field: string) => void;
  /** Puts another problem or workload in place of the one there, and of what its fields hold.
   * The draft can move to another key with it. */
  readonly replace: (
    part: "problem" | "workload",
    value: Problem | Workload | null,
    moveTo?: string,
  ) => void;
  readonly reset: () => void;
}

/** The draft of a key, which starts from a request. */
export function useDraft(key: string, start: RunRequest): Editor {
  const { drafts, change } = useContext(DraftsContext);
  const known = drafts[key];
  const update = (to: (draft: Draft) => Draft, at = key): void =>
    change((all) => ({
      ...omit(all, (k) => k === key),
      [at]: to(all[key] ?? { request: start, typed: {} }),
    }));
  return {
    draft: known ?? { request: start, typed: {} },
    changed: known !== undefined,
    edit: (to) => update((d) => ({ ...d, request: to(d.request) })),
    type: (field, typed) => update((d) => ({ ...d, typed: { ...d.typed, [field]: typed } })),
    settle: (field) => update((d) => ({ ...d, typed: omit(d.typed, (id) => id === field) })),
    replace: (part, value, moveTo) =>
      update(
        (d) => ({
          request: { ...d.request, [part]: value },
          typed: omit(d.typed, (id) => id.startsWith(`${part}.`)),
        }),
        moveTo,
      ),
    reset: () => change((all) => omit(all, (k) => k === key)),
  };
}
