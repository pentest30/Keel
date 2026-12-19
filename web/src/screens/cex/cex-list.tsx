// The list of counterexamples (Findings): every cell that fails under a set of values in
// play, in the matrix's order, with a link to the counterexample of each such set.
import { type ReactElement, useState } from "react";
import { Link } from "react-router";
import { useCurrent, withReport } from "@/app/current";
import { cexPath } from "@/app/nav";
import { VerdictChip, verdictTip } from "@/components/symbols";
import { Input } from "@/components/ui/input";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { en } from "@/messages/en";
import { type MatrixCell, cellKey, verdictKind } from "@/report/model";
import { Failed, Loading } from "../status";

export function CexList(): ReactElement {
  const current = useCurrent();
  const [q, setQ] = useState("");
  const { index: ix, dossier, dossierId, reportId } = current;
  if (current.loading) return <Loading />;
  if (current.error)
    return <Failed what={en.cex.listTitle} error={current.error} retry={current.retry} />;
  if (!ix || !dossier || !dossierId) {
    return <p className="text-muted-foreground">{en.dossiers.noReport}</p>;
  }
  const latest = dossier.latest?.id;
  const cells = ix.report.designs.flatMap((d) =>
    ix.report.scenarios.flatMap((s): MatrixCell[] => {
      const c = ix.cells.get(cellKey(d.code, s.name));
      return c && c.each.some((e) => e.cell.verdict === "FAILS") ? [c] : [];
    }),
  );
  const needle = q.trim().toLowerCase();
  const shown = cells.filter((c) => !needle || c.design.toLowerCase().includes(needle));

  return (
    <div className="space-y-4">
      <div className="space-y-1">
        <h1 className="text-2xl font-semibold tracking-tight">{en.cex.listTitle}</h1>
        <p className="text-muted-foreground">{en.cex.listText}</p>
      </div>
      {cells.length ? (
        <>
          <div className="flex flex-wrap items-center gap-3">
            <Input
              type="search"
              value={q}
              onChange={(e) => setQ(e.target.value)}
              placeholder={en.cex.listSearch}
              aria-label={en.cex.listSearch}
              className="w-64"
            />
            <p className="text-sm text-muted-foreground" aria-live="polite">
              {en.cex.listCount(shown.length, cells.length)}
            </p>
          </div>
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead scope="col">{en.cex.listCell}</TableHead>
                <TableHead scope="col">{en.cex.listVerdict}</TableHead>
                <TableHead scope="col">{en.cex.listUnder}</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {shown.map((c) => {
                const kind = verdictKind(c.verdict);
                return (
                  <TableRow key={cellKey(c.design, c.scenario)}>
                    <TableCell>
                      <span className="font-mono">{c.design}</span>
                      <span className="text-muted-foreground"> · {c.scenario}</span>
                    </TableCell>
                    <TableCell>
                      {kind === "conditional" ? (
                        <VerdictChip kind={kind} text={verdictTip(kind, { restsOn: c.restsOn })} />
                      ) : (
                        <VerdictChip kind={kind} />
                      )}
                    </TableCell>
                    <TableCell>
                      <ul className="flex flex-wrap gap-x-4 gap-y-1">
                        {c.each
                          .filter((e) => e.cell.verdict === "FAILS")
                          .map((e) => (
                            <li key={e.set.id}>
                              <Link
                                className="text-sm underline-offset-4 hover:underline focus-visible:underline"
                                to={withReport(
                                  cexPath(dossierId, c.design, c.scenario, e.set.id),
                                  reportId,
                                  latest,
                                )}
                              >
                                {en.cex.openUnder(e.set.label, e.cell.steps ?? 0, e.cell.cycle)}
                              </Link>
                            </li>
                          ))}
                      </ul>
                    </TableCell>
                  </TableRow>
                );
              })}
            </TableBody>
          </Table>
        </>
      ) : (
        <p className="text-muted-foreground">{en.cex.listEmpty}</p>
      )}
    </div>
  );
}
