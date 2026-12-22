// What jsdom lacks and the components use: ResizeObserver (Radix, TanStack Virtual),
// matchMedia (the theme, the sidebar), pointer capture and scrollIntoView (Radix), and the
// text of a file (the import of a bundle).
import "@testing-library/jest-dom/vitest";
import { cleanup, configure } from "@testing-library/react";

/** How long a `findBy` query waits: the screens load their report, then its parts, and the
 * test files run side by side. */
const ASYNC_TIMEOUT_MS = 10_000;
configure({ asyncUtilTimeout: ASYNC_TIMEOUT_MS });

class NoResizeObserver {
  observe(): void {}
  unobserve(): void {}
  disconnect(): void {}
}

const noop = (): void => undefined;

function textOf(this: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () => reject(new Error("cannot read the file"));
    reader.readAsText(this);
  });
}

Object.assign(globalThis, { ResizeObserver: NoResizeObserver });
Object.defineProperty(window, "matchMedia", {
  writable: true,
  value: (query: string) => ({
    matches: false,
    media: query,
    onchange: null,
    addEventListener: noop,
    removeEventListener: noop,
    addListener: noop,
    removeListener: noop,
    dispatchEvent: () => false,
  }),
});
Object.assign(Blob.prototype, { text: textOf });
Object.assign(Element.prototype, {
  scrollIntoView: noop,
  hasPointerCapture: () => false,
  setPointerCapture: noop,
  releasePointerCapture: noop,
});

afterEach(() => {
  cleanup();
  localStorage.clear();
});
