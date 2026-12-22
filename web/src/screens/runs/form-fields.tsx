// The fields of the form that starts a run. A field shows the value of the request; while a
// text is not a value, the field keeps it with the reason, and the request keeps its value.
import { createContext, type ReactElement, type ReactNode, useContext, useId } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { NativeSelect } from "@/components/ui/native-select";
import { Textarea } from "@/components/ui/textarea";
import { cn } from "@/lib/utils";
import { problemText as text } from "@/messages/problem";
import type { Editor, Part } from "@/runs/drafts";
import type { Read } from "@/runs/request";

const EditorContext = createContext<Editor | null>(null);

export const EditorProvider = EditorContext;

export function useEditor(): Editor {
  const editor = useContext(EditorContext);
  if (!editor) throw new Error("no draft is being edited here");
  return editor;
}

/** The labels of the known keys, then the keys themselves for any other one there. */
export function labelled(
  labels: Readonly<Record<string, string>>,
  present: readonly string[],
): readonly (readonly [string, string])[] {
  const others = present.filter((key) => !(key in labels)).map((key) => [key, key] as const);
  return [...Object.entries(labels), ...others];
}

export function Group({
  legend,
  hint,
  children,
}: {
  readonly legend: string;
  readonly hint?: string;
  readonly children: ReactNode;
}): ReactElement {
  return (
    <fieldset className="space-y-2">
      <legend className="mb-2 text-sm font-medium">{legend}</legend>
      {hint ? <p className="text-sm text-muted-foreground">{hint}</p> : null}
      {children}
    </fieldset>
  );
}

/** A field under its label, with what helps to fill it and what is wrong with it. */
function Labelled({
  id,
  label,
  hint,
  error,
  className,
  children,
}: {
  readonly id: string;
  readonly label: string;
  readonly hint?: string;
  readonly error?: string | null;
  readonly className?: string;
  readonly children: ReactNode;
}): ReactElement {
  return (
    <div className={cn("space-y-1", className)}>
      <label htmlFor={id} className="block text-sm">
        {label}
      </label>
      {children}
      <div id={`${id}-about`} className="space-y-0.5 text-xs text-muted-foreground">
        {error ? <p className="font-medium text-destructive">{error}</p> : null}
        {hint ? <p>{hint}</p> : null}
      </div>
    </div>
  );
}

export function CheckField({
  label,
  checked,
  onChange,
  disabled = false,
  children,
}: {
  readonly label: string;
  readonly checked: boolean;
  readonly onChange: (on: boolean) => void;
  readonly disabled?: boolean;
  /** What follows the label, and belongs to it. */
  readonly children?: ReactNode;
}): ReactElement {
  return (
    <label className="flex items-start gap-2 text-sm">
      <input
        type="checkbox"
        checked={checked}
        disabled={disabled}
        onChange={(e) => onChange(e.target.checked)}
        className="mt-0.5 size-4 shrink-0 accent-primary"
      />
      <span>
        {label}
        {children}
      </span>
    </label>
  );
}

export function SelectField({
  label,
  value,
  options,
  onChange,
  inline = false,
}: {
  readonly label: string;
  readonly value: string;
  /** The values, each with what it reads. */
  readonly options: readonly (readonly [string, string])[];
  readonly onChange: (value: string) => void;
  /** The label at the left of the choice, in a list of them. */
  readonly inline?: boolean;
}): ReactElement {
  const id = useId();
  return (
    <div className={cn(inline ? "flex items-center justify-between gap-3" : "space-y-1")}>
      <label htmlFor={id} className="block text-sm">
        {label}
      </label>
      <NativeSelect id={id} value={value} onChange={(e) => onChange(e.target.value)}>
        {options.map(([option, reads]) => (
          <option key={option} value={option}>
            {reads}
          </option>
        ))}
      </NativeSelect>
    </div>
  );
}

