<p align="center"><img src="assets/logo.png" alt="Touchdown logo: a player diving across the goal line" width="360"></p>

<h1 align="center">Touchdown</h1>

<p align="center">An open-source coding agent for your terminal.<br>Give it a goal. It writes the code, runs your tests, and keeps fixing until they pass.</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#benchmarks">Benchmarks</a> ·
  <a href="#models-and-providers">Models</a> ·
  <a href="#safety">Safety</a> ·
  <a href="#documentation">Docs</a> ·
  <a href="CONTRIBUTING.md">Contributing</a>
</p>

<p align="center"><img src="assets/demo.gif" alt="Touchdown finds a bug, fixes it, the check passes, and then it makes a picture for the project" width="820"></p>

<p align="center"><sub>A real session at real speed.</sub></p>

## Why Touchdown

- **It finishes the job.** After every change it runs your project's own check. A failure goes straight back to the model, and a stronger model steps in when it gets stuck.
- **It knows your project.** A private `.brain` folder maps your code and remembers decisions, so models start in the right file.
- **Any model.** TensorFactory, your ChatGPT plan, OpenAI, Anthropic, Google, OpenRouter, DeepSeek, Groq, Mistral, xAI, Ollama, LM Studio, or any address that speaks the OpenAI or Anthropic format. Switch in the middle of a conversation.
- **More than text.** It makes the images, video, speech and music your project needs, and shows pictures right in the terminal.
- **Careful by default.** Commands run in a sandbox without internet. Pushing and publishing ask you first. Go back to any earlier message, with the files as they were then.
- **Small and fast.** One program of about 7 MB, written in Rust. It is ready to type in about 3 ms and uses about 7 MB of memory while it waits.

## Install

| | |
|---|---|
| curl | `curl -fsSL https://github.com/deepvariance/touchdown/releases/latest/download/install.sh \| bash` |
| npm | `npm install -g @deepvariance/touchdown` |
| bun | `bun install -g --trust @deepvariance/touchdown` |
| brew | `brew install deepvariance/tap/touchdown` |

