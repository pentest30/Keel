// The candidates of a run: the outcome, the minimal designs, what to relax when none holds,
// why candidates were rejected, the pruning rules, and the table of them all. Every verdict
// and count is the engine's.
import { type ReactElement, type ReactNode, useId } from "react";
import { Link, useParams } from "react-router";
import { CANDIDATE_VERDICTS, EngineVerdictChip } from "@/components/engine-verdict";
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
import { unfinished, useRun } from "@/runs/api";
import { candidatePath } from "@/runs/paths";
import type {
  MinimalDesign,
  PruningRule,
  RejectionGroup,
  Relaxation,
  Run,
  Synthesis,
} from "@/runs/types";
import { CandidateTable } from "./candidate-table";
import { ProtocolDiagram } from "./protocol-diagram";
import { TraceTable } from "./trace-table";
import { VerdictLegend } from "./verdict-legend";

const text = runsText.candidates;

function Section({
  title,
  intro,
  children,
}: {
  readonly title: string;
  readonly intro?: string;
  readonly children: ReactNode;
}): ReactElement {
  const id = useId();
  return (
    <section aria-labelledby={id} className="space-y-3">
      <div className="space-y-1">
        <h2 id={id} className="text-lg font-semibold tracking-tight">
          {title}
        </h2>
        {intro ? <p className="text-sm text-muted-foreground">{intro}</p> : null}
      </div>
      {children}
    </section>
  );
}

function Outcome({ s }: { readonly s: Synthesis }): ReactElement {
  const { search, counts } = s;
  const countOf = {
    VERIFIED: counts.verified,
    CONDITIONAL: counts.conditional,
    UNKNOWN: counts.unknown,
    INCONCLUSIVE: counts.inconclusive,
    REJECTED: counts.rejected,
  } as const;
  return (
    <Section title={runsText.outcomeOf[s.outcome]} intro={runsText.outcomeText[s.outcome]}>
      <p className="text-sm">{text.checked(search.verified_models, search.distinct_models)}</p>
      <ul aria-label={text.byVerdict} className="flex flex-wrap gap-2">
        {CANDIDATE_VERDICTS.map((v) => (
          <li key={v}>
            <EngineVerdictChip verdict={v} count={countOf[v]} />
          </li>
        ))}
      </ul>
      <div className="space-y-0.5 text-sm text-muted-foreground">
        <p>{text.search(search.max_steps, search.step_variants)}</p>
        <p>
          {text.pruned(
            search.sequences_pruned,
            search.sequences_considered,
            search.combinations_pruned,
            search.combinations_considered,
          )}
        </p>
        {search.truncated ? <p>{text.truncated}</p> : null}
        {search.cancelled ? <p>{text.cancelled}</p> : null}
      </div>
    </Section>
  );
}

function DesignCard({ run, d }: { readonly run: string; readonly d: MinimalDesign }): ReactElement {
  const { protocol, verdict, reasons, exploration } = d.report;
  return (
    <article data-design={protocol.id} className="space-y-3 rounded-lg border bg-card p-4">
      <div className="space-y-1">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h3 className="font-semibold">{d.recognition.patterns.join(" + ") || text.unnamed}</h3>
          <EngineVerdictChip verdict={verdict} />
        </div>
        <p className="font-mono text-xs break-all text-muted-foreground">{protocol.id}</p>
      </div>
      <ProtocolDiagram protocol={protocol} />
      <ul className="flex flex-wrap gap-1.5">
        {d.recognition.tactics.map((t) => (
          <li key={t}>
            <Badge variant="secondary">{t}</Badge>
          </li>
        ))}
        <li>
          <Badge variant="outline">{text.states(exploration.states)}</Badge>
        </li>
        {d.extensions ? (
          <li title={text.extensionsTip}>
            <Badge variant="outline">{text.extensions(d.extensions)}</Badge>
          </li>
        ) : null}
        {d.equivalents.length ? (
          <li title={d.equivalents.join(", ")}>
            <Badge variant="outline">{text.identical(d.equivalents.length)}</Badge>
          </li>
        ) : null}
      </ul>
      {verdict === "CONDITIONAL" ? (
        <ul className="list-disc space-y-0.5 pl-5 text-sm">
          {reasons.map((r) => (
            <li key={r}>{r}</li>
          ))}
        </ul>
      ) : null}
      <Link
        to={candidatePath(run, protocol.id)}
        aria-label={text.evidenceOf(protocol.id)}
        className="inline-block text-sm underline underline-offset-4"
      >
        {text.evidence}
      </Link>
    </article>
  );
}

function Designs({
  run,
  title,
  intro,
  designs,
}: {
  readonly run: string;
  readonly title: string;
  readonly intro: string;
  readonly designs: readonly MinimalDesign[];
}): ReactElement | null {
  if (!designs.length) return null;
  return (
    <Section title={title} intro={intro}>
      <div className="grid gap-4 xl:grid-cols-2">
        {designs.map((d) => (
          <DesignCard key={d.report.protocol.id} run={run} d={d} />
        ))}
      </div>
    </Section>
  );
}

