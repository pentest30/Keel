// Makes the demo dossiers of the tests in a directory: the demo repositories (one commit
// each, tagged as the fixtures' sources cite them) and the dossiers: one per fixture
// report, one whose sources file has a citation in each state, one with no sources file.
// The same dossiers as tests/dossier_api.rs. Usage: node e2e/demo-dossiers.mjs <dir>
import { execFileSync } from "node:child_process";
import { cpSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const fixtures = resolve(here, "../../tests/fixtures/report");

function git(dir, ...args) {
  execFileSync(
    "git",
    [
      "-C",
      dir,
      "-c",
      "core.autocrlf=false",
      "-c",
      "user.name=Keel tests",
      "-c",
      "user.email=tests@example.invalid",
      "-c",
      "commit.gpgsign=false",
      "-c",
      "tag.gpgsign=false",
      ...args,
    ],
    { stdio: "pipe" },
  );
}

function demoRepo(root, name, tag) {
  const dir = join(root, name);
  cpSync(join(fixtures, name), dir, { recursive: true });
  git(dir, "init", "-q");
  git(dir, "add", "-A");
  git(dir, "commit", "-q", "-m", "demo");
  git(dir, "tag", tag);
  return dir;
}

export function makeDemoDossiers(out) {
  rmSync(out, { recursive: true, force: true });
  const repos = join(out, "repos");
  mkdirSync(repos, { recursive: true });
  const code = demoRepo(repos, "demo-code", "v1");
  const framework = demoRepo(repos, "demo-framework", "v2");
  const root = join(out, "dossiers");
  const dossier = (id, title, sources, report, extra = {}) => {
    const dir = join(root, id);
    mkdirSync(dir, { recursive: true });
    const d = {
      title,
      codebase: { name: "demo-code", path: code },
      repositories: { "demo-framework": framework },
      sources: join(fixtures, sources),
      reports: [join(fixtures, report)],
      annotations: "annotations.json",
      ...extra,
    };
    writeFileSync(join(dir, "dossier.json"), JSON.stringify(d, null, 2));
    return dir;
  };
  const one = dossier(
    "presence-1",
    "Presence, 1 connection (demo)",
    "presence-demo-steps.sources.json",
    "presence-1.report.json",
    { recommended: ["separate+guarded+rec"] },
  );
  writeFileSync(
    join(one, "annotations.json"),
    JSON.stringify({
      annotations: [
        {
          design: "separate+loaded",
          scenario: "manual",
          step: 3,
          text: "Demo annotation: the analyst's note on this step, shown as theirs.",
          author: "analyst",
        },
      ],
    }),
  );
  dossier(
    "presence-2",
    "Presence, 2 connections (demo)",
    "presence-demo.sources.json",
    "presence-2.report.json",
    { recommended: ["separate+guarded+rec"] },
  );
  dossier(
    "presence-sources",
    "Presence, citations in default (demo)",
    "presence-demo-faults.sources.json",
    "presence-1.report.json",
  );
  dossier(
    "presence-unsourced",
    "Presence, no sources file (demo)",
    "presence-demo-steps.sources.json",
    "presence-1.report.json",
    { sources: undefined },
  );
  return root;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const out = process.argv[2];
  if (!out) {
    console.error("usage: node e2e/demo-dossiers.mjs <dir>");
    process.exit(1);
  }
  console.log(makeDemoDossiers(resolve(out)));
}
