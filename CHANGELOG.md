# Changelog

The format follows [Keep a Changelog](https://keepachangelog.com), and versions follow [Semantic Versioning](https://semver.org).

## Unreleased

## 0.4.2 - 2026-12-26

- Signing in from an editor works. Editors start `touchdown acp login`, and that waited forever

## 0.4.1 - 2026-12-26

- The first start opens the app itself, not a bare list of providers. You can look around, and type your goal before anything is connected: it starts by itself once a model is there
- Ollama and LM Studio are shown as running when they are, and a key that is already in your shell is used without pasting it again

## 0.4.0 - 2026-12-25

Safety. Please update: some of these holes are in every earlier version.

- A script could delete the project's git history from inside the sandbox. `.git` is now read-only, except for commands that run nothing but git. Its settings and hooks stay read-only even for those; Touchdown asks you when one has to change
- A script could reach Docker from inside the sandbox, and through it the whole computer. That door is closed, on Linux also the one to your desktop session
- Without a sandbox, the project's check ran without a question and with your secret environment variables. You are now asked once for each project, and no ordinary command gets those variables
- "Don't ask again" covered every command that starts with the same two words. It now covers exactly the one you saw
- The fixed rules did not look into `"$(...)"`
- `AGENTS.md` and `CLAUDE.md` count only after you accept the project, and again when they change. In scripts, run `touchdown trust` once
- A tool server that calls its own tool "read only" no longer skips the review
- Saving a note needs your yes after the agent has read web pages or used tool servers
- More kinds of keys are recognised and hidden: npm, GitLab, Hugging Face, Stripe, PyPI and SendGrid
- On Linux, `.env` files in parts of the project are hidden too, not only the one at the top
- Searching for `=>` or `->` no longer counts as changing a file

Longer work.

- When a provider is down or busy, Touchdown keeps trying for up to five minutes and shows that it waits
- `/continue` goes on after a stop, an error or a provider's limit, without a new message. When the provider says when the limit ends, you see it
- A summary of a long conversation now keeps the hard facts: which files changed and how the last check ended
- More providers' ways of saying "this is too long" are understood, so a long conversation is shortened instead of ending in an error
- `touchdown stats` shows time, cost and checks of past requests. The numbers stay in `.brain` on your computer, without the text of your requests
- Sign in to tool servers in the browser: `touchdown mcp login <name>`

Faster and cheaper.

- A failed edit shows the model the closest text with its line numbers, so it need not read the file again
- A file that did not change is not sent twice
- `cargo test` counts as the check when the check is `cargo test -q`, so it does not run again
- When the check is slow, the closest tests run first. The whole check always has the last word, also when the closest tests fail
- `/effort` sets how long the model thinks. By default it thinks harder once the check has failed
- A model that stops in the middle of its thoughts is told to go on. Before, Touchdown could take the broken-off thoughts for the final answer
- At 90% of the spending limit the model is told to finish up, so that work is not cut off in the middle
- Two agents that would do the same work are noticed before they start
- When the agent goes in circles, Touchdown notices, tells the model to step back, and lets it think longer
- Better use of the cache at Anthropic, OpenAI and OpenRouter. `touchdown stats` says when a cache was lost, and why
- DeepSeek's own API refused requests after its model had been thinking. Fixed
- When a provider breaks off in the middle of an answer because it is overloaded, Touchdown tries again

More to trust.

- Projects without tests are at least built, where Touchdown knows how: Rust, Go, TypeScript, Java, Kotlin, .NET, CMake, and any project with a `build` script or target. Touchdown then says that it builds, not that it works
- When the model's indentation was off, an edit could put a line at the wrong level without a word. Now every line moves by the same step, or the edit is refused. An edit that fits two overlapping places is refused too
- When the test program is not installed, Touchdown says that the work is not tested. It no longer counts as a failure
- You are told when the agent changes tests that existed before
- Optional: a second look, where a fresh conversation writes tests for your request (`second_look = true`). Each test must rest on your words or on what worked before, or it is ignored
- Optional: the model sees new problems right after an edit (`edit_check = "auto"`)
- Finding functions and classes misses far fewer, in more languages, and knows about an edit at once. Notes carry a date
- The check is found by itself for .NET, Ruby, PHP and Deno too, and for CMake once there is a configured `build` folder
- Skills with `disable-model-invocation: true` run only when you call them
- A program that a command left running in the background is stopped
- Agents that work side by side could start from an old version of a file that was edited in the same second as the last git command. Fixed
- Projects that measure coverage with a recent `nyc` can run their tests in the sandbox
- [Five promises](docs/promises.md), each with a test, and a [guide for Windows with WSL](docs/windows.md)

## 0.3.1 - 2026-12-23

- Flaky tests are found before the model hears of them. A test that fails is run again, and if the whole check then passes, Touchdown names it as flaky and spends nothing on it
- `check_minutes` sets how long the check may take. Running out of time is no longer called a failure
- The model is told which tests already failed before its changes, when your tests were run on those files

## 0.3.0 - 2026-12-23

- Several agents in one window. Ask in plain words, or just name the separate parts of a job. Every agent gets a tab where you can watch, correct or stop it. The results are combined, tested together and placed in your folder, and one `/undo` takes them back
- `/parallel` takes a normal sentence. The tasks no longer have to be separated with `|`
- Add a skill by pasting a GitHub link or an `npx skills add` line in the chat, with `/skills add`, or with `touchdown skills add`. It can be used at once, without a restart
- Skills that you put in your folder by hand are found during the conversation too
- In lists that you filter by typing, names that match come first
- A shorter README. The keys and commands moved to the guide

## 0.2.0 - 2026-12-22

- A new look. The start screen asks for the goal and offers what makes sense in this folder: run the tests, fix the ones that fail, review open changes, go on with the last conversation, or build something new in an empty folder. Choose with the arrows and `Enter`, or just type
- A panel beside the conversation shows which tests still fail, with a ball on its way to the goal line, and every file that changed. Small windows show it as one line; `Ctrl+P` hides it
- "Touchdown" is said only when the project's own check really passed
- `/diff` shows everything that changed in the conversation, `/diff name` one file. A click on a file in the panel does the same
- Colours follow a light or dark terminal. `theme` in `config.toml` sets one

## 0.1.1 - 2026-12-22

- `/login` works inside the app: choose a provider or a search service, paste its key, and go on in the same conversation. The key is shown as dots and never becomes part of the chat
- Fixed: when a second model checked a risky command, a secret that you had typed in your own message was sent along. It is now hidden there too
- `touchdown doctor` explains why the sandbox may be missing on systems such as Ubuntu 24.04
- Benchmarks against ten other agents, and of memory per session
- Updated libraries

## 0.1.0 - 2026-12-22

First version.

- Agent loop that edits, runs the project's check and fixes failures, with a stronger model as backup
- `.brain`: a private map of the code, notes and conversations
- Providers: TensorFactory, OpenAI, Anthropic, Google, OpenRouter, DeepSeek, Groq, Mistral, xAI, Ollama, LM Studio and others by address
- Full-screen app that follows the window size, with scrolling, copying, a model list and steering while it works
- Images, video, speech, music and transcripts, with pictures shown in the terminal
- Sandbox, fixed safety rules, a second model for risky commands, spending limit and undo
- `/rewind`: back to an earlier message, with the chat, the files, or both
- Long conversations are shortened but keep their newest messages word for word
- `/btw` for questions on the side, `/context` to see what fills the model's memory
- `touchdown run --json` and `--session` for scripts, `touchdown acp` for editors
- Reading web pages, and searching with Brave, Tavily, Exa or SearXNG
- Sign-in with a ChatGPT plan
- Your own rules: allow, ask or block commands, and protect files
- The model is told which tests use the file it changed
- Skills, tool servers (MCP) on your computer or at a web address, hooks, plugins and parallel agents
- Installers for curl, npm, bun and Homebrew
