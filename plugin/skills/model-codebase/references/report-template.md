# Report template

Write the report in the user's language. Keep each section short; leave out a section
that would be empty, except "Claims without evidence" and "Outside the model": write
"none" there.

```markdown
# <Flow>: Keel verification of the current design

**Verdict:** <VERIFIED | CONDITIONAL | REJECTED | INCONCLUSIVE>, within the model's scope
(<n> concurrent operations, at most <n> crash(es), failures modeled: <list>).
**Model:** <problem file>, <design file>. Keel <engine_version>.

<The team's question answered in its own words, part by part (can the event be lost?
applied twice? left half done?), saying which parts the model does not cover.>

## What the design does

<One paragraph in the team's words: the commit point, the request path, the workers, the
consumer's deduplication. When the code has no broker, say how its parts map to Keel's:
which row is the outbox row, which job the relay, what acknowledges a send.> Keel
structure: `<signature>`.

## Findings

<For each violated property: its code and title, what goes wrong in plain words, the
counterexample in a few steps, and the code it points to. When the counterexample goes
through an unknown and the code proves another route to the same violation, describe
that route too. For CONDITIONAL: the capabilities the verdict waits on.>

## Evidence

| Fact | Value in the model | Evidence | Why |
|---|---|---|---|
| design.steps[0] | DB_COMMIT[check+effect+outbox] | `src/orders/place_order.rs:42-57` | the order and its outbox row commit in one transaction |

## Claims without evidence

| Fact | Value | What would settle it |
|---|---|---|

<Also list the facts kept as the conservative choice rather than observed (their note
says so): they are questions too.>

## Questions that decide the verdict

<From keel_unknowns, in the order of its decision tree, each translated into the domain's
terms: the question, who can answer it (a role, such as the database administrators or
the partner), and the verdict each answer leads to. Then the facts not worth asking, and
the facts the code settles. When no answer can verify the current design, say so, then
give the questions that decide the proposed repair.>

## Questions outside Keel

<Hops and preconditions Keel cannot express, whose answers decide whether the model
describes the running system: where a file lands, whether a job runs, what a consumer
does with a partial file. For each: who can answer it and why it matters.>

## Options

<When the design is not verified: the repairs from keel_repair, translated into the
domain's terms with their changes in plain words, and the order from keel_migrate.
Options for the team, not decisions.>

## Outside the model

<What the code does that Keel's vocabulary does not express, how it was modeled instead,
Keel's assumptions the code does not meet, and the paths not modeled.>

## Scope

<The requirements chosen and why; Keel's assumptions from the result; what was not
explored (other flows, other services).>
```
