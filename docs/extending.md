# Skills, tool servers, hooks and plugins

## Skills

A skill teaches the agent how to do something. To add one, paste what you found on its website into the chat:

```
npx skills add owner/repo
```

Or give a link and say what it is: "add this skill: https://github.com/owner/repo/tree/main/skills/pdf". Touchdown shows you what is in it and asks once. You can use the skill straight away, in the same conversation.

| | |
|---|---|
| `/skills` | list your skills |
| `/skills add <link>` | add one. A GitHub link, `owner/repo`, an `npx skills add` line, or a folder such as `~/.claude/skills` |
| `/skills remove <name>` | remove one |
| `touchdown skills add <link>` | the same without opening the app |

Touchdown only copies the skill's files. It never runs `npx` or anything else to install a skill, so a site whose install line runs its own program needs the GitHub link instead.

### Write your own

Ask the agent to write one, or make a folder with a `SKILL.md`. Put it in `~/.config/touchdown/skills/` for yourself, or in `.touchdown/skills/` for a project. `.agents/skills/` and `.claude/skills/` in a project work too. A new skill in your own folder is found by itself. For a new one in a project, type `/skills trust`.

```markdown
---
name: release-notes
description: Write release notes from the git history
---
Read `git log` since the last tag. Group changes by what users notice. …
```

The agent loads a skill when it fits the task. You can also call it by name: `/release-notes 1.4`.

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

A server is either a program on your computer or a web address. `${NAME}` is filled in from your environment and `${NAME:-text}` has a fallback, so keys stay out of the file. Both the 2026-07-28 version of the protocol and the older 2025-06-18 one work. `touchdown mcp` lists your servers.

Tool servers run outside the sandbox, so add only ones you trust.

A skill with `disable-model-invocation: true` at its top runs only when you call it by name.

A project's own servers, hooks and skills stay off until you accept them, and any later change asks again.

### Sign in with the browser

Some servers at a web address want you to sign in. Touchdown then shows a notice with the command:

```sh
touchdown mcp login tickets     # opens your browser and waits
touchdown mcp logout tickets    # ends it
```

Touchdown never opens the browser by itself. Afterwards it renews the sign-in when needed. Start open sessions again to use the server. A server with an `Authorization` header in its settings uses that instead.

If the server's sign-in does not register programs by itself, create an app there with the redirect address `http://127.0.0.1/callback` (any port) and add its id. `clientSecret` and `scope` can be left out:

```json
"tickets": {
  "url": "https://mcp.example.com/mcp",
  "oauth": { "clientId": "my-app", "clientSecret": "${TICKETS_SECRET}", "scope": "read write" }
}
```

A sign-in belongs to the exact `url`. If that changes, sign in again.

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
