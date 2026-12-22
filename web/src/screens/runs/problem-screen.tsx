// The form that starts a run: from a template, or from the inputs of an earlier run.
import { type ReactElement, type ReactNode, useId, useState } from "react";
import { useNavigate, useParams, useSearchParams } from "react-router";
import { Button } from "@/components/ui/button";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { errorsOf } from "@/lib/http";
import { problemText as text } from "@/messages/problem";
import { useCheckProblem, useMeta, useRun, useStartRun } from "@/runs/api";
import { type Part, useDraft, wrongIn } from "@/runs/drafts";
import { NEW_RUN, runPath, TEMPLATE_PARAM } from "@/runs/paths";
import { DEFAULT_TEMPLATE, startingRequest, templateOf } from "@/runs/request";
import type { CheckedProperty, Meta, RunRequest } from "@/runs/types";
import { Failed, Loading } from "../status";
import { EditorProvider, SelectField, useEditor } from "./form-fields";
import { ObjectiveFields } from "./objective-fields";
import { ProblemFields, ProblemRest } from "./problem-fields";
import { WorkloadFields } from "./workload-fields";

const OTHER = "";

const newKey = (template: string): string => `new ${template}`;
const newPath = (template: string): string =>
  `${NEW_RUN}?${TEMPLATE_PARAM}=${encodeURIComponent(template)}`;

function Panel({
  title,
  children,
}: {
  readonly title: string;
  readonly children: ReactNode;
}): ReactElement {
  const id = useId();
  return (
    <section aria-labelledby={id} className="space-y-6 rounded-lg border bg-card p-4">
      <h2 id={id} className="text-lg font-semibold tracking-tight">
        {title}
      </h2>
      {children}
    </section>
  );
}

const show = (answer: HTMLElement | null): void => answer?.scrollIntoView({ block: "nearest" });

function Problems({
  title,
  problems,
}: {
  readonly title: string;
  readonly problems: readonly string[];
}): ReactElement {
  return (
    <div
      ref={show}
      role="alert"
      className="scroll-mb-20 space-y-2 rounded-lg border border-destructive p-4 text-sm"
    >
      <p className="font-semibold">{title}</p>
      <ul className="list-disc space-y-0.5 pl-5">
        {problems.map((p) => (
          <li key={p}>{p}</li>
        ))}
      </ul>
    </div>
  );
}

