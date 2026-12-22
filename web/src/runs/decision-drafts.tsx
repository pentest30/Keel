// The decision being written for each run. It lasts as long as the tab, so that the simulation
// can be read again meanwhile.
import { createContext, type ReactElement, type ReactNode, useContext, useState } from "react";
import { type DecisionForm, startingForm } from "./decision";
import type { Run } from "./types";

type Forms = Readonly<Record<string, DecisionForm | undefined>>;

const FormsContext = createContext<{
  readonly forms: Forms;
  readonly change: (to: (forms: Forms) => Forms) => void;
}>({ forms: {}, change: () => undefined });

export function DecisionDraftsProvider({
  children,
}: {
  readonly children: ReactNode;
}): ReactElement {
  const [forms, change] = useState<Forms>({});
  return <FormsContext value={{ forms, change }}>{children}</FormsContext>;
}

export interface DecisionDraft {
  readonly form: DecisionForm;
  readonly edit: (change: Partial<DecisionForm>) => void;
  /** Starts again from the latest decision. */
  readonly reset: () => void;
}

export function useDecisionDraft({ id, decisions }: Run): DecisionDraft {
  const { forms, change } = useContext(FormsContext);
  const start = startingForm(decisions);
  return {
    form: forms[id] ?? start,
    edit: (to) => change((all) => ({ ...all, [id]: { ...(all[id] ?? start), ...to } })),
    reset: () => change((all) => ({ ...all, [id]: undefined })),
  };
}
