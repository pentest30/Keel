// The form that starts a run: what it sends (A14), what each field changes, what it refuses.
// The templates, the runs and Keel's answers are those Keel recorded (tests/fixtures/run).
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { en } from "@/messages/en";
import { problemText as text } from "@/messages/problem";
import { renderApp, startsWith } from "@/test/app";
import { click, type Form, form, refuse, sending, untouched, withAt } from "@/test/form";
import { recordedErrors, recordedMeta, recordedPost, recordedRun, RUN_CASES } from "@/test/runs";

const meta = recordedMeta();
const SEED = 7;
const STOCK = 60;
const STOCK_MAX = 80;
const TEMPLATES = Object.keys(meta.scenarios);

describe("what the form sends (A14)", () => {
  it.each(TEMPLATES)("is the template %s when nothing is changed", async (template) => {
    const f = await form(`/r/new?template=${template}`);
    await click(f, text.start);
    expect(f.sent).toEqual([{ url: "/runs", body: untouched(template) }]);
  });

  it.each(RUN_CASES)("is the run's own request when it runs again: %s", async (name) => {
    const run = recordedRun(name);
    const f = await form(`/r/${run.id}/problem`);
    await click(f, text.again);
    expect(f.sent).toEqual([{ url: "/runs", body: run.request }]);
  });

  it("starts from db-first when no template is named", async () => {
    const f = await form("/r/new");
    expect(screen.getByLabelText(text.template)).toHaveValue("db-first");
    expect(await sending(f)).toEqual(untouched("db-first"));
  });
});

describe("the choices of a template and of a preset", () => {
  it("replaces the problem alone, and names the template in the address", async () => {
    const f = await form("/r/new", refuse);
    await f.user.clear(screen.getByLabelText(text.seed));
    await f.user.type(screen.getByLabelText(text.seed), String(SEED));
    await f.user.selectOptions(screen.getByLabelText(text.template), "journal");
    expect(f.url()).toBe("/r/new?template=journal");
    expect(await sending(f)).toEqual(withAt(untouched("journal"), ["workload", "seed"], SEED));
    await f.user.selectOptions(screen.getByLabelText(text.template), "db-first");
    await click(f, text.reset);
    expect(await sending(f)).toEqual(untouched("db-first"));
  });

  it("says when the problem is no template any more", async () => {
    const f = await form("/r/new");
    await f.user.type(screen.getByLabelText(text.name), "!");
    expect(screen.getByLabelText(text.template)).toHaveDisplayValue(text.otherTemplate);
  });

  it("sends no workload for a verification alone", async () => {
    const f = await form("/r/new", refuse);
    await f.user.selectOptions(screen.getByLabelText(text.preset), text.noWorkload);
    expect(screen.getByText(text.noWorkloadText)).toBeInTheDocument();
    expect(screen.queryByLabelText(text.seed)).not.toBeInTheDocument();
    expect(await sending(f)).toEqual(withAt(untouched("db-first"), ["workload"], null));
    await f.user.selectOptions(screen.getByLabelText(text.preset), "saturated");
    expect(await sending(f)).toEqual(
      withAt(untouched("db-first"), ["workload"], meta.workload_presets["saturated"]),
    );
  });

  it("says that a template does not exist", async () => {
    renderApp("/r/new?template=nothing");
    expect(await screen.findByRole("alert")).toHaveTextContent(text.noTemplate);
  });
});

describe("a text that is not a value", () => {
  it("is kept and explained, and nothing is sent", async () => {
    const f = await form("/r/new");
    const field = screen.getByLabelText(text.quantities);
    await f.user.type(field, ", x");
    expect(field).toHaveValue("60, 60, x");
    expect(field).toBeInvalid();
    const message = text.wrong(text.quantities, text.wrongCounts);
    expect(field).toHaveAccessibleDescription(expect.stringContaining(message));
    await click(f, text.start);
    await click(f, text.validate);
    expect(f.sent).toEqual([]);
    expect(within(screen.getByRole("alert")).getByText(message)).toBeInTheDocument();
    await f.user.type(field, "{Backspace}{Backspace}{Backspace}");
    expect(field).toBeValid();
    await click(f, text.start);
    expect(f.sent).toHaveLength(1);
  });

  it("does not stop a validation of the problem when it is in the workload", async () => {
    const f = await form("/r/new", () => recordedPost("a valid problem"));
    await f.user.clear(screen.getByLabelText(text.seed));
    await click(f, text.validate);
    expect(f.sent).toHaveLength(1);
  });
});

