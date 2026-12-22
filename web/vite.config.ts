import path from "node:path";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

/** The `keel serve` that `npm run dev` uses. */
const KEEL = "http://127.0.0.1:8080";

/** What Keel answers rather than Vite: the dossiers' API, the runs', and the previous
 * interface. The origin is Keel's own, for it refuses a POST from another one. */
const proxied = Object.fromEntries(
  ["/api", "/runs", "/problems", "/meta", "/classic"].map((path) => [
    path,
    { target: KEEL, changeOrigin: true, headers: { origin: KEEL } },
  ]),
);

// `npm run dev` proxies the API to a `keel serve` on 127.0.0.1:8080; `npm run build`
// writes dist/, which the Rust build embeds in the binary.
export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: { "@": path.resolve(import.meta.dirname, "./src") },
  },
  build: {
    outDir: "dist",
    assetsDir: "assets",
    // No inline assets: the server's content security policy allows files of its own
    // origin only.
    assetsInlineLimit: 0,
    sourcemap: false,
  },
  server: {
    host: "127.0.0.1",
    proxy: proxied,
  },
  test: {
    environment: "jsdom",
    globals: true,
    setupFiles: ["./src/test/setup.ts"],
    include: ["src/**/*.test.{ts,tsx}"],
    css: false,
    // Rendering the whole matrix, or every counterexample of a report, in jsdom takes
    // seconds alone and much longer on a busy machine, with the files run side by side.
    testTimeout: 120_000,
  },
});
