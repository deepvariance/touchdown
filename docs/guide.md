# Guide

## Keys

| Key | What it does |
|---|---|
| `Enter` | send. You can also write while it works; it reads your message at the next step |
| `Alt+Enter`, or `\` then `Enter` | new line |
| `↑` `↓`, then `Enter` | choose one of the suggestions |
| `←` `→` | switch between agents |
| `Esc` | stop |
| `Esc` `Esc` | go back to an earlier message |
| `Shift+Tab` | change the mode |
| `Ctrl+P` | hide or show the panel with tests and changed files |
| `@file` | add a file or picture |
| `/` | list the commands, such as `/model`, `/login`, `/diff`, `/undo`, `/skills` and `/help` |
| Mouse wheel, `Page Up`, `Page Down` | scroll |
| Drag with the mouse | copy text |
| `Ctrl+D` | leave |

There are three modes. In *Auto*, the default, it works alone and a second model checks risky steps. In *Ask* it shows you every change and command first. In *Plan* it only reads and plans.

## Commands

| Command | What it does |
|---|---|
| `touchdown` | open the app in this project |
| `touchdown "task"` | open the app and start with a task |
| `touchdown run "task"` | do one task without the app |
| `touchdown resume` | continue the last conversation |
| `touchdown undo` | take back the last change |
| `touchdown parallel "a" "b"` | several tasks at once |
| `touchdown login [provider]` | add a provider, a key or web search. `logout` removes it |
| `touchdown models [kind]` | list the models and their prices |
| `touchdown check "npm test"` | set the command that tests this project |
| `touchdown image`, `video`, `speak`, `music`, `transcribe` | make media |
| `touchdown skills`, `plugin`, `mcp` | extend it |
| `touchdown stats` | time, cost and checks of your past requests here |
| `touchdown doctor` | check that everything is ready |

`touchdown help` lists everything.

## The window

Touchdown fills the terminal window and lays everything out again when you change its size. Scroll with the mouse wheel or `Page Up` and `Page Down`; drag to copy text. When you leave, your terminal looks as it did before, with one line that sums up the session. `touchdown resume` continues the conversation.

Before the first message, and after a task, it offers a few next steps that fit the project. Choose one with the arrows and `Enter`, or ignore them and type.

Once there is something to show, a panel at the right lists the tests that had to be fixed and the files that changed. The ball reaches the goal line only when the project's check passes. Click a file, or type `/diff name`, to see its whole change. `Ctrl+P` hides the panel; it then becomes one line above the text box, as it does in small windows.

## Agents

When a job has parts that do not need each other, Touchdown can build them at the same time. Just ask:

```
Write tests for the login, the search and the settings page. Use an agent for each.
```

You do not have to mention agents. If your request names several separate parts, it decides by itself whether splitting makes sense. `/parallel` followed by the job always splits it. If two agents would do the same work, Touchdown holds them back once and asks the main agent to divide the job better.

Each agent works in its own copy of the project and gets a tab at the top.

| In a tab | |
|---|---|
| `←` `→` with an empty text box, or a click | switch tabs |
| Type and press `Enter` | tell this agent something. In the Main tab, everybody hears it |
| `Esc` | stop only this agent. In the Main tab, `Esc` stops them all |

When all are done, the work is combined and your tests run on the result. Then it appears in your folder as normal changes that are not committed yet, and `/undo` takes them all back. If the combined work fails its tests, or no longer fits because you changed the same lines, your folder stays as it is and the work is kept on a branch.

This needs a git project. Several agents help most with a job that has large, separate parts. For a small one, a single agent is often just as quick.

From the command line, `touchdown parallel "add tests for login" "translate the settings page"` does the same and commits the result. There, commit your own changes first.

## Going back

Press `Esc` twice, or type `/rewind`, and choose an earlier message. You can take back the chat, the files, or both, and your message returns to the input line to change it. Files that you edited yourself since then are left alone.

`/context` shows what fills the model's memory. When a conversation gets long, the older part is summed up and the newest messages stay word for word; `/compact` does this at once.

`/continue` goes on after a stop, an error or a provider's limit, without a new message. You can switch with `/model` first. Touchdown never goes on by itself.

`/effort` sets how long the model thinks before it acts: `auto`, `low`, `medium` or `high`. With `auto`, the model does as it does by itself, and thinks longer once the check has failed or the work goes in circles.

`/btw` asks a question on the side, also while the agent works. The answer does not become part of the task.

## Scripts

```sh
touchdown run "fix the failing test"            # exit code 0 when done, 2 when the check still fails
touchdown run -q "summarise the last commit"    # only the answer
touchdown run --json "fix the failing test"     # one JSON object per line
touchdown run --session last "now add a test"   # continue the newest conversation
```

With `--json`, every line has a `type`: `start`, `text`, `tool`, `agent`, `notice` or `result`. The last line is the result:

```json
{"type":"result","outcome":"passed","text":"…","error":null,"files":["src/app.py"],"session":"…","model":"…","steps":3,"seconds":9.0,"cost_usd":0.0015,"tokens":{"input":6800,"cached":0,"output":410}}
```

`outcome` is `passed` (the check passed), `builds` (it builds, and there are no tests), `finished` (there was no check, or it ran out of time), `failing`, `stopped` or `error`. `cost_usd` is `null` when prices are unknown.

## Editors

`touchdown acp` speaks the [Agent Client Protocol](https://agentclientprotocol.com), so editors that support it can show Touchdown in their agent panel. Run `touchdown login` in a terminal first. In Zed, add to the settings:

```json
{ "agent_servers": { "Touchdown": { "type": "custom", "command": "touchdown", "args": ["acp"] } } }
```

## The check

After the agent edits code, Touchdown runs your project's check command and sends any failure back to the model. It finds the command by itself for Rust, Go, Node, Python, Swift, Elixir, Java, .NET, Ruby, PHP, Deno, CMake with a configured `build` folder, and `make test`. If there are no tests, it runs the build or type check where it knows one, and says only that it builds. For Ruby, PHP and others without tests, nothing is checked until you set a command:

```sh
touchdown check "npm test && npm run lint"
```

For one run: `--check "pytest tests/api"`, or `--check ""` for none. The check runs without internet.

It runs when the agent thinks it is done, not after every edit. While it works, the agent runs only the tests it needs. If the agent changes tests that existed before, you are told which.

**The closest tests first.** When the whole check took longer than 20 seconds last time, Touchdown first runs the tests closest to the changes, with pytest, `go test` and in Cargo workspaces. If they fail, the model hears of it sooner. If they pass, or fail again in the same way, everything still runs, so the whole check always decides.

**Problems right after an edit.** Off by default. With `edit_check = "auto"` in `config.toml`, a quick command such as `cargo check` runs after edits, and the model sees new problems at once. You can also write your own command there.

### Second look

Off by default, because it costs more and we are still measuring whether it helps. With `second_look = true` in `config.toml`, a fresh conversation gets your request and the change after the check has passed. It does not see what the first model thought. It writes two to five small tests in a copy of your project and runs them on the new code and on the old.

Every test has to name its reason: words from your request, or that the behaviour worked before. Touchdown checks that the reason is true, and ignores a failing test without one. Only a test that fails for a true reason can send the work back, at most twice. If a repair breaks your own check, it is taken back, unless you, a command or another agent changed files in the meantime. Then everything stays, and the work counts as failing. The new tests never end up in your project. This needs git and a sandbox.

**Slow tests.** The check may take 15 minutes. Change that with `check_minutes` in `config.toml`, or set a smaller check. A check that runs out of time counts as not tested. It does not count as failed.

**Flaky tests.** When a test fails, Touchdown runs it again before it tells the model:

- If it fails again, the failure is real and goes to the model.
- If it passes, the whole check runs once more. If that passes too, Touchdown names the test as flaky and the work counts as passed.

With pytest, `cargo test` and `go test`, the first repeat runs only the tests that failed. With other test tools the whole check is repeated, but only if it takes less than 20 seconds. This needs a test tool whose failures Touchdown can read by name, which also includes unittest, Jest, Vitest and Node's own.

**Tests that failed before.** If your tests were run on the same files before the agent changed anything, the model is told which ones already failed, so that it leaves them alone.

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
spend_limit_usd = 5.0  # per session; at 90% the model is told to finish up
max_fix_rounds = 8     # how often a failing check is retried
check_minutes = 15     # the check is stopped after this time
effort = "auto"        # how long the model thinks: auto, low, medium or high
theme = "dark"         # dark or light; left out, the terminal is asked
panel = false          # hides the panel with tests and changed files

[presets]
balanced = "deepseek/deepseek-v4.1-flash-1214"
```