describe("a weight that is not a number", () => {
  const badWeight = async (): Promise<Form> => {
    const f = await form("/r/new", refuse);
    await f.user.type(screen.getByLabelText(text.weightOf("peak backlog")), "x");
    return f;
  };

  it("does not stop a verification alone, where no objective is shown", async () => {
    const f = await badWeight();
    await f.user.selectOptions(screen.getByLabelText(text.preset), text.noWorkload);
    await click(f, text.start);
    expect(f.sent).toHaveLength(1);
  });

  it("stops a run with a simulation, until the workload is removed", async () => {
    const f = await badWeight();
    await click(f, text.start);
    expect(f.sent).toEqual([]);
    expect(screen.getByRole("alert")).toHaveTextContent("peak backlog");
    await f.user.selectOptions(screen.getByLabelText(text.preset), text.noWorkload);
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });
});

describe("a JSON the form cannot show", () => {
  it.each([
    ["problem", text.problemJson, ["assumes"], {}],
    ["workload", text.workloadJson, ["failures", "broker_outages"], [null]],
  ] as const)("is refused, and the %s stays as it was", async (part, label, path, value) => {
    const f = await form("/r/new", refuse);
    const before = untouched("db-first") as Readonly<Record<string, unknown>>;
    const field = screen.getByLabelText(label);
    fireEvent.change(field, {
      target: { value: JSON.stringify(withAt(before[part], path, value)) },
    });
    fireEvent.blur(field);
    expect(field).toBeInvalid();
    expect(field).toHaveAccessibleDescription(
      expect.stringContaining(text.jsonMissing(label, [path.join(".")])),
    );
    await f.user.click(screen.getByText(text.discard));
    expect(await sending(f)).toEqual(before);
  });
});

describe("the validation", () => {
  it("lists the properties Keel verifies, until the problem changes", async () => {
    const f = await form("/r/new", () => recordedPost("a valid problem"));
    await click(f, text.validate);
    const table = await screen.findByRole("table", { name: text.valid });
    expect(f.sent).toEqual([{ url: "/problems", body: meta.scenarios["db-first"] }]);
    expect(within(table).getByRole("row", { name: startsWith("INV-05") })).toBeInTheDocument();
    await f.user.type(screen.getByLabelText(text.name), "!");
    expect(screen.queryByRole("table", { name: text.valid })).not.toBeInTheDocument();
  });

  it("lists every error Keel finds", async () => {
    const f = await form("/r/new", () => recordedPost("an invalid problem"));
    await click(f, text.validate);
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(text.refusedProblem);
    recordedErrors("an invalid problem").forEach((e) => expect(alert).toHaveTextContent(e));
  });
});

describe("the start", () => {
  it("opens the candidates of the new run", async () => {
    const f = await form("/r/new");
    await click(f, text.start);
    await waitFor(() => expect(f.path()).toBe("/r/run-00001/candidates"));
  });

  it("keeps the form and lists the errors when Keel refuses", async () => {
    const f = await form("/r/new", refuse);
    await f.user.type(screen.getByLabelText(text.name), "!");
    await click(f, text.start);
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(text.refusedRun);
    recordedErrors("an invalid run").forEach((e) => expect(alert).toHaveTextContent(e));
    expect(f.path()).toBe("/r/new");
    expect(screen.getByLabelText(text.name)).toHaveValue(`${meta.scenarios["db-first"]?.name}!`);
  });
});

describe("the changes not sent yet", () => {
  it("are kept while another screen is open, until they are undone", async () => {
    const f = await form("/r/new", refuse);
    expect(screen.queryByRole("button", { name: text.reset })).not.toBeInTheDocument();
    await f.user.type(screen.getByLabelText(text.name), "!");
    await f.user.type(screen.getByLabelText(text.stock), "x");
    await f.user.click(
      within(screen.getByRole("navigation", { name: "breadcrumb" })).getByRole("link", {
        name: en.app.home,
      }),
    );
    expect(f.path()).toBe("/");
    f.go(-1);
    expect(await screen.findByLabelText(text.name)).toHaveValue(
      `${meta.scenarios["db-first"]?.name}!`,
    );
    expect(screen.getByLabelText(text.stock)).toHaveValue("100x");
    await click(f, text.reset);
    expect(screen.getByLabelText(text.stock)).toHaveValue("100");
    expect(await sending(f)).toEqual(untouched("db-first"));
  });

  it("are dropped once the run started", async () => {
    const f = await form("/r/new");
    await f.user.type(screen.getByLabelText(text.name), "!");
    await click(f, text.start);
    await waitFor(() => expect(f.path()).toBe("/r/run-00001/candidates"));
    f.go(-1);
    expect(await screen.findByLabelText(text.name)).toHaveValue(meta.scenarios["db-first"]?.name);
  });
});

