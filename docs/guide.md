# Guide

## The window

Touchdown fills the terminal window and lays everything out again when you change its size. Scroll with the mouse wheel or `Page Up` and `Page Down`; drag to copy text. When you leave, your terminal looks as it did before, with one line that sums up the session. `touchdown resume` continues the conversation.

Before the first message, and after a task, it offers a few next steps that fit the project. Choose one with the arrows and `Enter`, or ignore them and type.

Once there is something to show, a panel at the right lists the tests that had to be fixed and the files that changed. The ball reaches the goal line only when the project's check passes. Click a file, or type `/diff name`, to see its whole change. `Ctrl+P` hides the panel; it then becomes one line above the text box, as it does in small windows.

## Going back

Press `Esc` twice, or type `/rewind`, and choose an earlier message. You can take back the chat, the files, or both, and your message returns to the input line to change it. Files that you edited yourself since then are left alone.

`/context` shows what fills the model's memory. When a conversation gets long, the older part is summed up and the newest messages stay word for word; `/compact` does this at once.

`/btw` asks a question on the side, also while the agent works. The answer does not become part of the task.

## Scripts

```sh
touchdown run "fix the failing test"            # exit code 0 when done, 2 when the check still fails
touchdown run -q "summarise the last commit"    # only the answer
touchdown run --json "fix the failing test"     # one JSON object per line
touchdown run --session last "now add a test"   # continue the newest conversation
```

With `--json`, every line has a `type`: `start`, `text`, `tool`, `notice` or `result`. The last line is the result:

```json
{"type":"result","outcome":"passed","text":"…","error":null,"files":["src/app.py"],"session":"…","model":"…","steps":3,"seconds":9.0,"cost_usd":0.0015,"tokens":{"input":6800,"cached":0,"output":410}}
```

`outcome` is `passed` (the check passed), `finished` (there was no check), `failing`, `stopped` or `error`. `cost_usd` is `null` when prices are unknown.

## Editors

`touchdown acp` speaks the [Agent Client Protocol](https://agentclientprotocol.com), so editors that support it can show Touchdown in their agent panel. Run `touchdown login` in a terminal first. In Zed, add to the settings:

```json
{ "agent_servers": { "Touchdown": { "type": "custom", "command": "touchdown", "args": ["acp"] } } }
```

## The check

After the agent edits code, Touchdown runs your project's check command and sends any failure back to the model. It finds the command by itself for Rust, Go, Node, Python, Swift, Elixir, Java and `make test`. To set it:

```sh
touchdown check "npm test && npm run lint"
```

For one run: `--check "pytest tests/api"`, or `--check ""` for none. The check runs without internet.

After each edit the model is also told which tests use the changed file, so it can run those first.

## `.brain`

Touchdown creates `.brain/` in your project. Git ignores it.

| File | What it is |
|---|---|
| `notes.md` | Decisions, habits and lessons. Plain text: edit or delete anything |
| `map.json`, `words.bin` | Where things are defined and used. Rebuilt from your code when it changes |
| `sessions/` | Your conversations |
| `check` | The check command, if you set one |
| `rules.toml` | Your rules for this project, if you write any |

`touchdown brain` shows what models are told. `touchdown brain forget` deletes it all. Secrets are never written there.

## Parallel work

```sh
touchdown parallel "add tests for login" "translate the settings page"
```

Each agent works in its own copy of the project. Finished work is merged one piece at a time, an agent resolves conflicts, and the check runs on the result. Only then does it appear in your folder, as normal commits. If anything fails, your folder is untouched and the work is kept on a branch. You need a git project with no uncommitted changes.

## Your own rules

In `config.toml` for all projects, under `[rules]`:

```toml
[rules]
allow = ["npm run deploy *"]      # run without asking
ask = ["docker *"]                # always ask first
block = ["terraform destroy *"]   # never run
protect = ["migrations/", "*.lock"]  # files the agent must not change, as in .gitignore
```

For one project, put the same lines without `[rules]` in `.brain/rules.toml`. Rules add up. `block` wins over `ask`, and `ask` over `allow`. A `*` at the end stands for any further words. Tools have names too: `block = ["search_web"]`. No rule can allow what the fixed safety rules forbid. On a computer without a sandbox, `protect` stops the edit tools but not shell commands; add `block` or `ask` rules there.

## The web

The agent can read web pages. To let it search too, add a key for one service, or the address of your own SearXNG:

```sh
touchdown login brave      # or tavily, exa
touchdown login searxng
```

With more than one, choose in `config.toml`; `off` stops searching:

```toml
[web]
search = "tavily"
```

## Settings

`~/.config/touchdown/config.toml`; `touchdown config` prints it.

```toml
model = "auto"
mode = "auto"          # auto, ask or plan
spend_limit_usd = 5.0  # per session
max_fix_rounds = 8     # how often a failing check is retried
theme = "dark"         # dark or light; left out, the terminal is asked
panel = false          # hides the panel with tests and changed files

[presets]
balanced = "deepseek/deepseek-v4.1-flash-1214"
```
