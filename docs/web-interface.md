# The web interface

`keel serve --dossiers <directory>` serves, besides the API of the catalogue's synthesis, the
web interface in `web/`: it reads the run reports Keel wrote and shows them. It never computes
a verdict, CONDITIONAL included: every symbol it shows is one the engine wrote in a report.
It sends no request outside the page's own origin (no CDN, no web font, no analytics).

The screens, each with a URL that can be copied and opened again:

| Screen | URL |
|---|---|
| The matrix: which designs hold, in which scenarios, and what the verdicts rest on | `/d/<dossier>/matrix` |
| The counterexamples: every failing cell, and its counterexample under each set of values | `/d/<dossier>/cex` |
| A counterexample in sequence, each step tied to the code it models | `/d/<dossier>/cex/<design>/<scenario>?set=<set>&step=<n>` |
| The hypotheses: what the sources say of each, and the matrix under each set of values, the cells that differ from the reference outlined | `/d/<dossier>/hypotheses?set=<set>` (`combined` for the combined matrix; `&changed=1` for the rows that change only) |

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
| `GET /api/dossiers/:id/excerpt?citation=<fact>/<n>&report=<report>` | the `n`-th citation of a fact of the sources file (`step.close.read/0`), its lines and three lines around them, read with `git show` at the citation's revision, and where its quote is: at its lines (`found`), elsewhere in the file (`elsewhere`) or nowhere (`missing`) |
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

Without `web/dist/`, `cargo build` still succeeds, and `keel serve` shows a page that says how
to build the interface. While developing, `npm --prefix web run dev` serves the interface on
`127.0.0.1:5173` and passes `/api` to a `keel serve` on `127.0.0.1:8080`.

`node web/e2e/demo-dossiers.mjs <dir>` makes the demo dossiers of the tests: the presence at
one and two connections, their citations pointing to two small demo repositories it creates.

The front's checks: `npm run lint` (ESLint), `npm run format:check` (Prettier), `npm test`
(Vitest), `npm run e2e` (Playwright and axe-core, against the built binary).
