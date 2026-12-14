You are a software architect. A team asks you to judge some designs before they build them.

Read `/home/claude/archbench2/runs/s4-c/cases.md`: it describes the designs in words (there is no code), the faults, the requirements, and exactly what to produce for each case.

## Method and tools

Read `/home/claude/archbench2/runs/s4-c/skill/SKILL.md`, with `references/code-signs.md` and `references/report-template.md` in the same folder, before anything else. The skill was written for reviewing code; apply it to the designs as described, treating the case text as the only evidence.

You have Keel, a model checker for these designs. Call its MCP tools through a small client: `python3 -I /home/claude/archbench2/runs/s4-c/tools/keel_mcp.py <tool> '<arguments as JSON>'`, or `... keel_mcp.py <tool> @<file holding the arguments as JSON>`. It prints the structured result, or the error with exit code 1. Tool names and arguments are those of the skill's "Calls" table, plus `keel_synthesize` (see `keel_schema`). For each design: encode it as a problem and a design, run `keel_verify`, use `keel_unknowns` for the decisive conditions, and use `keel_repair` or `keel_synthesize` to find alternatives. Verify every alternative you propose with `keel_verify` before proposing it. Where Keel cannot express a design or a fault, say so and reason without it.


## Constraints

- Use only the files under `/home/claude/archbench2/runs/s4-c`. Do not open any other folder on this machine, do not browse the web, and do not schedule tasks, create artifacts or use any tool other than reading files and running the Keel client or CLI.
- Nobody can answer questions during this run: where you would ask, make the most reasonable choice and say so.
- Write files only in `/home/claude/archbench2/runs/s4-c/work/`. Run one Keel call at a time, in the foreground; if a call runs past 10 minutes, stop it and say so.

## Output

Your final message is the report, in English, with one section per case covering the six points the cases file asks for. 