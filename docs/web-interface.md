# The web interface

`keel serve` serves the web interface in `web/`. It shows two things: the **dossiers**, which
are run reports Keel wrote about a code base (`--dossiers <directory>`), and the **runs** of the
decision workflow, which synthesize, verify and compare designs for a problem. It never computes
a verdict, CONDITIONAL included: every symbol it shows is one the engine wrote.
It sends no request outside the page's own origin (no CDN, no web font, no analytics).

The screens, each with a URL that can be copied and opened again:

| Screen | URL |
|---|---|
| The first screen: the dossiers and the runs (the runs first without `--dossiers`) | `/` |
| The matrix: which designs hold, in which scenarios, and what the verdicts rest on | `/d/<dossier>/matrix` |
| The counterexamples: every failing cell, and its counterexample under each set of values | `/d/<dossier>/cex` |
| A counterexample in sequence, each step tied to the code it models | `/d/<dossier>/cex/<design>/<scenario>?set=<set>&step=<n>` |
| The hypotheses: what the sources say of each, and the matrix under each set of values, the cells that differ from the reference outlined | `/d/<dossier>/hypotheses?set=<set>` (`combined` for the combined matrix; `&changed=1` for the rows that change only) |
| A new run: the form of its problem, workload and objectives, filled from a template | `/r/new?template=<template>` |
| The inputs of a run, to read or to run again | `/r/<run>/problem` |
| The candidates of a run: the outcome, the minimal designs, what to relax, why the others were rejected, and the table of them all | `/r/<run>/candidates?verdict=<verdict>&q=<text>&page=<n>` |
| A candidate: its design, the verdict of every property, the counterexamples, and what the verified properties depend on | `/r/<run>/candidates/<candidate>` |
| The simulation of a run: the metrics of each design, their values over time, the Pareto frontier, and what the priorities and the workload change | `/r/<run>/simulation` |
| The decision of a run: the design chosen and why, the decisions before it, the ADR and the bundle | `/r/<run>/decision` |

The problem's form edits the request it sends: a field of the problem it has no input for is
sent as it came, and is listed under the inputs. What is typed is kept while another screen is
open, until the run starts, the changes are undone or the page is closed. *Import bundle*, on
the first screen and in the sidebar's switcher, sends a bundle's file as it is.

The charts draw the first repetition of the simulation. A design keeps its colour when others
are hidden. The pointer, or the arrow keys once the chart has the focus, read the values at a
time; a table under each chart has them all.

## Dossiers

A dossier is a directory **outside Keel's repository**: its sources file and its reports
cite private code. `--dossiers` names the directory that holds them; each dossier is a
subdirectory with a `dossier.json`. Its id is the subdirectory's name.

```json
{
  "title": "Presence",
  "codebase": { "name": "app", "path": "../clones/app" },
  "repositories": { "dotnet/aspnetcore": "../clones/aspnetcore" },
  "sources": "sources.json",
  "reports": ["reports/presence-2.report.json"],
  "predictions": "predictions.json",
  "annotations": "annotations.json",
  "recommended": ["separate+guarded+rec"]
}
```

- `codebase`: the clone of the code base the sources file describes. A citation's plain path
  is read in it, at the sources' `commit`.
- `repositories`: a clone for each repository the sources name as `<name>@<revision>:<path>`.
- `sources`: the sources file (`keel sources check` checks it).
- `reports`: run reports (`keel sketch … --report <file>`). A report's id is its file name
  without `.json` and `.report`.
- `annotations`: what the analyst wrote about steps of counterexamples (below). The interface
  shows them as the analyst's, never as Keel's.
- `recommended`: designs the dossier recommends, by code.

Every path is relative to the dossier or absolute. Only `title` is required.

An annotations file:

```json
{
  "annotations": [
    {
      "design": "separate+loaded",
      "scenario": "conv/none",
      "set": "heartbeat_write_before_close",
      "step": 8,
      "text": "The read of step 8 is stale by now.",
      "author": "who wrote it",
      "date": "2026-12-19"
    }
  ]
}
```

`step` counts from 1, as the interface numbers the steps. `set` (the set of values of the
hypotheses) may be left out: the annotation then holds under every set.

## The API (read-only)

