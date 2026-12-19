// Serves the demo dossiers with the real binary, for Playwright: makes them in a temporary
// directory, then runs `keel serve` (KEEL_BIN, or target/release/keel built with web/dist)
// until Playwright stops it. Usage: node e2e/serve.mjs
import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { makeDemoDossiers } from "./demo-dossiers.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const port = process.env.KEEL_E2E_PORT ?? "4317";
const exe = process.platform === "win32" ? "keel.exe" : "keel";
const bin = process.env.KEEL_BIN ?? resolve(here, "../../target/release", exe);
if (!existsSync(bin)) {
  console.error(
    `no keel binary at ${bin}: build it with web/dist (cargo build --release), or set KEEL_BIN`,
  );
  process.exit(1);
}

const out = join(tmpdir(), `keel-e2e-${port}`);
const dossiers = makeDemoDossiers(out);
const child = spawn(
  bin,
  ["serve", "--addr", `127.0.0.1:${port}`, "--data", join(out, "data"), "--dossiers", dossiers],
  { stdio: "inherit" },
);
const stop = () => child.kill();
process.on("SIGINT", stop);
process.on("SIGTERM", stop);
child.on("exit", (code) => process.exit(code ?? 0));