function Relaxations({
  run,
  conflicts,
  bounded,
}: {
  readonly run: string;
  readonly conflicts: readonly Relaxation[];
  readonly bounded: boolean;
}): ReactElement | null {
  if (!conflicts.length) return null;
  const intro = bounded
    ? `${text.relaxationsText} ${text.relaxationsBounded}`
    : text.relaxationsText;
  return (
    <Section title={text.relaxations} intro={intro}>
      <ul className="list-disc space-y-1 pl-5 text-sm">
        {conflicts.map((c) => (
          <li key={`${c.example} ${c.relax.join(" ")}`}>
            {text.relax} <strong>{c.relax.join(" and ")}</strong> → {text.admits}{" "}
            <Link
              to={candidatePath(run, c.example)}
              className="font-mono underline underline-offset-4"
            >
              {c.example}
            </Link>{" "}
            ({c.label})
          </li>
        ))}
      </ul>
    </Section>
  );
}

function Rejection({ run, g }: { readonly run: string; readonly g: RejectionGroup }): ReactElement {
  const { protocol, properties } = g.example;
  const violated = properties.find((p) => p.verdict === "REJECTED" && p.counterexample);
  return (
    <details className="rounded-lg border bg-card">
      <summary className="cursor-pointer px-4 py-2.5 text-sm">
        <strong>{g.property}</strong> {g.title}{" "}
        <span className="text-muted-foreground">({text.rejected(g.count)})</span>
      </summary>
      <div className="space-y-3 border-t p-4">
        <p className="text-sm">
          {text.example}:{" "}
          <Link
            to={candidatePath(run, protocol.id)}
            className="font-mono underline underline-offset-4"
          >
            {protocol.id}
          </Link>
        </p>
        <ProtocolDiagram protocol={protocol} />
        {violated?.counterexample ? (
          <TraceTable property={violated.id} counterexample={violated.counterexample} />
        ) : null}
      </div>
    </details>
  );
}

function Pruning({ rules }: { readonly rules: readonly PruningRule[] }): ReactElement {
  return (
    <Section title={text.pruning}>
      <details className="rounded-lg border bg-card">
        <summary className="cursor-pointer px-4 py-2.5 text-sm">{text.rules(rules.length)}</summary>
        <div className="border-t p-2">
          <Table aria-label={text.pruning}>
            <TableHeader>
              <TableRow>
                {[text.rule, text.level, text.reason, text.count, text.example].map((h) => (
                  <TableHead key={h} scope="col">
                    {h}
                  </TableHead>
                ))}
              </TableRow>
            </TableHeader>
            <TableBody>
              {rules.map((p) => (
                <TableRow key={`${p.rule} ${p.reason}`}>
                  <TableCell className="font-mono text-xs">{p.rule}</TableCell>
                  <TableCell>{p.level}</TableCell>
                  <TableCell className="min-w-72 whitespace-normal">{p.reason}</TableCell>
                  <TableCell className="text-right tabular-nums">
                    {p.count.toLocaleString("en")}
                  </TableCell>
                  <TableCell className="font-mono text-xs">{p.example}</TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </div>
      </details>
    </Section>
  );
}

function Results({ run, s }: { readonly run: string; readonly s: Synthesis }): ReactElement {
  return (
    <>
      <Outcome s={s} />
      <Designs
        run={run}
        title={text.minimal}
        intro={text.minimalText}
        designs={s.minimal_verified}
      />
      <Designs
        run={run}
        title={text.conditional}
        intro={text.conditionalText}
        designs={s.minimal_conditional}
      />
      <Relaxations run={run} conflicts={s.conflicts} bounded={s.conflicts_bounded} />
      {s.rejections.length ? (
        <Section title={text.rejections} intro={text.rejectionsText}>
          <div className="space-y-2">
            {s.rejections.map((g) => (
              <Rejection key={g.property} run={run} g={g} />
            ))}
          </div>
        </Section>
      ) : null}
      <Pruning rules={s.pruning} />
      <Section title={text.all}>
        <CandidateTable run={run} />
      </Section>
      <VerdictLegend verdicts={CANDIDATE_VERDICTS} />
    </>
  );
}

/** What the screen says of a run that has no synthesis: it is not finished, or it stopped. */
function NoResults({ run }: { readonly run: Run }): ReactElement {
  if (unfinished(run.status)) {
    return (
      <p className="text-muted-foreground">{runsText.notReady(runsText.statusOf[run.status])}</p>
    );
  }
  return (
    <div className="space-y-1 text-muted-foreground">
      <p>{text.noResults}</p>
      {run.results.comparison_errors.map((e) => (
        <p key={e}>{e}</p>
      ))}
    </div>
  );
}

export function CandidatesScreen(): ReactElement | null {
  const { run: id } = useParams();
  const run = useRun(id).data;
  if (!run) return null;
  const { synthesis } = run.results;
  return (
    <div className="space-y-8">
      <h1 className="text-2xl font-semibold tracking-tight">{text.title}</h1>
      {synthesis ? <Results run={run.id} s={synthesis} /> : <NoResults run={run} />}
    </div>
  );
}
