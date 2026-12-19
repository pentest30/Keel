// What every test checks while it runs, whatever it does: the page reports no error (a style
// or a script the Content-Security-Policy refused is one), and no request leaves the origin
// the binary serves (A5). A blob: or data: URL is the page's own (the JSON it downloads).
import { test as base, expect, type Page } from "@playwright/test";

export interface Watched {
  /** The errors the page reported: console errors, uncaught exceptions, refused content. */
  readonly errors: string[];
  /** The URL of every request the page made. */
  readonly requests: string[];
}

const OWN_SCHEMES: readonly string[] = ["blob:", "data:"];
const MAX_TABS = 80;

/** The requests that left the origin. */
export function foreign(requests: readonly string[], origin: string): string[] {
  return requests.filter((u) => {
    const url = new URL(u);
    return url.origin !== origin && !OWN_SCHEMES.includes(url.protocol);
  });
}

function watch(page: Page): Watched {
  const w: Watched = { errors: [], requests: [] };
  page.on("console", (m) => {
    if (m.type() === "error") w.errors.push(m.text());
  });
  page.on("pageerror", (e) => w.errors.push(e.message));
  page.on("request", (r) => w.requests.push(r.url()));
  return w;
}

export const test = base.extend<{ watched: Watched }>({
  watched: [
    async ({ page, baseURL }, use) => {
      await page.addInitScript(() => {
        document.addEventListener("securitypolicyviolation", (e) => {
          console.error(`refused by the CSP: ${e.violatedDirective} ${e.blockedURI}`);
        });
      });
      const w = watch(page);
      await use(w);
      expect(w.errors, "errors the page reported").toEqual([]);
      expect(foreign(w.requests, new URL(baseURL ?? "").origin), "requests off the origin").toEqual(
        [],
      );
    },
    { auto: true },
  ],
});

export { expect };

/** Presses Tab until the focused element matches a selector; fails after MAX_TABS presses. */
export async function tabUntil(page: Page, selector: string): Promise<void> {
  const focused = (): Promise<boolean> =>
    page.evaluate((s) => document.activeElement?.matches(s) ?? false, selector);
  const presses = Array.from({ length: MAX_TABS }, (_, i) => i);
  const reached = await presses.reduce<Promise<boolean>>(async (before) => {
    if (await before) return true;
    await page.keyboard.press("Tab");
    return focused();
  }, focused());
  expect(reached, `focus reached ${selector} by Tab`).toBe(true);
}