export function TextField<T>({
  field,
  label,
  accessibleLabel,
  hint,
  value,
  format,
  parse,
  expected,
  onChange,
  numeric = false,
  className,
}: {
  /** Its name in the draft, after the part of the request it belongs to. */
  readonly field: `${Part}.${string}`;
  readonly label?: string;
  /** Its name when no label is shown. */
  readonly accessibleLabel?: string;
  readonly hint?: string;
  readonly value: T;
  readonly format: (value: T) => string;
  readonly parse: (text: string) => T | undefined;
  /** What the text must be. */
  readonly expected: string;
  readonly onChange: (value: T) => void;
  readonly numeric?: boolean;
  readonly className?: string;
}): ReactElement {
  const id = useId();
  const { draft, type, settle } = useEditor();
  const typed = draft.typed[field];
  const change = (typedText: string): void => {
    const next = parse(typedText);
    const error = next === undefined ? text.wrong(label ?? accessibleLabel ?? "", expected) : null;
    type(field, { text: typedText, error });
    if (next !== undefined) onChange(next);
  };
  const input = (
    <Input
      id={id}
      type="text"
      inputMode={numeric ? "decimal" : "text"}
      autoComplete="off"
      spellCheck={false}
      value={typed?.text ?? format(value)}
      aria-label={label ? undefined : accessibleLabel}
      aria-invalid={Boolean(typed?.error)}
      aria-describedby={`${id}-about`}
      onChange={(e) => change(e.target.value)}
      onBlur={() => (typed && typed.error === null ? settle(field) : undefined)}
    />
  );
  if (!label) {
    return (
      <div className={className}>
        {input}
        <p id={`${id}-about`} className="text-xs font-medium text-destructive">
          {typed?.error}
        </p>
      </div>
    );
  }
  return (
    <Labelled id={id} label={label} hint={hint} error={typed?.error} className={className}>
      {input}
    </Labelled>
  );
}

function readJson<T>(label: string, json: string, read: (value: unknown) => Read<T>) {
  try {
    const result = read(JSON.parse(json));
    return "missing" in result ? { error: text.jsonMissing(label, result.missing) } : result;
  } catch (e) {
    return { error: text.jsonError(label, e instanceof Error ? e.message : String(e)) };
  }
}

const JSON_ROWS = 14;
const INDENT = 2;

/** The whole of a part, as JSON. What is typed is read when the field loses the focus. */
export function JsonField<T>({
  field,
  title,
  label,
  hint,
  value,
  read,
  onChange,
}: {
  readonly field: `${Part}.${string}`;
  readonly title: string;
  readonly label: string;
  readonly hint?: string;
  readonly value: T;
  readonly read: (value: unknown) => Read<T>;
  readonly onChange: (value: T) => void;
}): ReactElement {
  const id = useId();
  const { draft, type, settle } = useEditor();
  const typed = draft.typed[field];
  const apply = (): void => {
    if (!typed) return;
    const result = readJson(label, typed.text, read);
    if ("error" in result) type(field, { text: typed.text, error: result.error });
    else onChange(result.value);
  };
  return (
    <details className="rounded-md border p-3" open={typed?.error ? true : undefined}>
      <summary className="cursor-pointer text-sm font-medium">{title}</summary>
      <Labelled
        id={id}
        label={label}
        hint={[hint, text.jsonHint].filter(Boolean).join(" ")}
        error={typed?.error}
        className="mt-3"
      >
        <Textarea
          id={id}
          rows={JSON_ROWS}
          spellCheck={false}
          className="font-mono text-xs md:text-xs"
          value={typed?.text ?? JSON.stringify(value, null, INDENT)}
          aria-invalid={Boolean(typed?.error)}
          aria-describedby={`${id}-about`}
          onChange={(e) => type(field, { text: e.target.value, error: typed?.error ?? null })}
          onBlur={apply}
        />
      </Labelled>
      {typed?.error ? (
        <Button variant="outline" size="sm" className="mt-2" onClick={() => settle(field)}>
          {text.discard}
        </Button>
      ) : null}
    </details>
  );
}
