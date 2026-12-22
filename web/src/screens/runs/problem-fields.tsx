// The problem's fields, and what is part of the problem without a field of its own: the
// hypotheses it asserts above all, which the verdicts depend on (decision D17).
import { type ReactElement, type ReactNode, useId } from "react";
import { problemText as text } from "@/messages/problem";
import { asProblem, formatNumbers, parseCount, parseNumbers } from "@/runs/request";
import type { Problem, Tri } from "@/runs/types";
import {
  CheckField,
  Group,
  JsonField,
  labelled,
  SelectField,
  TextField,
  useEditor,
} from "./form-fields";

const TRI: readonly Tri[] = ["yes", "no", "unknown"];
const TRI_OPTIONS = TRI.map((v) => [v, v] as const);

const MAX_CRASHES = "max_crashes";
const LIMITS = ["max_steps", "max_states", "max_candidates"] as const;

interface PartProps {
  readonly problem: Problem;
  /** Changes a field of the problem. */
  readonly set: <K extends keyof Problem>(key: K, value: Problem[K]) => void;
}

/** A whole number, in one of the problem's records. */
function CountField({
  field,
  label,
  hint,
  value,
  onChange,
}: {
  readonly field: string;
  readonly label: string;
  readonly hint?: string;
  readonly value: number;
  readonly onChange: (value: number) => void;
}): ReactElement {
  return (
    <TextField
      field={`problem.${field}`}
      label={label}
      hint={hint}
      value={value}
      format={String}
      parse={parseCount}
      expected={text.wrongCount}
      onChange={onChange}
      numeric
    />
  );
}

function CountsField({
  field,
  label,
  hint,
  value,
  onChange,
}: {
  readonly field: string;
  readonly label: string;
  readonly hint: string;
  readonly value: readonly number[];
  readonly onChange: (value: readonly number[]) => void;
}): ReactElement {
  return (
    <TextField
      field={`problem.${field}`}
      label={label}
      hint={hint}
      value={value}
      format={formatNumbers}
      parse={parseNumbers}
      expected={text.wrongCounts}
      onChange={onChange}
    />
  );
}

function Authorities({ problem, set }: PartProps): ReactElement {
  const allowed = problem.allowed_authorities;
  const all = labelled(text.authority, allowed);
  return (
    <Group legend={text.authorities}>
      {all.map(([key, label]) => (
        <CheckField
          key={key}
          label={label}
          checked={allowed.includes(key)}
          onChange={(on) =>
            set(
              "allowed_authorities",
              all.map(([k]) => k).filter((k) => (k === key ? on : allowed.includes(k))),
            )
          }
        />
      ))}
    </Group>
  );
}

function Requirements({ problem, set }: PartProps): ReactElement {
  const { requirements } = problem;
  return (
    <Group legend={text.requirements}>
      {labelled(text.requirement, Object.keys(requirements)).map(([key, label]) => (
        <CheckField
          key={key}
          label={label}
          checked={requirements[key] === true}
          onChange={(on) => set("requirements", { ...requirements, [key]: on })}
        />
      ))}
    </Group>
  );
}

function Capabilities({ problem, set }: PartProps): ReactElement {
  const { capabilities } = problem;
  return (
    <Group legend={text.capabilities} hint={text.capabilitiesHint}>
      {labelled(text.capability, Object.keys(capabilities)).map(([key, label]) => (
        <SelectField
          key={key}
          inline
          label={label}
          value={capabilities[key] ?? "unknown"}
          options={TRI_OPTIONS}
          onChange={(v) =>
            set("capabilities", {
              ...capabilities,
              [key]: TRI.find((t) => t === v) ?? "unknown",
            })
          }
        />
      ))}
    </Group>
  );
}

function Domain({ problem, set }: PartProps): ReactElement {
  const { domain } = problem;
  return (
    <Group legend={text.domain}>
      <div className="grid gap-3 sm:grid-cols-3">
        <CountField
          field="stock"
          label={text.stock}
          hint={text.stockHint}
          value={domain.stock}
          onChange={(stock) => set("domain", { ...domain, stock })}
        />
        <CountsField
          field="quantities"
          label={text.quantities}
          hint={text.quantitiesHint}
          value={domain.quantities}
          onChange={(quantities) => set("domain", { ...domain, quantities })}
        />
        <CountsField
          field="keys"
          label={text.keys}
          hint={text.keysHint}
          value={domain.keys ?? []}
          onChange={(keys) => set("domain", { ...domain, keys: keys.length ? keys : undefined })}
        />
      </div>
    </Group>
  );
}

