// The text of the candidates' filter, between what is typed and what the address says.
import { useEffect, useState } from "react";

/** How long the filter waits for the next key before it asks the server. */
export const DEBOUNCE_MS = 250;

/** The text of the filter: what the address says, which a link or the browser's history can
 * change, and what is typed over it. The address repeats the texts asked for, sometimes after
 * the next one was: typing goes on through those changes, and each is forgotten with its own. */
export function useFilterText(
  q: string,
  ask: (q: string) => void,
): [string, (typed: string) => void] {
  const [typed, setTyped] = useState(q);
  const [asked, setAsked] = useState<readonly string[]>([]);
  const [seen, setSeen] = useState(q);
  if (q !== seen) {
    setSeen(q);
    setAsked(asked.slice(asked.indexOf(q) + 1 || asked.length));
    if (!asked.includes(q)) setTyped(q);
  }
  useEffect(() => {
    if (typed === q) return undefined;
    const timer = setTimeout(() => {
      setAsked((before) => [...before, typed]);
      ask(typed);
    }, DEBOUNCE_MS);
    return () => clearTimeout(timer);
  }, [typed, q, ask]);
  return [typed, setTyped];
}
