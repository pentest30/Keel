// The decision of a run: its form, the decisions recorded so far, and what the run exports for
// the record (the ADR and the bundle).
import type { ReactElement } from "react";
import { useParams } from "react-router";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { decisionText as text } from "@/messages/decision";
import { runsText } from "@/messages/runs";
import { exportUrl, unfinished, useAdr, useRun } from "@/runs/api";
import type { Decision, Run } from "@/runs/types";
import { Failed } from "../status";
import { DecisionForm } from "./decision-form";
import { NoResults } from "./no-results";
import { Section } from "./section";

function Notice({
  title,
  about,
}: {
  readonly title: string;
  readonly about: string;
}): ReactElement {
  return (
    <div className="space-y-1 rounded-lg border p-4">
      <h2 className="font-semibold">{title}</h2>
      <p className="text-sm text-muted-foreground">{about}</p>
    </div>
  );
}

/** The form, or why no decision can be recorded. */
function Record({ run }: { readonly run: Run }): ReactElement {
  if (run.status !== "completed") {
    return (
      <Notice
        title={text.notCompleted(runsText.statusOf[run.status])}
        about={text.notCompletedText}
      />
    );
  }
  if (!run.choosable.length) return <Notice title={text.nothing} about={text.nothingText} />;
  return <DecisionForm run={run} options={run.choosable} />;
}

const HEADS = [
  text.number,
  text.date,
  text.chosen,
  text.why,
  text.rejected,
  text.open,
  text.by,
] as const;

const Items = ({ items }: { readonly items: readonly string[] }): ReactElement => (
  <ul className="space-y-0.5">
    {items.map((item, i) => (
      <li key={`${i} ${item}`}>{item}</li>
    ))}
  </ul>
);

function History({ decisions }: { readonly decisions: readonly Decision[] }): ReactElement | null {
  if (!decisions.length) return null;
  return (
    <Section title={text.history} intro={text.historyText}>
      <Table aria-label={text.history}>
        <TableHeader>
          <TableRow>
            {HEADS.map((head) => (
              <TableHead key={head}>{head}</TableHead>
            ))}
          </TableRow>
        </TableHeader>
        <TableBody>
          {decisions.toReversed().map((d) => (
            <TableRow key={d.seq} className="align-top [&>td]:whitespace-normal">
              <TableCell>{d.seq}</TableCell>
              <TableCell>{runsText.date(d.recorded_at_unix_s)}</TableCell>
              <TableCell className="font-mono text-xs">{d.chosen}</TableCell>
              <TableCell>{d.rationale}</TableCell>
              <TableCell>
                <Items items={d.rejected.map((r) => text.because(r.id, r.rationale))} />
              </TableCell>
              <TableCell>
                <Items items={d.unresolved} />
              </TableCell>
              <TableCell>{d.decided_by}</TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>
    </Section>
  );
}

function AdrPreview({ run }: { readonly run: Run }): ReactElement {
  const adr = useAdr(run);
  if (adr.isPending) return <Skeleton className="h-64 w-full" />;
  if (adr.data === undefined) {
    return (
      <Failed
        what={text.adrOf(run.id)}
        error={adr.error}
        retry={() => void adr.refetch()}
        heading="h3"
      />
    );
  }
  return (
    <pre
      role="region"
      aria-label={text.preview}
      tabIndex={0}
      className="max-h-[32rem] overflow-auto rounded-lg border bg-muted p-4 text-xs whitespace-pre-wrap"
    >
      {adr.data}
    </pre>
  );
}

function Export({ run }: { readonly run: Run }): ReactElement {
  return (
    <Section title={text.export} intro={text.exportText}>
      <div className="flex flex-wrap gap-2">
        <Button variant="outline" asChild>
          <a href={exportUrl(run.id, "md")} download={`${run.id}.adr.md`}>
            {text.adr}
          </a>
        </Button>
        <Button variant="outline" asChild>
          <a href={exportUrl(run.id, "json")} download={`${run.id}.bundle.json`}>
            {text.bundle}
          </a>
        </Button>
      </div>
      <h3 className="text-sm font-semibold">{text.preview}</h3>
      <AdrPreview run={run} />
    </Section>
  );
}

function Limitations({ run }: { readonly run: Run }): ReactElement {
  return (
    <Section title={text.limitations}>
      <ul className="list-disc space-y-1 pl-5 text-sm">
        {run.limitations.map((l) => (
          <li key={l}>{l}</li>
        ))}
      </ul>
    </Section>
  );
}

export function DecisionScreen(): ReactElement | null {
  const { run: id } = useParams();
  const run = useRun(id).data;
  if (!run) return null;
  return (
    <div className="space-y-8">
      <div className="space-y-1">
        <h1 className="text-2xl font-semibold tracking-tight">{text.title}</h1>
        <p className="text-muted-foreground">{text.intro}</p>
      </div>
      {unfinished(run.status) ? (
        <NoResults run={run} what="" />
      ) : (
        <>
          <Record run={run} />
          <History decisions={run.decisions} />
          <Export run={run} />
          <Limitations run={run} />
        </>
      )}
    </div>
  );
}