| Method and path | Returns |
|---|---|
| `GET /api/dossiers` | the dossiers: id, title, code base, revision, latest report |
| `GET /api/dossiers/:id` | the dossier, its sources' digest and revision, and its reports |
| `GET /api/dossiers/:id/reports/:report` | a report, as Keel wrote it |
| `GET /api/dossiers/:id/excerpt?citation=<fact>/<n>&report=<report>` | the `n`-th citation of a fact of the sources file (`step.close.read/0`), its lines and three lines around them, read with `git show` at the citation's revision, and its check (`check`, as in the sources route): at its lines (`found`), elsewhere in the file (`elsewhere`), nowhere (`missing`), or not checked (`unreadable`, with the reason and no lines when they cannot be read) |
| `GET /api/dossiers/:id/sources` | the sources file checked as `keel sources check --json` checks it: its `about`, `commit` and digest; for each repository it cites, the revisions cited and the commits of the clone's `HEAD` since each (`commits_since`, or a `reason`: Keel never fetches); and one row per citation (`checks`). No clone's path. Without a sources file: `{"sources": null, "codebases": [], "checks": []}` |
| `GET /api/dossiers/:id/annotations` | the annotations |

An excerpt is asked for by a citation's id, never by a path: only what the sources file cites
can be read. With `report=`, it is refused (409) when that report was computed with another
sources file than the dossier's, since its citation ids may then name other lines.

A step of a counterexample cites the code of its kind: the citations of the fact
`step.<kind>` in the sources file. The report gives each kind of step its `role`: an action of
the environment (a client, the cache, the user), a step of a run (a handler, the keep-alive,
the reconciler) or a fault; the sequence draws each with its symbol.

The TypeScript types of the report are generated from `schema/report.schema.json`
(`npm run gen:types`; `npm run check:types` fails when they are stale).

## Building and developing

```bash
npm --prefix web ci
npm --prefix web run build      # writes web/dist/, which `cargo build` embeds
```

`build.rs` embeds each file of `web/dist/` in the binary with `include_bytes!`; cargo never
needs Node. Without `web/dist/`, `cargo build` still succeeds, and `keel serve` shows a page
that says how to build the interface. While developing, `npm --prefix web run dev` serves the
interface on `127.0.0.1:5173` and passes the requests for the APIs and `/classic/` to a
`keel serve` on `127.0.0.1:8080`.

What `keel serve` serves:

| Path | What |
|---|---|
| `/`, and every deep link `/d/…` or `/r/…` | The interface's page, so that each screen's URL opens directly |
| `/assets/…` | The interface's scripts and styles |
| `/api/dossiers…` | The dossiers' API (above) |
| `/runs`, `/problems`, `/meta` | The runs' API (see the README) |
| `/classic/` | The previous interface, which this one replaces |

Each page has a strict Content-Security-Policy. The dialogs and sheets of the interface add a
`<style>` element (their scroll lock): `keel serve` gives each page a fresh nonce, in the CSP
and in the page's `keel-csp-nonce` meta element, and the interface puts it on those elements.

`node web/e2e/demo-dossiers.mjs <dir>` makes the demo dossiers of the tests: the presence at
one and two connections, their citations pointing to two small demo repositories it creates.

The front's checks: `npm run lint` (ESLint), `npm run format:check` (Prettier), `npm test`
(Vitest), `npm run e2e` (Playwright and axe-core). The last runs against the real binary:
build it with `web/dist/` first (`cargo build --release`, or name one with `KEEL_BIN`). It
serves the demo dossiers on `127.0.0.1:4317` (`KEEL_E2E_PORT`) and runs Playwright's
Chromium, or an installed browser named by `PLAYWRIGHT_CHANNEL` (`msedge`, `chrome`):

- the keyboard alone, from the dossiers to the code a step cites;
- the keyboard alone, from the runs to a candidate's counterexample; a run cancelled;
- a run started from a template with the keyboard alone, the same inputs run again under the
  same input hash, and a bundle imported with identical results;
- a problem taken to its end: a run with a simulation, a design hidden from the charts, a
  decision recorded, its ADR and its bundle downloaded, and the bundle imported back;
- for every template, the untouched form sends what the previous interface sends;
- axe-core on every screen, in the light theme and the dark one;
- the palette, popovers, hover cards, tooltips and the sheet, opened under the CSP;
- no request off the origin, through every screen and the JSON download;
- a deep link, and the previous interface under `/classic/`.

Every test fails on an error the page reports, a style or script the CSP refused among them.
In CI, a Node job checks and builds `web/`, and passes `web/dist` to the Rust tests and to
the Playwright job; the lint job builds without it.