const asJson = (value: unknown): string => JSON.stringify(value);

function edits(field: HTMLElement, value: string): void {
  fireEvent.change(field, { target: { value } });
  fireEvent.blur(field);
}

describe("the parts of the problem the fields do not show (D17)", () => {
  const problem = {
    ...meta.scenarios["db-first"],
    domain: { stock: STOCK, stock_max: STOCK_MAX, quantities: [STOCK] },
    assumes: ["fair_progress"],
    evidence: { "failures.lost_acks": [{ source: "doc.md" }] },
    contradicted_by: { serializable_check: [{ source: "db.md" }] },
    exceptions: [{ property: "LIV-01", behavior: "relay_gives_up" }],
  };

  it("are named, with their number", async () => {
    await form("/r/new");
    const list = screen.getByRole("region", { name: text.rest });
    expect(within(list).getByText("34 hypotheses")).toBeInTheDocument();
    meta.scenarios["db-first"]?.assumes?.forEach((h) =>
      expect(within(list).getByText(h)).toBeInTheDocument(),
    );
  });

  it("are changed by the JSON, and sent", async () => {
    const f = await form("/r/new", refuse);
    edits(screen.getByLabelText(text.problemJson), asJson(problem));
    const list = within(screen.getByRole("region", { name: text.rest }));
    [
      "1 hypothesis",
      "fair_progress",
      "serializable_check",
      "LIV-01: relay_gives_up",
      "1 fact",
      text.stocks(STOCK, STOCK_MAX),
    ].forEach((t) => expect(list.getByText(t)).toBeInTheDocument());
    expect(screen.getByLabelText(text.stock)).toHaveValue(String(STOCK));
    expect(await sending(f)).toEqual(withAt(untouched("db-first"), ["problem"], problem));
  });

  it("name a field of the problem this interface does not know", async () => {
    await form("/r/new");
    edits(screen.getByLabelText(text.problemJson), asJson({ ...problem, novelty: 1 }));
    const list = within(screen.getByRole("region", { name: text.rest }));
    expect(list.getByText("novelty")).toBeInTheDocument();
  });

  it("keep a wrong JSON, say why, and send nothing until it is corrected or discarded", async () => {
    const f = await form("/r/new", refuse);
    const field = screen.getByLabelText(text.problemJson);
    edits(field, "{");
    expect(field).toHaveValue("{");
    expect(field).toBeInvalid();
    await click(f, text.start);
    expect(f.sent).toEqual([]);
    edits(field, asJson({ ...problem, limits: undefined }));
    expect(field).toHaveAccessibleDescription(expect.stringContaining("limits.max_steps"));
    await click(f, text.discard);
    expect(field).toBeValid();
    expect(await sending(f)).toEqual(untouched("db-first"));
  });

  it("have their like in the workload", async () => {
    const f = await form("/r/new", refuse);
    const workload = { ...meta.workload_presets["outage-benchmark"], drain_s: 1 };
    edits(screen.getByLabelText(text.workloadJson), asJson(workload));
    expect(await sending(f)).toEqual(withAt(untouched("db-first"), ["workload"], workload));
  });
});

describe("the problem of a run", () => {
  it("is a section of the run", async () => {
    await form("/r/run-00001/problem");
    const nav = within(screen.getByRole("navigation", { name: en.app.screens }));
    expect(nav.getByRole("link", { name: text.problem })).toHaveAttribute("aria-current", "page");
    expect(screen.getByText(text.runIntro("run-00001"))).toBeInTheDocument();
  });

  it("shows the weights, the objectives and the reference designs of its request", async () => {
    await form("/r/run-00001/problem");
    expect(screen.getByLabelText(text.weightOf("peak backlog"))).toHaveValue("2");
    expect(screen.getByLabelText(text.sensitivity)).toBeChecked();
    expect(screen.getByText(text.included(1))).toBeInTheDocument();
  });
});
