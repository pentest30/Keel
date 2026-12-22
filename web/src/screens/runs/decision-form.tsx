// The form that records a decision: the design chosen among those Keel verified, why, and why
// not the others. Keel checks it, and says what is missing.
import { type ReactElement, type ReactNode, useId, useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { errorsOf } from "@/lib/http";
import { decisionText as text } from "@/messages/decision";
import { useDecide } from "@/runs/api";
import { type DecisionForm as Form, toDecision } from "@/runs/decision";
import { useDecisionDraft } from "@/runs/decision-drafts";
import { namedDesigns, namesOf } from "@/runs/designs";
import type { Choosable, Run } from "@/runs/types";
import { FrontierBadge } from "./frontier-badge";
import { Problems } from "./problems";
import { Section } from "./section";

function missing({ chosen, rationale }: Form): readonly string[] {
  return [...(chosen ? [] : [text.chooseFirst]), ...(rationale.trim() ? [] : [text.explainFirst])];
}

function Option({
  option,
  name,
  compared,
  group,
  chosen,
  whyNot,
  onChoose,
  onWhyNot,
}: {
  readonly option: Choosable;
  readonly name: string;
  /** Whether a simulation compared the designs: none is on a frontier otherwise. */
  readonly compared: boolean;
  readonly group: string;
  /** The id of the chosen design; empty while none is. */
  readonly chosen: string;
  readonly whyNot: string;
  readonly onChoose: () => void;
  readonly onWhyNot: (why: string) => void;
}): ReactElement {
  const { id, frontier } = option;
  const selected = chosen === id;
  return (
    <li
      data-option={id}
      className={selected ? "rounded-lg border-2 border-foreground p-3" : "rounded-lg border p-3"}
    >
      <label className="flex flex-wrap items-center gap-2 text-sm">
        <input
          type="radio"
          name={group}
          value={id}
          checked={selected}
          onChange={onChoose}
          className="size-4 accent-primary"
        />
        <span className="font-medium">{name}</span>
        <span className="font-mono text-xs text-muted-foreground">{id}</span>
        {compared ? <FrontierBadge frontier={frontier} /> : null}
      </label>
      {chosen && !selected ? (
        <Input
          aria-label={text.whyNot(id)}
          placeholder={text.whyNotHint}
          value={whyNot}
          onChange={(e) => onWhyNot(e.target.value)}
          className="mt-2"
        />
      ) : null}
    </li>
  );
}

function Labelled({
  label,
  hint,
  children,
}: {
  readonly label: string;
  readonly hint?: string;
  readonly children: (id: string) => ReactNode;
}): ReactElement {
  const id = useId();
  return (
    <div className="space-y-1">
      <label htmlFor={id} className="block text-sm font-medium">
        {label}
        {hint ? <span className="font-normal text-muted-foreground"> · {hint}</span> : null}
      </label>
      {children(id)}
    </div>
  );
}

const RATIONALE_ROWS = 4;
const UNRESOLVED_ROWS = 3;

export function DecisionForm({
  run,
  options,
}: {
  readonly run: Run;
  readonly options: readonly Choosable[];
}): ReactElement {
  const group = useId();
  const { form, edit, reset } = useDecisionDraft(run);
  const decide = useDecide(run.id);
  const [asked, setAsked] = useState(false);
  const wrong = asked ? missing(form) : [];
  const { comparison } = run.results;
  const compared = comparison !== null;
  const names = namesOf(namedDesigns(comparison?.designs ?? []));
  const send = (): void => {
    decide.reset();
    setAsked(true);
    if (missing(form).length) return;
    decide.mutate(toDecision(form), {
      onSuccess: () => {
        reset();
        setAsked(false);
      },
    });
  };
  return (
    <Section title={text.record} intro={compared ? text.comparedText : text.notComparedText}>
      <form
        className="space-y-4 rounded-lg border bg-card p-4"
        onSubmit={(e) => {
          e.preventDefault();
          send();
        }}
      >
        <fieldset>
          <legend className="mb-2 text-sm font-medium">{text.design}</legend>
          <ul className="space-y-2">
            {options.map((option) => (
              <Option
                key={option.id}
                option={option}
                name={names.get(option.id) ?? (option.label || option.id)}
                compared={compared}
                group={group}
                chosen={form.chosen}
                whyNot={form.whyNot[option.id] ?? ""}
                onChoose={() => edit({ chosen: option.id })}
                onWhyNot={(why) => edit({ whyNot: { ...form.whyNot, [option.id]: why } })}
              />
            ))}
          </ul>
        </fieldset>
        <Labelled label={text.rationale}>
          {(id) => (
            <Textarea
              id={id}
              rows={RATIONALE_ROWS}
              value={form.rationale}
              onChange={(e) => edit({ rationale: e.target.value })}
            />
          )}
        </Labelled>
        <Labelled label={text.unresolved} hint={text.unresolvedHint}>
          {(id) => (
            <Textarea
              id={id}
              rows={UNRESOLVED_ROWS}
              value={form.unresolved}
              onChange={(e) => edit({ unresolved: e.target.value })}
            />
          )}
        </Labelled>
        <Labelled label={text.decidedBy}>
          {(id) => (
            <Input
              id={id}
              value={form.decidedBy}
              onChange={(e) => edit({ decidedBy: e.target.value })}
              className="max-w-sm"
            />
          )}
        </Labelled>
        {wrong.length ? <Problems title={text.fixFirst} problems={wrong} /> : null}
        {decide.error ? <Problems title={text.refused} problems={errorsOf(decide.error)} /> : null}
        <div className="flex flex-wrap items-center gap-3">
          <Button type="submit" disabled={decide.isPending}>
            {text.submit}
          </Button>
          <p role="status" className="text-sm">
            {decide.data ? text.recorded(decide.data.seq) : null}
          </p>
        </div>
      </form>
    </Section>
  );
}
