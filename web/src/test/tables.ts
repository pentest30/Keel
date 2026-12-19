// The verdict tables of Keel's text output (the `.tables.txt` fixtures), each with the line
// that says which values of the hypotheses it is under, and the cells a screen shows: what
// the screens' tests compare, so that what the interface shows is checked against the CLI
// and not against the report it reads.
import type { VerdictKind } from "@/report/model";

/** The words of the text output's tables, as the symbols draw them. */
const TEXT_VERDICTS: Readonly<Record<string, VerdictKind>> = {
  holds: "holds",
  FAILS: "fails",
  CONDITIONAL: "conditional",
  inconclusive: "inconclusive",
};

export type Cells = ReadonlyMap<string, VerdictKind>;

export interface TextTable {
  /** The line before the table: the sketch, its bounds and the values it is under. */
  readonly header: string;
  readonly cells: Cells;
}

// Runs of blanks between the words of a table line: "design  a  b" splits into
// ["design", "a", "b"]; "a" alone is not split.
// https://regex101.com/?flavor=javascript&regex=%5Cs%2B&flags=g&testString=design%20%20a%20%20b%0Aa
const BLANKS = /\s+/;

export const at = (design: string, scenario: string): string => `${design} | ${scenario}`;

function cellsOf(lines: readonly string[]): Cells {
  const [head = "", ...rows] = lines;
  const columns = head.split(BLANKS).slice(1);
  return new Map(
    rows.flatMap((row) => {
      const [code = "", ...words] = row.split(BLANKS);
      return words.map((w, i): [string, VerdictKind] => [
        at(code, columns[i] ?? ""),
        TEXT_VERDICTS[w] ?? "none",
      ]);
    }),
  );
}

/** The verdict tables of a text output: each from its `design` line to the blank line,
 * with the line before it. */
export function textTables(text: string): TextTable[] {
  return text
    .split("\n\n")
    .map((b) => b.split("\n").filter(Boolean))
    .filter((lines) => lines.some((l) => l.startsWith("design ")))
    .map((lines) => {
      const start = lines.findIndex((l) => l.startsWith("design "));
      return { header: lines.slice(0, start).join(" "), cells: cellsOf(lines.slice(start)) };
    });
}

/** The values a table's header gives the hypotheses, or undefined when it gives none (the
 * table of every value at once, CONDITIONAL where they differ). */
export function headerValues(
  header: string,
  keys: readonly string[],
): Readonly<Record<string, boolean>> | undefined {
  const pairs = keys.flatMap((k): [string, boolean][] => {
    if (header.includes(`, ${k} assumed`)) return [[k, true]];
    if (header.includes(`, ${k} withdrawn`)) return [[k, false]];
    return [];
  });
  return pairs.length === keys.length ? Object.fromEntries(pairs) : undefined;
}

/** The cells the page shows, as VerdictCell marks them. */
export function shownCells(root: ParentNode = document): Cells {
  const cells = root.querySelectorAll<HTMLElement>("[data-verdict]");
  return new Map(
    [...cells].map((el): [string, VerdictKind] => [
      at(el.dataset.design ?? "", el.dataset.scenario ?? ""),
      (el.dataset.verdict ?? "none") as VerdictKind, // written by VerdictCell from a VerdictKind
    ]),
  );
}

/** The cells of the page that VerdictCell marks as changed. */
export function changedCells(root: ParentNode = document): string[] {
  const cells = root.querySelectorAll<HTMLElement>("[data-verdict][data-changed]");
  return [...cells].map((el) => at(el.dataset.design ?? "", el.dataset.scenario ?? ""));
}

/** The cells whose verdict in one table is not the one of another. */
export function differing(base: Cells, other: Cells): string[] {
  return [...other].filter(([k, v]) => base.get(k) !== v).map(([k]) => k);
}
