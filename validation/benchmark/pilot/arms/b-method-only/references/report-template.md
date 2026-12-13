# Report template

Write the report in the user's language. Keep each section short; leave out a section
that would be empty, except "Claims without evidence" and "Outside the review": write
"none" there.

```markdown
# <Flow>: reliability review of the current design

**Verdict:** <VERIFIED | CONDITIONAL | REJECTED | INCONCLUSIVE>, for the faults considered
(<the faults, and at most how many crashes per scenario>).
**Facts:** <facts file>.

<The team's question answered in its own words, part by part (can the event be lost?
applied twice? left half done?), saying which parts the review could not settle.>

## What the design does

<One paragraph in the team's words: the commit point, the request path, the workers, the
consumer's deduplication. When the code has no broker, say which row plays the outbox
row, which job the relay, and what acknowledges a send.>

## Findings

<For each broken guarantee: the guarantee, what goes wrong in plain words, the scenario
in numbered steps citing the code, and the faults it needs. When a scenario depends on
something outside the code, say so; when the code shows another route to the same failure
that needs fewer faults, describe it too. For CONDITIONAL: what the verdict waits on.>

## Evidence

| Fact | Value | Evidence | Why |
|---|---|---|---|
| Commit point | the order and its outbox row in one transaction | `src/orders/place_order.rs:42-57` | both inserts share the transaction committed at line 57 |

## Claims without evidence

| Fact | Value | What would settle it |
|---|---|---|

<Also list the facts kept as the conservative choice rather than observed (their note
says so): they are questions too.>

## Questions that decide the verdict

<Each question in the domain's terms: who can answer it (a role, such as the database
administrators or the partner), and the verdict each answer leads to. Then the facts
whose answer changes nothing, and the facts the code settles. When no answer can make the
current flow safe, say so, then give the questions that decide the proposed changes.>

## Questions outside the review

<Hops and preconditions the review cannot settle, whose answers decide whether the facts
describe the running system: where a file lands, whether a job runs, what a consumer does
with a partial file. For each: who can answer it and why it matters.>

## Options

<When the flow is not safe: the changes in plain words, each with the guarantees it
restores and what it depends on, and the order in which to deploy them. Options for the
team, not decisions.>

## Outside the review

<What the code does that the review could not settle, and why.>

## Scope

<The guarantees chosen and why; the faults considered; what was not explored (other
flows, other services).>
```
