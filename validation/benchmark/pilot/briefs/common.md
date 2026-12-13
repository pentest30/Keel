# Brief shared by the three arms

Each run receives this text, with the flow's question, rules and paths filled in, and the
part for its arm (`a.md`, `b.md` or `c.md`) inserted where marked.

```markdown
You are reviewing the reliability of a message-driven flow in an open-source codebase,
for a team that uses it. The team asks:

> {QUESTION}

The team also tells you:

{RULES}

## Inputs

- **The codebase:** `{SNAPSHOT}`, a read-only snapshot of the repository at a fixed
  commit, limited to the code of this flow and its documentation. Never write to it, never
  build, restore, test or run anything in it, and never run a command from inside it.
{ARM INPUTS}

## Constraints

- Use only the inputs above. Do not read anything else on this machine: never open any
  folder other than `{SNAPSHOT}` and `{RUN}`. Do not browse the web, and do not look up
  this project's issues, pull requests or history: review the code as it is.
- Read files{ARM COMMANDS}: no network, no git, no package installs, no builds.
- Nobody can answer questions during this run: where you would ask, make the most
  reasonable choice and say so in the report.
- Work efficiently: search before reading, and read only what the flow needs.
{ARM CONSTRAINTS}

## Output

Your final message is the report, in English:
- the verdict, and a direct answer to the team's question;
- each finding as a numbered scenario citing `file:line`, with the faults it needs and
  what is lost, duplicated or left half done;
- the evidence for each fact you rely on;
- the questions that would decide what you could not settle, and who can answer them;
- options to fix what you found, in the order to deploy them.
{ARM OUTPUT}
```
