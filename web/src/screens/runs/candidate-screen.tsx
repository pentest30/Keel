// One candidate, verified in full: its design, the verdict of every property, each
// counterexample, and what the verified properties depend on. Keel verifies it again when it is asked for.
import { type ReactElement, type ReactNode, useId } from "react";
import { Link, useParams } from "react-router";
import { EngineVerdictChip } from "@/components/engine-verdict";
import { Badge } from "@/components/ui/badge";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { runsText } from "@/messages/runs";
import { useCandidate } from "@/runs/api";
import { runPath } from "@/runs/paths";
import type { CandidateDetail, CandidateReport, PropertyResult } from "@/runs/types";
import { Failed } from "../status";
import { ProtocolDiagram } from "./protocol-diagram";
import { TraceTable } from "./trace-table";
import { VerdictLegend } from "./verdict-legend";

const text = runsText.candidate;

function Section({
  title,
  children,
}: {
  readonly title: string;
  readonly children: ReactNode;
}): ReactElement {
  const id = useId();
  return (
    <section aria-labelledby={id} className="space-y-3">
      <h2 id={id} className="text-lg font-semibold tracking-tight">
        {title}
      </h2>
      {children}
    </section>
  );
}

function Lines({ items }: { readonly items: readonly string[] }): ReactElement {
  return (
    <ul className="list-disc space-y-1 pl-5 text-sm">
      {items.map((i) => (
        <li key={i}>{i}</li>
      ))}
    </ul>
  );
}

function PropertyRow({ p }: { readonly p: PropertyResult }): ReactElement {
  return (
    <TableRow>
      <TableHead scope="row" className="h-auto py-2 align-top">
        {p.id}
      </TableHead>
      <TableCell className="min-w-64 align-top whitespace-normal">
        <span className="block">{p.title}</span>
        <code className="block text-xs text-muted-foreground">{p.formula}</code>
      </TableCell>
      <TableCell className="align-top">
        <EngineVerdictChip verdict={p.verdict} />
      </TableCell>
      <TableCell className="min-w-64 align-top whitespace-normal">
        <span className="block">{p.detail}</span>
        {p.exceptions?.length ? (
          <span className="block text-muted-foreground">
            {text.exceptions(p.exceptions.join(", "))}
          </span>
        ) : null}
      </TableCell>
    </TableRow>
  );
}

function Properties({
  properties,
}: {
  readonly properties: readonly PropertyResult[];
}): ReactElement {
  return (
    <Table aria-label={text.properties}>
      <TableHeader>
        <TableRow>
          <TableHead scope="col">{text.property}</TableHead>
          <TableHead scope="col" />
          <TableHead scope="col">{runsText.candidates.verdict}</TableHead>
          <TableHead scope="col">{text.detail}</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        {properties.map((p) => (
          <PropertyRow key={p.id} p={p} />
        ))}
      </TableBody>
    </Table>
  );
}

function explorationText({ exploration: e }: CandidateReport): string {
  const coverage = e.complete ? text.complete : text.incomplete;
  return `${text.explored(e.states, e.transitions)} (${coverage}), ${text.scope(e.operations, e.max_crashes)}`;
}

function Rests({ report }: { readonly report: CandidateReport }): ReactElement {
  return (
    <>
      {report.capabilities.length ? (
        <Section title={text.capabilities}>
          <Lines
            items={report.capabilities.map((c) =>
              text.capability(c.capability, c.needed_for, c.declared),
            )}
          />
        </Section>
      ) : null}
      {report.depends_on.length ? (
        <Section title={text.dependsOn}>
          <p className="text-sm text-muted-foreground">{text.dependsOnText}</p>
          <Lines items={report.depends_on} />
        </Section>
      ) : null}
      {report.assumptions.length ? (
        <Section title={text.assumptions}>
          <Lines items={report.assumptions} />
        </Section>
      ) : null}
    </>
  );
}

function Evidence({ d }: { readonly d: CandidateDetail }): ReactElement {
  const { report, recognition } = d;
  const { protocol } = report;
  const verdicts = [...new Set([report.verdict, ...report.properties.map((p) => p.verdict)])];
  return (
    <div className="space-y-8">
      <div className="space-y-3">
        <div className="flex flex-wrap items-center gap-3">
          <h1 className="text-2xl font-semibold tracking-tight">
            {recognition.patterns.join(" + ") || runsText.candidates.unnamed}
          </h1>
          <EngineVerdictChip verdict={report.verdict} />
        </div>
        <p className="text-sm text-muted-foreground">
          <span className="font-mono break-all">{protocol.id}</span> · {protocol.name}
        </p>
        <ProtocolDiagram protocol={protocol} />
        <p className="font-mono text-xs break-words text-muted-foreground">{report.signature}</p>
        {recognition.tactics.length ? (
          <ul className="flex flex-wrap gap-1.5">
            {recognition.tactics.map((t) => (
              <li key={t}>
                <Badge variant="secondary">{t}</Badge>
              </li>
            ))}
          </ul>
        ) : null}
        <Lines items={report.reasons} />
      </div>
      <Section title={text.properties}>
        <p className="text-sm text-muted-foreground">{explorationText(report)}</p>
        <Properties properties={report.properties} />
      </Section>
      {report.properties.map((p) =>
        p.counterexample ? (
          <Section key={p.id} title={text.counterexample(p.id)}>
            <TraceTable property={p.id} counterexample={p.counterexample} />
          </Section>
        ) : null,
      )}
      <Rests report={report} />
      <VerdictLegend verdicts={verdicts} />
    </div>
  );
}

export function CandidateScreen(): ReactElement {
  const { run = "", candidate = "" } = useParams();
  const q = useCandidate(run, candidate);
  return (
    <div className="space-y-4">
      <Link to={runPath(run)} className="inline-block text-sm underline underline-offset-4">
        {text.back}
      </Link>
      {q.isPending ? <p className="text-muted-foreground">{text.verifying(candidate)}</p> : null}
      {q.error ? (
        <Failed what={text.what(candidate)} error={q.error} retry={() => void q.refetch()} />
      ) : null}
      {q.data ? <Evidence d={q.data} /> : null}
    </div>
  );
}
