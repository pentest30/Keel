# Keel plugin for Claude Code

The plugin starts `keel mcp`, which gives the assistant Keel's tools. It also adds the
`model-codebase` skill: the assistant explores a codebase, models how one flow commits a
decision and makes it visible to others, cites the file and lines behind each fact, then
verifies the model with Keel and reports the verdict, the evidence and the questions that
decide it.

## Install

1. Put the `keel` binary on your `PATH`, from a clone of this repository:

   ```bash
   cargo install --path .
   ```

2. In Claude Code:

   ```
   /plugin marketplace add pentest30/Keel
   /plugin install keel@keel
   ```

   To try it for one session from a clone, without installing it:
   `claude --plugin-dir ./plugin`.

If you already registered `keel mcp` yourself (`claude mcp add keel`), that entry is now
redundant.

## Use

Open the repository to model and run `/keel:model-codebase`, or ask for it, for example:
"Can the order service lose or duplicate the order-confirmed event? Check it with Keel."

The model goes to a `keel/` folder at the root of that repository unless you name another
place; nothing is committed unless you ask.

## Other assistants

`skills/model-codebase/` is a plain [Agent Skill](https://agentskills.io): copy the folder
where your assistant loads skills, and register `keel mcp` as an MCP server.