From source, with [Rust](https://rustup.rs) 1.88 or newer:

```sh
git clone https://github.com/deepvariance/touchdown
cd touchdown
cargo install --path crates/cli --locked
```

| System | State |
|---|---|
| macOS, Apple silicon | Works and is tested |
| macOS, Intel | Tested automatically, not by hand yet |
| Linux, x64 and arm64 | Tested automatically, not by hand yet. Needs `bubblewrap` for the sandbox; Ubuntu 24.04 [blocks it by default](docs/security.md#what-does-not) |
| Windows | Not supported yet |

## Quick start

```sh
cd my-app
touchdown
```

The first time, choose a model provider and paste a key. Then say what you want:

```
› Sessions expire far too late. Find the cause and fix it.
```

Or start with the task, or use it in a script:

```sh
touchdown "fix the login bug"
touchdown run -q "write release notes for the last tag" > NOTES.md
touchdown run --json "fix the failing test"
```

## Using it

| Command | What it does |
|---|---|
| `touchdown` | open the app in this project |
| `touchdown "task"` | open the app and start with a task |
| `touchdown run "task"` | one task without the app. Exit code 0 when done, 2 when the check still fails |
| `touchdown resume` | continue the last conversation |
| `touchdown acp` | work inside an editor such as Zed |
| `touchdown undo` | take back the last change |
| `touchdown parallel "a" "b"` | several agents at once, merged safely |
| `touchdown login [provider]` | add a provider, a key or web search; `logout` removes it |
| `touchdown models [kind]` | every model and its price |
| `touchdown check "npm test"` | set the command that proves this project works |
| `touchdown image`, `video`, `speak`, `music`, `transcribe` | media from the command line |
| `touchdown plugin`, `skills`, `mcp` | extend it |
| `touchdown doctor` | check that everything is ready |

`touchdown help` lists everything.

### In the app

It fills the window, follows its size, and gives your terminal back when you leave.

| Key | |
|---|---|
| `Enter` | send. Also while it works: it reads your message at the next step |
| `Alt+Enter`, or `\` then `Enter` | new line |
| `Esc` | stop |
| `Esc` `Esc` | go back to an earlier message: the chat, the files, or both |
| `Shift+Tab` | change the mode |
| `@file` | add a file or picture |
| `/btw why this file?` | ask on the side; the task and its chat stay as they are |
| `/` | commands: `/model`, `/undo`, `/rewind`, `/context`, `/parallel`, `/resume`, `/help` and more |
| Mouse wheel, `Page Up`, `Page Down` | scroll |
| Drag with the mouse | copy text |
| `Ctrl+D` | leave |

### Modes

| Mode | |
|---|---|
| Auto (default) | works alone; a second model checks risky steps |
| Ask | shows you every change and command first |
| Plan | reads and plans, changes nothing |

### Images and other media

```sh
touchdown image "a paper boat on a wet street" --size 16:9 -o boat.png
```

<p align="center"><img src="assets/image.png" alt="A field of moving dots turns into the finished picture in the terminal" width="820"></p>

The agent can do the same in the middle of a task, such as making a web page with its own pictures. Media needs a TensorFactory key. Anything above $0.05 asks first.

## Benchmarks

Measured on 22 December 2026 on an Apple silicon Mac with 12 cores and 24 GB of memory. Every agent used the **same model** (`deepseek/deepseek-v4.1-flash-1214`), the **same 7 tasks** and the **same meter**, which counted tokens between the agent and the server.

### Touchdown, OpenCode and Claude Code

Three runs of each task, all agents in one session.

| | Solved | Time per solved task | Median time | Cost per solved task | Model calls | Tokens read |
|---|---|---|---|---|---|---|
| **Touchdown** 0.1.0 | 21/21 | **15.6 s** | **13.4 s** | **$0.0028** | 4.0 | 12,200 |
| OpenCode 2.6.7 | 21/21 | 16.9 s | 15.1 s | $0.0087 | 5.1 | 43,500 |
| Claude Code 2.1.355 | 21/21 | 22.5 s | 21.0 s | $0.0148 | 5.5 | 73,000 |

Touchdown and OpenCode are close in time: with this few runs, a difference of about 8% can be chance. The difference in cost is about three times. Touchdown also had the slowest single run of all, 56 s on one task.

### Touchdown and jcode

A separate, earlier session, three runs of each task. Compare only within a table.

| | Solved | Time per solved task | Cost per solved task | Model calls | Tokens read |
|---|---|---|---|---|---|
| **Touchdown** 0.1.0 | 21/21 | **15.8 s** | **$0.0020** | 3.3 | 8,300 |
| jcode 1.11.275-dev | 21/21 | 50.7 s | $0.0136 | 5.6 | 67,100 |

### The app itself

| | Touchdown | jcode |
|---|---|---|
| First screen | 14 ms | 136 ms |
| Memory while waiting | 7 MB | 31 MB, plus 39 MB for its background server |
| Size of the program | 7 MB | 185 MB |

A key press is on the screen after 0.11 ms (median; 0.19 ms at the 99th percentile). After a finished task Touchdown uses 16 MB. Mapping a project of 4,035 files takes 0.17 s the first time and 0.02 s after that.

### Read this before quoting the numbers

- **The tasks are small, few, and written by us.** Every agent solved all of them, so they say nothing about who solves harder problems.
- **Claude Code is built for Claude models** and ran here with another one. With its own models it will behave differently.
- **Every token counted at full price**, because the server reported none as cached. With caching, the others' longer instructions cost much less and the gap in cost shrinks.
- The other agents do things that Touchdown does not, and part of their size and longer instructions pays for that.

A fair claim about real work needs hundreds of varied tasks. Please run it yourself and tell us what you find, above all when we lose:

```sh
TENSORFACTORY_API_KEY=... python3 bench/compare.py --agents touchdown,opencode,claude,jcode --runs 3 --limit 2.00
```

The method, all details and more measurements are in [docs/benchmark.md](docs/benchmark.md).

## Models and providers

`touchdown login` shows the list. Choose one, paste its key, done. The key is checked before it is saved, in a file that only you can read.

| Provider | Skip the list with |
|---|---|
| TensorFactory: language, image, video, speech and music with one key | `touchdown login tensorfactory` |
| ChatGPT: your plan instead of a key | `touchdown login chatgpt` |
| OpenAI, Anthropic, Google, OpenRouter, DeepSeek, Groq, Mistral, xAI | `touchdown login openai`, and so on |
| Ollama, LM Studio: models on your computer, no key | `touchdown login ollama` |
| Anything else in the OpenAI or Anthropic format | `touchdown login work --url https://models.example.com/v1` |

With TensorFactory you can also choose by need instead of by name:

| Choice | Use it for |
|---|---|
| `auto` | the default: `balanced`, then `best` when a problem resists |
| `fast` | small jobs at the lowest price; often slower than `balanced` |
| `balanced` | everyday work |
| `best` | hard problems |

More in [docs/models.md](docs/models.md).

## Safety

- Commands run in a sandbox: they can write only to the project, temporary folders and package caches, and have no internet unless a second model approves it.
- Pushing, publishing, deploying and similar steps ask you, unless you wrote a rule that allows that command. Commands such as `sudo` or deleting your home folder never run.
- `.env` files and private keys are never opened, and known secrets are removed from everything sent to a model.
- Your own rules can allow, ask or block commands and protect files. They cannot switch off the fixed rules.
- A downloaded project cannot start programs, add hooks or skills, or plant a `.brain` until you agree.
- `touchdown undo` and `/rewind` restore files without touching your git history, and never overwrites your own later edits.
- A session stops at $5 unless you change the limit.

No agent is perfectly safe. [docs/security.md](docs/security.md) says what this does not protect against.

## Privacy

Touchdown has no tracking and no server of its own. Your `.brain`, conversations and keys stay on your computer. What the agent reads is sent to the model provider you choose, under that provider's terms. Web searches go to the search service you add; without one there are none.

## Extend it

- **Skills** are folders with a `SKILL.md`. Existing ones in `.claude/skills` and `.agents/skills` work too.
- **Tool servers (MCP)**, on your computer or at a web address, in the usual `.mcp.json` format.
- **Hooks** run your own programs before and after tools, and when a task starts or ends.
- **Web**: the agent can read pages, and search with a key for Brave, Tavily or Exa, or your own SearXNG.
- **Editors** that speak the [Agent Client Protocol](https://agentclientprotocol.com) can use Touchdown as their agent.
- **Plugins** are small programs in any language that declare what they may do. The sandbox enforces it.
- **`AGENTS.md`** or `CLAUDE.md` in a project tells the agent how you work.

See [docs/extending.md](docs/extending.md) and the [examples](examples).

## How it works

```mermaid
flowchart LR
    You -->|goal| Agent
    Brain[".brain: map and notes"] --> Agent
    Agent <--> Model
    Agent --> Safety{Safety rules}
    Safety -->|allowed| Tools["Edit, run, search (sandbox)"]
    Tools --> Agent
    Agent -->|after a change| Check["Your tests"]
    Check -->|fail| Agent
    Check -->|pass| Done
```

Five small crates, each with one job: `models` talks to providers, `brain` maps the code, `core` has the loop, the tools and the safety rules, `tui` draws the app, and `cli` has the commands. [docs/architecture.md](docs/architecture.md) explains how they fit together.

## Documentation

| | |
|---|---|
| [Guide](docs/guide.md) | checks, going back, scripts, editors, rules, `.brain`, settings |
| [Models and providers](docs/models.md) | keys, ChatGPT, prices, your own servers, media |
| [Extending](docs/extending.md) | skills, tool servers, hooks, plugins |
| [Security](docs/security.md) | what protects you and what does not |
| [Benchmark](docs/benchmark.md) | method, results, limits |
| [Architecture](docs/architecture.md) | for people who want to change the code |
| [Roadmap](docs/roadmap.md) | what is missing |
| [Changelog](CHANGELOG.md) | what changed |

## Contributing

Bug reports, benchmark results and pull requests are welcome. Tests use a fake model server, so they need no key and cost nothing. Start with [CONTRIBUTING.md](CONTRIBUTING.md). Please report security problems [privately](SECURITY.md).

## License

[Apache License 2.0](LICENSE). Product names in the benchmarks belong to their owners, who have no connection with this project.
