// What keeps a form from being sent, or what Keel refused in it.
import type { ReactElement } from "react";

/** Brings an answer into view once it is there. */
export const show = (answer: HTMLElement | null): void =>
  answer?.scrollIntoView({ block: "nearest" });

export function Problems({
  title,
  problems,
}: {
  readonly title: string;
  readonly problems: readonly string[];
}): ReactElement {
  return (
    <div
      ref={show}
      role="alert"
      className="scroll-mb-20 space-y-2 rounded-lg border border-destructive p-4 text-sm"
    >
      <p className="font-semibold">{title}</p>
      <ul className="list-disc space-y-0.5 pl-5">
        {problems.map((p) => (
          <li key={p}>{p}</li>
        ))}
      </ul>
    </div>
  );
}
