# Skills, tool servers, hooks and plugins

## Skills

A folder with a `SKILL.md`. Put it in `~/.config/touchdown/skills/` for yourself, or in `.touchdown/skills/` in a project. Skills in `.agents/skills/` and `.claude/skills/` work too.

```markdown
---
name: release-notes
description: Write release notes from the git history
---
Read `git log` since the last tag. Group changes by what users notice. …
```

The agent loads a skill when it fits, or you call it: `/release-notes 1.4`.

## Tool servers (MCP)

`~/.config/touchdown/mcp.json` for yourself, `.mcp.json` in a project, in the usual format:

```json
{
  "mcpServers": {
    "docs": { "command": "npx", "args": ["-y", "some-docs-server"] },
    "tickets": {
      "url": "https://mcp.example.com/mcp",
      "headers": { "Authorization": "Bearer ${TICKETS_TOKEN}" }
    }
  }
}
```

A server is either a program on your computer or a web address. `${NAME}` is filled in from your environment and `${NAME:-text}` has a fallback, so keys stay out of the file. Sign-in through a browser (OAuth) is not supported yet; use a token. Both the 2026-07-28 version of the protocol and the older 2025-06-18 one work. `touchdown mcp` lists your servers.

Tool servers run outside the sandbox, so add only ones you trust.

A project's own servers, hooks and skills stay off until you accept them, and any later change asks again.

## Hooks

Hooks run your own programs at fixed moments. `~/.config/touchdown/hooks.json` for yourself, `.touchdown/hooks.json` in a project:

```json
{
  "hooks": {
    "PreToolUse": [{ "matcher": "shell", "command": "./check-command.sh" }],
    "Stop": [{ "command": "./remind.sh" }]
  }
}
```

| Moment | A hook can |
|---|---|
| `SessionStart` | add text for the model |
| `UserPromptSubmit` | add text, or refuse the message |
| `PreToolUse` | add text, or refuse the step |
| `PostToolUse` | add text |
| `Stop` | send the agent back to work, at most three times |

The program gets one JSON object on stdin with `hook_event_name`, `session_id`, `cwd` and, for tools, `tool_name` and `tool_input`. It may print an answer:

```json
{"decision": "deny", "reason": "Use the staging server", "additional_context": "…"}
```

Exit code 2 also refuses, with the printed text as the reason. `matcher` is a pattern for the whole tool name, such as `shell`, `edit_file|write_file` or `read_web`. A hook has 30 seconds. It cannot allow what the safety rules forbid, and does not get your keys from the environment. A project's hooks run only after you accept them, and inside the sandbox.

## Plugins

A folder with a `plugin.toml` and a program in any language:

```toml
name = "word-count"
version = "1.0.0"
description = "Counts words in a file"
command = ["python3", "main.py"]

[permissions]
read_project = true     # also: write_project, network

[[tools]]
name = "count"
description = "Count the words in a file"
required = ["path"]
[tools.parameters.path]
type = "string"
```

For each call the program receives one line of JSON on stdin and prints its answer:

```json
{"tool": "count", "arguments": {"path": "README.md"}, "project": "/path/to/project"}
```

```sh
touchdown plugin add ./word-count
touchdown plugin add github:owner/name
```

You see what a plugin may do before it is installed. The system sandbox enforces it: a plugin that did not ask for the internet has none. If its files change later, it turns off until you accept it again. A plugin can bring skills in a `skills/` folder. See [examples/plugins](../examples/plugins).
