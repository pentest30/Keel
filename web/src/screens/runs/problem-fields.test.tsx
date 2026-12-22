// What each field of the form that starts a run changes in what it sends: its own value alone.
import { fireEvent, screen } from "@testing-library/react";
import type { UserEvent } from "@testing-library/user-event";
import { problemText as text } from "@/messages/problem";
import { type Form, form, type Path, refuse, sending, untouched, withAt } from "@/test/form";
import { recordedMeta } from "@/test/runs";

const meta = recordedMeta();

interface Edit {
  readonly label: string;
  readonly act: (user: UserEvent, field: HTMLElement) => Promise<void>;
  readonly path: Path;
  readonly to: unknown;
}

const toggles = (label: string, path: Path, to: unknown): Edit => ({
  label,
  act: (user, field) => user.click(field),
  path,
  to,
});
/** Types a text; `sent` is what is then sent, as JSON, or none when the value is left out. */
const types = (label: string, typed: string, path: Path, sent?: string): Edit => ({
  label,
  act: async (user, field) => {
    await user.clear(field);
    if (typed) await user.type(field, typed);
  },
  path,
  to: sent === undefined ? undefined : (JSON.parse(sent) as unknown),
});
const selects = (label: string, option: string, path: Path): Edit => ({
  label,
  act: (user, field) => user.selectOptions(field, option),
  path,
  to: option,
});

/** Makes each edit in turn: the form then sends what it sent before, with that value alone
 * changed. */
async function checkEdits(f: Form, edits: readonly Edit[]): Promise<void> {
  const first = await sending(f);
  await edits.reduce(async (done, e) => {
    const expected = withAt(await done, e.path, e.to);
    await e.act(f.user, screen.getByLabelText(e.label));
    expect(await sending(f), e.label).toEqual(expected);
    return expected;
  }, Promise.resolve(first));
}

const FALSE_REQUIREMENTS = ["per_key_convergence", "broker_holds_confirmed"];
const OFF_FAILURES = ["dedup_expiry", "append_dedup_window"];

describe("each field changes its own value alone", () => {
  const db = meta.scenarios["db-first"];

  it("in what the problem requires", async () => {
    await checkEdits(await form("/r/new", refuse), [
      types(text.name, "Orders", ["problem", "name"], '"Orders"'),
      toggles(
        text.authority.journal,
        ["problem", "allowed_authorities"],
        ["database", "broker", "journal"],
      ),
      toggles(text.authority.database, ["problem", "allowed_authorities"], ["broker", "journal"]),
      ...Object.entries(text.requirement).map(([key, label]) =>
        toggles(
          label,
          ["problem", "requirements", key],
          FALSE_REQUIREMENTS.includes(key) || !db?.requirements[key],
        ),
      ),
    ]);
  });

  it("in the platform and the failures", async () => {
    await checkEdits(await form("/r/new", refuse), [
      ...Object.entries(text.capability).map(([key, label]) =>
        selects(label, "no", ["problem", "capabilities", key]),
      ),
      types(text.maxCrashes, "2", ["problem", "failures", "max_crashes"], "2"),
      ...Object.entries(text.failure).map(([key, label]) =>
        toggles(label, ["problem", "failures", key], OFF_FAILURES.includes(key)),
      ),
    ]);
  });

  it("in the domain and the limits", async () => {
    await checkEdits(await form("/r/new?template=two-aggregates", refuse), [
      types(text.stock, "80", ["problem", "domain", "stock"], "80"),
      types(text.quantities, "10, 20 30", ["problem", "domain", "quantities"], "[10,20,30]"),
      types(text.keys, "0 1 2", ["problem", "domain", "keys"], "[0,1,2]"),
      types(text.keys, "", ["problem", "domain", "keys"]),
      types(text.limit.max_steps, "2", ["problem", "limits", "max_steps"], "2"),
      types(text.limit.max_states, "1000", ["problem", "limits", "max_states"], "1000"),
      types(text.limit.max_candidates, "50", ["problem", "limits", "max_candidates"], "50"),
    ]);
  });

  it("in the workload", async () => {
    const outages = ["workload", "failures"];
    await checkEdits(await form("/r/new", refuse), [
      selects(text.arrivals, "poisson", ["workload", "arrival", "kind"]),
      types(text.rate, "12.5", ["workload", "arrival", "rate_per_s"], "12.5"),
      types(text.duration, "60", ["workload", "duration_s"], "60"),
      types(text.aggregates, "4", ["workload", "aggregates"], "4"),
      types(text.seed, "7", ["workload", "seed"], "7"),
      types(text.repetitions, "3", ["workload", "repetitions"], "3"),
      types(
        text.brokerOutages,
        "1-2, 5-6.5",
        [...outages, "broker_outages"],
        '[{"start_s":1,"end_s":2},{"start_s":5,"end_s":6.5}]',
      ),
      types(text.dbOutages, "3-4", [...outages, "db_outages"], '[{"start_s":3,"end_s":4}]'),
      types(
        text.journalOutages,
        "8-9",
        [...outages, "journal_outages"],
        '[{"start_s":8,"end_s":9}]',
      ),
      types(text.brokerOutages, "", [...outages, "broker_outages"], "[]"),
    ]);
    expect(screen.getByLabelText(text.preset)).toHaveDisplayValue(text.customWorkload);
  });

  it("in the objectives and what is simulated", async () => {
    const [reference] = meta.catalog;
    const kept = meta.default_objectives.filter((k) => k !== "peak_backlog");
    const inOrder = meta.metrics.map((m) => m.key).filter((k) => kept.includes(k));
    const f = await form("/r/new", refuse);
    await checkEdits(f, [
      types(text.weightOf("peak storage"), "2.5", ["weights"], '[["peak_storage",2.5]]'),
      types(
        text.weightOf("peak backlog"),
        "1",
        ["weights"],
        '[["peak_storage",2.5],["peak_backlog",1]]',
      ),
      types(text.weightOf("peak storage"), "", ["weights"], '[["peak_backlog",1]]'),
      toggles(text.sensitivity, ["workload_sensitivity"], true),
      toggles(reference?.name ?? "", ["include"], [reference?.id]),
      toggles(reference?.name ?? "", ["include"], []),
    ]);
    // Without an objective, its weight goes too.
    await f.user.click(screen.getByLabelText("peak backlog (ops)"));
    expect(screen.queryByLabelText(text.weightOf("peak backlog"))).not.toBeInTheDocument();
    expect(await sending(f)).toEqual({
      ...(untouched("db-first") as object), // an object, by construction
      objectives: inOrder,
      workload_sensitivity: true,
    });
  });

  it("keeps one objective at least", async () => {
    await form("/r/new");
    const chosen = screen
      .getAllByRole("checkbox", { checked: true })
      .filter((box) => box.closest("tr"));
    chosen.slice(1).forEach((box) => fireEvent.click(box));
    expect(chosen[0]).toBeDisabled();
    expect(screen.getByText(text.lastObjective)).toBeInTheDocument();
  });
});