function Properties({
  properties,
}: {
  readonly properties: readonly CheckedProperty[];
}): ReactElement {
  return (
    <div ref={show} role="status" className="scroll-mb-20 space-y-2 rounded-lg border p-4">
      <h2 className="text-lg font-semibold tracking-tight">{text.valid}</h2>
      <p className="text-sm text-muted-foreground">{text.validText}</p>
      <Table aria-label={text.valid}>
        <TableHeader>
          <TableRow>
            <TableHead>{text.code}</TableHead>
            <TableHead>{text.property}</TableHead>
            <TableHead>{text.formula}</TableHead>
            <TableHead>{text.origin}</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {properties.map((p) => (
            <TableRow key={p.code}>
              <TableCell className="font-medium">{p.code}</TableCell>
              <TableCell className="whitespace-normal">{p.title}</TableCell>
              <TableCell className="font-mono text-xs whitespace-normal">{p.formula}</TableCell>
              <TableCell className="whitespace-normal text-muted-foreground">{p.origin}</TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>
    </div>
  );
}

/** Validates or starts, once every field holds a value. The buttons stay in sight: the answer,
 * at the end of the form, is scrolled to. */
function Actions({ start: startLabel }: { readonly start: string }): ReactElement {
  const { draft, changed, reset } = useEditor();
  const navigate = useNavigate();
  const check = useCheckProblem();
  const start = useStartRun();
  const [asked, setAsked] = useState<readonly Part[]>([]);
  const { request } = draft;
  const wrong = wrongIn(draft, asked);
  const send = (parts: readonly Part[], then: () => void): void => {
    check.reset();
    start.reset();
    setAsked(parts);
    if (!wrongIn(draft, parts).length) then();
  };
  const validate = (): void => send(["problem"], () => check.mutate(request.problem));
  const run = (): void =>
    send(["problem", "workload", "objectives"], () =>
      start.mutate(request, {
        onSuccess: (made) => {
          reset();
          void navigate(runPath(made.id));
        },
      }),
    );
  const checked = check.variables === request.problem ? check.data : undefined;
  return (
    <>
      {wrong.length ? <Problems title={text.fixFirst} problems={wrong} /> : null}
      {check.error ? (
        <Problems title={text.refusedProblem} problems={errorsOf(check.error)} />
      ) : null}
      {start.error ? <Problems title={text.refusedRun} problems={errorsOf(start.error)} /> : null}
      {checked ? <Properties properties={checked.properties} /> : null}
      <div className="sticky bottom-0 z-10 flex flex-wrap items-center gap-3 border-t bg-background py-3">
        <Button onClick={run} disabled={start.isPending}>
          {startLabel}
        </Button>
        <Button variant="outline" onClick={validate} disabled={check.isPending}>
          {text.validate}
        </Button>
        {changed ? (
          <Button
            variant="ghost"
            onClick={() => {
              reset();
              setAsked([]);
            }}
          >
            {text.reset}
          </Button>
        ) : null}
        <span className="text-sm text-muted-foreground">{text.background}</span>
      </div>
    </>
  );
}

/** Puts a template in place of the problem. */
function Template({
  meta,
  onReplaced,
}: {
  readonly meta: Meta;
  readonly onReplaced?: (template: string) => void;
}): ReactElement {
  const { draft, replace } = useEditor();
  const { problem } = draft.request;
  const template = templateOf(meta, problem) ?? OTHER;
  const names = Object.keys(meta.scenarios).map((name) => [name, name] as const);
  return (
    <div className="flex flex-wrap items-end gap-x-6 gap-y-2">
      <SelectField
        label={text.template}
        value={template}
        options={[...(template === OTHER ? [[OTHER, text.otherTemplate] as const] : []), ...names]}
        onChange={(name) => {
          const chosen = meta.scenarios[name];
          if (!chosen) return;
          replace("problem", chosen, onReplaced && newKey(name));
          onReplaced?.(name);
        }}
      />
      <p className="text-sm text-muted-foreground">
        {text.schema} <span className="font-mono">{problem.schema}</span>
      </p>
    </div>
  );
}

function RequestForm({
  meta,
  draftKey,
  from,
  start,
  onTemplate,
}: {
  readonly meta: Meta;
  readonly draftKey: string;
  readonly from: RunRequest;
  /** What the button that starts the run reads. */
  readonly start: string;
  readonly onTemplate?: (template: string) => void;
}): ReactElement {
  const editor = useDraft(draftKey, from);
  return (
    <EditorProvider value={editor}>
      <div className="space-y-6">
        <Template meta={meta} onReplaced={onTemplate} />
        <div className="grid items-start gap-6 xl:grid-cols-2">
          <Panel title={text.definition}>
            <ProblemFields />
            <ProblemRest />
          </Panel>
          <div className="space-y-6">
            <Panel title={text.workload}>
              <WorkloadFields meta={meta} />
            </Panel>
            {editor.draft.request.workload ? (
              <Panel title={text.objectives}>
                <ObjectiveFields meta={meta} />
              </Panel>
            ) : null}
          </div>
        </div>
        <Actions start={start} />
      </div>
    </EditorProvider>
  );
}

function Title({ title, intro }: { readonly title: string; readonly intro: string }): ReactElement {
  return (
    <div className="space-y-1">
      <h1 className="text-2xl font-semibold tracking-tight">{title}</h1>
      <p className="text-muted-foreground">{intro}</p>
    </div>
  );
}

/** A new run, from a template. */
export function NewRunScreen(): ReactElement {
  const [params] = useSearchParams();
  const navigate = useNavigate();
  const meta = useMeta();
  const template = params.get(TEMPLATE_PARAM) ?? DEFAULT_TEMPLATE;
  if (meta.isPending) return <Loading />;
  if (!meta.data) {
    return <Failed what={text.new} error={meta.error} retry={() => void meta.refetch()} />;
  }
  const from = startingRequest(meta.data, template);
  if (!from) {
    return <Failed what={text.unknownTemplate(template)} error={new Error(text.noTemplate)} />;
  }
  return (
    <div className="mx-auto max-w-6xl space-y-6">
      <Title title={text.new} intro={text.newIntro} />
      <RequestForm
        meta={meta.data}
        draftKey={newKey(template)}
        from={from}
        start={text.start}
        onTemplate={(name) => void navigate(newPath(name), { replace: true })}
      />
    </div>
  );
}

/** The inputs of a run, to look at or to run again. */
export function RunProblemScreen(): ReactElement {
  const { run: id = "" } = useParams();
  const meta = useMeta();
  const run = useRun(id);
  if (meta.isPending || run.isPending) return <Loading />;
  if (!meta.data || !run.data) {
    const failed = meta.data ? run : meta;
    return (
      <Failed
        what={text.problem}
        error={failed.error ?? new Error(id)}
        retry={() => void failed.refetch()}
      />
    );
  }
  return (
    <div className="space-y-6">
      <Title title={text.problem} intro={text.runIntro(id)} />
      <RequestForm
        meta={meta.data}
        draftKey={`run ${id}`}
        from={run.data.request}
        start={text.again}
      />
    </div>
  );
}