function Failures({ problem, set }: PartProps): ReactElement {
  const { failures } = problem;
  const others = Object.keys(failures).filter((k) => k !== MAX_CRASHES);
  return (
    <Group legend={text.failures}>
      <div className="max-w-40">
        <CountField
          field={MAX_CRASHES}
          label={text.maxCrashes}
          hint={text.maxCrashesHint}
          value={Number(failures[MAX_CRASHES])}
          onChange={(n) => set("failures", { ...failures, [MAX_CRASHES]: n })}
        />
      </div>
      {labelled(text.failure, others).map(([key, label]) => (
        <CheckField
          key={key}
          label={label}
          checked={failures[key] === true}
          onChange={(on) => set("failures", { ...failures, [key]: on })}
        />
      ))}
    </Group>
  );
}

function Limits({ problem, set }: PartProps): ReactElement {
  const { limits } = problem;
  return (
    <Group legend={text.limits}>
      <div className="grid gap-3 sm:grid-cols-3">
        {LIMITS.map((key) => (
          <CountField
            key={key}
            field={key}
            label={text.limit[key]}
            hint={text.limitHint[key]}
            value={Number(limits[key])}
            onChange={(n) => set("limits", { ...limits, [key]: n })}
          />
        ))}
      </div>
    </Group>
  );
}

export function ProblemFields(): ReactElement {
  const { draft, edit } = useEditor();
  const { problem } = draft.request;
  const set: PartProps["set"] = (key, value) =>
    edit((r) => ({ ...r, problem: { ...r.problem, [key]: value } }));
  return (
    <>
      <TextField
        field="problem.name"
        label={text.name}
        value={problem.name}
        format={String}
        parse={String}
        expected=""
        onChange={(name) => set("name", name)}
      />
      <Authorities problem={problem} set={set} />
      <Requirements problem={problem} set={set} />
      <Capabilities problem={problem} set={set} />
      <Domain problem={problem} set={set} />
      <Failures problem={problem} set={set} />
      <Limits problem={problem} set={set} />
    </>
  );
}

function Names({ names }: { readonly names: readonly string[] }): ReactElement {
  return (
    <ul className="flex flex-wrap gap-1.5">
      {names.map((n) => (
        <li key={n} className="rounded bg-muted px-1.5 py-0.5 font-mono text-xs">
          {n}
        </li>
      ))}
    </ul>
  );
}

function Rest({
  name,
  children,
}: {
  readonly name: string;
  readonly children: ReactNode;
}): ReactElement {
  return (
    <div className="space-y-1">
      <dt className="text-muted-foreground">{name}</dt>
      <dd className="space-y-1.5">{children}</dd>
    </div>
  );
}

/** The fields above and the facts below. A field of the problem that is neither is named. */
const SHOWN: readonly string[] = [
  "schema",
  "name",
  "allowed_authorities",
  "capabilities",
  "requirements",
  "domain",
  "failures",
  "limits",
  "assumes",
  "evidence",
  "contradicted_by",
  "exceptions",
];

export function ProblemRest(): ReactElement {
  const id = useId();
  const { draft, replace } = useEditor();
  const { problem } = draft.request;
  const { assumes = [], contradicted_by = {}, exceptions = [], evidence = {}, domain } = problem;
  const contradicted = Object.keys(contradicted_by);
  const sourced = Object.keys(evidence).length;
  const others = Object.keys(problem).filter((key) => !SHOWN.includes(key));
  return (
    <section aria-labelledby={id} className="space-y-3 border-t pt-4">
      <h3 id={id} className="text-sm font-medium">
        {text.rest}
      </h3>
      <p className="text-sm text-muted-foreground">{text.restText}</p>
      <dl className="space-y-3 text-sm">
        <Rest name={text.hypotheses}>
          <p>{text.hypothesesCount(assumes.length)}</p>
          <Names names={assumes} />
        </Rest>
        {contradicted.length ? (
          <Rest name={text.contradicted}>
            <Names names={contradicted} />
          </Rest>
        ) : null}
        {exceptions.length ? (
          <Rest name={text.exceptions}>
            <Names names={exceptions.map((x) => text.exception(x.property, x.behavior))} />
          </Rest>
        ) : null}
        {sourced ? <Rest name={text.sourced}>{text.facts(sourced)}</Rest> : null}
        {typeof domain.stock_max !== "number" ? null : (
          <Rest name={text.stockRange}>{text.stocks(domain.stock, domain.stock_max)}</Rest>
        )}
        {problem.limits["explore_product"] ? (
          <Rest name={text.product}>{text.productText}</Rest>
        ) : null}
        {others.length ? (
          <Rest name={text.others}>
            <Names names={others} />
          </Rest>
        ) : null}
      </dl>
      <JsonField
        field="problem.json"
        title={text.problemJsonTitle}
        label={text.problemJson}
        value={problem}
        read={asProblem}
        onChange={(p) => replace("problem", p)}
      />
    </section>
  );
}
