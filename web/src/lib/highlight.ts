// Colours the lines of a code excerpt with highlight.js, bundled: no stylesheet or script
// comes from anywhere else. The whole excerpt is highlighted at once, so that a comment or
// a string over several lines keeps its colour, then cut back into lines.
import hljs from "highlight.js/lib/core";
import type { LanguageFn } from "highlight.js";
import bash from "highlight.js/lib/languages/bash";
import csharp from "highlight.js/lib/languages/csharp";
import go from "highlight.js/lib/languages/go";
import java from "highlight.js/lib/languages/java";
import javascript from "highlight.js/lib/languages/javascript";
import json from "highlight.js/lib/languages/json";
import kotlin from "highlight.js/lib/languages/kotlin";
import markdown from "highlight.js/lib/languages/markdown";
import python from "highlight.js/lib/languages/python";
import ruby from "highlight.js/lib/languages/ruby";
import rust from "highlight.js/lib/languages/rust";
import sql from "highlight.js/lib/languages/sql";
import typescript from "highlight.js/lib/languages/typescript";
import xml from "highlight.js/lib/languages/xml";
import yaml from "highlight.js/lib/languages/yaml";

/** The languages `keel serve` names for an excerpt (src/dossier.rs, `language`). */
const LANGUAGES: Readonly<Record<string, LanguageFn>> = {
  bash,
  csharp,
  go,
  java,
  javascript,
  json,
  kotlin,
  markdown,
  python,
  ruby,
  rust,
  sql,
  typescript,
  xml,
  yaml,
};

Object.entries(LANGUAGES).forEach(([name, fn]) => hljs.registerLanguage(name, fn));

// A span tag of highlight.js's output, opening or closing: `<span class="hljs-keyword">`
// and `</span>` match; the escaped text `&lt;span&gt;` does not.
// https://regex101.com/?flavor=javascript&regex=(%3Cspan%5B%5E%3E%5D*%3E%7C%3C%5C%2Fspan%3E)&flags=g&testString=%3Cspan%20class%3D%22hljs-keyword%22%3Econst%3C%2Fspan%3E%20%26lt%3Bspan%26gt%3B
const SPAN_TAG = /(<span[^>]*>|<\/span>)/;

const OPEN = "<span";
const CLOSE = "</span>";
const NEWLINE = "\n";

interface Cut {
  readonly lines: readonly string[];
  readonly line: string;
  /** The spans open where the current line stands. */
  readonly open: readonly string[];
}

/** Cuts highlighted HTML into lines, closing the spans open at each line's end and
 * opening them again at the next line's start. */
export function cutLines(html: string): string[] {
  const start: Cut = { lines: [], line: "", open: [] };
  const end = html.split(SPAN_TAG).reduce<Cut>((cut, part) => {
    if (part === CLOSE) return { ...cut, line: cut.line + part, open: cut.open.slice(0, -1) };
    if (part.startsWith(OPEN)) return { ...cut, line: cut.line + part, open: [...cut.open, part] };
    const [first = "", ...rest] = part.split(NEWLINE);
    return rest.reduce<Cut>(
      (c, text) => ({
        lines: [...c.lines, c.line + CLOSE.repeat(c.open.length)],
        line: c.open.join("") + text,
        open: c.open,
      }),
      { ...cut, line: cut.line + first },
    );
  }, start);
  return [...end.lines, end.line];
}

/** The lines as highlighted HTML, or undefined when the language is not one bundled. The
 * HTML holds only the excerpt's text, escaped by highlight.js, inside its spans. */
export function highlightLines(
  lines: readonly string[],
  language: string | null,
): string[] | undefined {
  if (!language || !hljs.getLanguage(language)) return undefined;
  const html = hljs.highlight(lines.join(NEWLINE), { language, ignoreIllegals: true }).value;
  return cutLines(html);
}
