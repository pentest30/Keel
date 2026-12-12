# Report template

Write the report in the user's language. Keep each section short; leave out a section
that would be empty, except "Claims without evidence" and "Outside the model": write
"none" there.

```markdown
# <Flow>: Keel verification of the current design

**Verdict:** <VERIFIED | CONDITIONAL | REJECTED | INCONCLUSIVE>, within the model's scope
(<n> concurrent operations, at most <n> crash(es), failures modeled: <list>).
**Model:** <problem file>, <design file>. Keel <engine_version>.

## What the design does

<One paragraph in the team's words: the commit point, the request path, the workers, the
consumer's deduplication.> Keel structure: `<signature>`.

## Findings

<For each violated property: its code and title, what goes wrong in plain words, the
counterexample in a few steps, and the code it points to. For CONDITIONAL: the
capabilities the verdict waits on.>

## Evidence

| Fact | Value in the model | Evidence | Why |
|---|---|---|---|
| design.steps[0] | DB_COMMIT[check+effect+outbox] | `src/orders/place_order.rs:42-57` | the order and its outbox row commit in one transaction |

## Claims without evidence

| Fact | Value | What would settle it |
|---|---|---|

## Questions that decide the verdict

<From keel_unknowns, in the order of its decision tree: each question, who can answer it
(a role, such as the database administrators or the partner), and the verdict each answer
leads to. Then the facts not worth asking.>

## Options

<When the design is not verified: the repairs from keel_repair with their changes in
plain words, and the order from keel_migrate. Options for the team, not decisions.>

## Outside the model

<What the code does that Keel's vocabulary does not express, how it was modeled instead,
and the paths not modeled.>

## Scope

<The requirements chosen and why; Keel's assumptions from the result; what was not
explored (other flows, other services).>
```
