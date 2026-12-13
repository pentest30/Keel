# Arm C: Keel

- `{ARM INPUTS}`:
  "- **The skill:** `{RUN}/skill/SKILL.md`, with `references/code-signs.md` and
  `references/report-template.md` in the same folder. Read all three before anything else,
  and follow the skill.
  - **Keel:** call its MCP tools through a small client, from any folder other than the
  codebase: `py -3 -I {RUN}/tools/keel_mcp.py <tool> '<arguments as JSON>'`, or
  `... keel_mcp.py <tool> @<file holding the arguments as JSON>`. It prints the tool's
  structured result, or the error message with exit code 1. Tool names and arguments are
  those of the skill's "Calls" table; give `problem_file` and `protocol_file` as absolute
  paths with forward slashes. The CLI is `{RUN}/tools/keel.exe` if you need it."
- `{ARM COMMANDS}`: " and run only the Keel client or CLI".
- `{ARM CONSTRAINTS}`: "- Write files only in `{RUN}/work/`: the problem and design JSON,
  and each Keel result your report relies on. Run one Keel call at a time, in the
  foreground, and bound `keel_repair` as the skill says; if a call runs past 10 minutes,
  stop it and say so."
- `{ARM OUTPUT}`: "Follow the skill's report template: it covers these points."

The skill is Keel's `plugin/skills/model-codebase` at commit `23418f2`; Keel is built from
the same `main`.
