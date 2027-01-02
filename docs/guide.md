# Guide

## Keys

| Key | What it does |
|---|---|
| `Enter` | send. You can also write while it works; it reads your message at the next step, and is told to answer it before it goes on |
| `Alt+Enter`, or `\` then `Enter` | new line |
| `↑` `↓`, then `Enter` | choose one of the suggestions |
| `←` `→` | switch between agents |
| `↑` | bring back what you sent before, also in earlier conversations of this project |
| `Ctrl+R` | search in what you sent before |
| `!command` | run a command yourself, for example `!git status`, see [below](#run-a-command-yourself) |
| `?` in the empty box | show the keys. Go on typing if your message begins with it |
| `Esc` | stop, or empty the box. An app or server that stays open for you goes on; `/stop` ends it |
| `F5` | go on after a stop or an error, for example when you pressed `Esc` by accident |
| `Esc` `Esc` | go back to an earlier message |
| `Shift+Tab` | change the mode |
| `Ctrl+P` | hide or show the panel with tests and changed files |
| `Ctrl+G` | write the message in your editor, see [below](#write-in-your-editor) |
| `Ctrl+_`, in many terminals also `Ctrl+-` | undo in the box, also after an accidental `Esc`. `Alt+_` brings it back |
| `Ctrl+U`, `Ctrl+K`, `Ctrl+W`, `Alt+D` | cut the line to the left or to the right, the word before or the word ahead. `Ctrl+Y` puts back what was cut last |
| `Ctrl+L` | draw the screen again |
| `Ctrl+Z` | go back to the shell; `fg` returns |
| `@file` | add a file or picture |
| `Ctrl+V` | add a picture from the clipboard, such as a screenshot. Paste text as usual |
| `/` | list the commands, such as `/model`, `/login`, `/diff`, `/undo`, `/copy` for the last answer, `/skills`, `/apps` and `/help` |
| Mouse wheel, `Page Up`, `Page Down` | scroll |
| Drag with the mouse | copy text |
| `Ctrl+D` | leave, when nothing is typed |

There are three modes. In *Auto*, the default, it works alone and a second model checks risky steps. In *Ask* it shows you every change and command first. In *Plan* it only reads and plans.

On a Mac, `Alt` works only if the terminal uses the Option key for it. In Terminal the setting is called *Use Option as Meta key*.

### Run a command yourself

Type `!` in the empty box and then a command, such as `!git status`. It runs in the project's folder with your shell, as in your own terminal: without the sandbox, without a question and with your keys. The output stays in the conversation, so your next message can refer to it. No model is asked until you send one, and known secrets are hidden from it. `Esc` stops the command.

- Only a `!` that you type starts a command. A pasted text that begins with `!` is a message.
- `/undo` does not take back what such a command changed.
- Nothing can answer a command that asks a question, such as for a password, and programs that fill the screen do not work here. Use `Ctrl+Z` or another window for those.
- Every command starts in the project's folder again, and aliases are not known.
- A program that a command leaves running, as in `!npm start &`, ends with the command, and the output says so. Ask the agent to start it instead, see [Apps and servers that stay open](#apps-and-servers-that-stay-open).
- To begin a message with `!`, type a space first.

### Write in your editor

`Ctrl+G` opens what is in the box in the editor from `$VISUAL` or `$EDITOR`. When you save and close it, the text is back in the box and waits for `Enter`. If the editor fails, the box stays as it was. An editor with a window of its own must be told to wait: `export VISUAL="code --wait"`.

### Leave for a moment

After `Ctrl+Z` Touchdown stands still, and no model is asked. A command that already runs goes on. `fg` brings everything back. If you stay away for long, a request to the model or a command may have run out of time meanwhile.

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
| `touchdown ref` | run this project's tests and give a verdict, whoever wrote the code |
| `touchdown image`, `video`, `speak`, `music`, `transcribe` | make media |
| `touchdown skills`, `plugin`, `mcp` | extend it. Skills in `~/.agents/skills`, which other agents share, [work as your own](extending.md#skills) |
| `touchdown stats` | time, cost and checks of your past requests here, and the cost by model if you used more than one |
| `touchdown doctor` | check that everything is ready |

`touchdown help` lists everything.

## The window

Touchdown fills the terminal window and lays everything out again when you change its size. Scroll with the mouse wheel or `Page Up` and `Page Down`; drag to copy text. When you leave, your terminal looks as it did before. After a conversation, one line stays: what it cost, if the price is known, and that `touchdown resume` continues it.

If the program is killed or the power goes in the middle of the work, the next start offers to take back what the agent had changed. Files that you edited since then are never overwritten: if some of the changes may be yours, it only shows them.

Before the first message, and after a task, it offers a few next steps that fit the project. Choose one with the arrows and `Enter`, or ignore them and type.

Once there is something to show, a panel at the right lists the tests that had to be fixed and the files that changed. The ball reaches the goal line only when the project's check passes. Click a file, or type `/diff name`, to see its whole change. `Ctrl+P` hides the panel; it then becomes one line above the text box, as it does in small windows.

### When you look elsewhere

Touchdown calls you when the work is done or when it needs your answer, but only if you are probably not looking, and only once until you come back.

- **iTerm2, Ghostty, kitty, WezTerm, Warp, foot and Konsole** show a notification of the system. VS Code shows one in its own window. The terminal's and the system's own notification settings still decide.
- **Every other terminal** gets the bell, as do `screen` and Zellij before 0.46.1. A newer Zellij makes its own mark and message, see [below](#status-in-the-tab).
- **tmux** needs `set -g allow-passthrough on` for notifications, and rings the bell without it. With `set -g focus-events on` Touchdown also knows when you look at another pane.

If the terminal reports that its window is not in front, you are called at once. If it is in front, only after three minutes without a key. If the terminal says nothing about that, you are called when the work took more than 30 seconds, or 5 seconds for a question.

The message holds the name of the project's folder and a few fixed words, never code or what the model wrote. `notify = false` in `config.toml` turns it all off, also the bell and the status below.

### Status in the tab

Some terminals show in the tab or in a list of sessions what a program is doing. Touchdown tells them with the open code [OSC 7501](https://www.superlogical.com/rex/docs/build/program-status), for example iTerm2 from 3.7.5, kitty from 0.50, Zellij from 0.46.1 and cmux from 0.65.1. Others ignore it.

| State | When |
|---|---|
| idle | it waits for your next goal, or you stopped the work |
| working | it works |
| blocked | it needs your answer, or a model provider |
| done | the check passes, it builds, or there was nothing to check; a few words say which |
| error | the check still fails, or an error or a limit ended the work |

Only these states and a few fixed words are sent, never your task, a command, a file name or what the model wrote. Closing the app takes the status away. Only a failed start stays, so that you see it. `touchdown run`, `touchdown acp` and anything that writes to a file or a pipe never send it.

This is a state, not a message, so by default you still get one notification. In iTerm2 you can also turn on notifications for a state; then turn off one of the two. `notify = false` turns off both here, because some terminals make a message of their own from the state.

tmux from 3.9 reads the state too. Older versions drop it. `screen`, the plain Linux console and very old GNOME terminals get nothing.

### Sending something again

`↑` in the text box brings back your messages, one after the other, also those of earlier conversations in this project. `Ctrl+R` lists them with the newest first: type a word to filter, choose with the arrows or `Ctrl+R` again, and press `Enter`. The message then waits in the text box, so you can change it before you send it.

This reads the last 500 different messages from `.brain/sessions/`. Nothing extra is saved. Secrets that Touchdown recognises stay hidden there, so you may have to type them again.

### Screenshots

Copy a screenshot and press `Ctrl+V` in the text box, also on a Mac. The box then shows a name such as `@screenshot-3f0c9a51b27e`, which stands for the picture. Write your message around it and send it. On a Mac you can also copy a picture file in the Finder.

- **Linux** needs `wl-clipboard` on Wayland or `xclip` on X11.
- **Over SSH** Touchdown cannot reach the clipboard of your computer. Copy the picture to that machine and add it with `@file`.
- **Some terminals** use `Ctrl+V` to paste text, and Touchdown then never sees the key. Give text pasting another key there, or use `@file`.
- **The model** has to be able to see pictures. If it cannot, Touchdown tells you. When you switch to such a model later, earlier pictures stay in the conversation but are not sent to it.

Touchdown reads the clipboard only when you press the key. It makes no file for the picture. The last 20 pictures stay in memory until you leave; one that you send is also saved with the conversation in `.brain/sessions/`, as with `@file`. A very large picture is made smaller first.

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
| `F5` or `/continue` | go on with this agent after a stop or an error, for example when you pressed `Esc` by accident |

An agent that goes on keeps its conversation and its changes. It never does so by itself. You have time while other agents still work. When no other one works, Touchdown waits 10 seconds for you and shows how many are left. Then it combines what is ready and keeps the rest on a branch, and the agent cannot go on any more: tell the main agent what is still missing. If you leave Touchdown then, it names these branches. `touchdown run`, editors and `touchdown parallel` do not wait, because nobody can press a key there.

When all are done, the work is combined and your tests run on the result. Then it appears in your folder as normal changes that are not committed yet, and `/undo` takes them all back. If the combined work fails its tests, or no longer fits because you changed the same lines, your folder stays as it is and the work is kept on a branch. Tests that failed before the agents started do not count against their work. If the project as it was could not be tested, nobody knows that, so the work goes on a branch and Touchdown says why.

This needs a git project. Several agents help most with a job that has large, separate parts. For a small one, a single agent is often just as quick.

From the command line, `touchdown parallel "add tests for login" "translate the settings page"` does the same and commits the result. There, commit your own changes first.

Agents follow the mode, also while it changes. In *Ask* each of them asks you before it changes something, and so does the one that combines the work. If you switch to *Ask* while they work, you are also asked before the combined work goes into your project. In *Plan* no agents start. If you switch to *Plan* while they work, what they already did is kept on a branch. `touchdown parallel` takes the mode from `--mode` or from `config.toml`: with `plan`, and with `ask` when nobody is at the terminal, it says so and starts nothing.

## Apps and servers that stay open

Ask for it, for example "open the app, I want to try it" or "start the dev server". The agent starts it so that it stays open while you talk about something else. The last line of the window says that it runs. It ends when you close it, when you type `/stop`, when the agent stops it, and always when you leave Touchdown. `/stop` ends all of them, `/stop 2` only the second. At most four can be open at once.

If it ends by itself, you see that at once, and the agent hears of it with your next message and can read what it printed.

It starts in the sandbox, like any command. There, a desktop app cannot save its settings in your home folder, and some do not start at all. Then the agent can ask you to run it outside the sandbox. You are asked every time.

Everything else that a command leaves in the background is stopped when the command ends, and the agent is told so. `touchdown run`, editors, helpers and `touchdown ref` never leave anything open.

## Going back

Press `Esc` twice, or type `/rewind`, and choose an earlier message. You can take back the chat, the files, or both, and your message returns to the input line to change it. Files that you edited yourself since then are left alone.

Type to filter the list. A number matches from its first digit. For example, `52` finds `Step 520:`, while `20` skips it and finds `Step 20:`.

`/context` shows what fills the model's memory. When a conversation gets long, the older part is summed up and the newest messages stay word for word; `/compact` does this at once.

`F5` or `/continue` goes on after a stop, an error or a provider's limit, without a new message. What was already done stays. If your terminal or keyboard uses `F5` for something else, choose *Go on* below the text with `↓` and `Enter`. You can switch with `/model` first. Touchdown never goes on by itself. In the tab of an agent, both [go on with that agent only](#agents).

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

`outcome` is `passed` (the check passed), `builds` (it builds, and there are no tests), `finished` (there was no check, it ran out of time, or a changed project could not be tested), `failing`, `stopped` or `error`. `cost_usd` is `null` when prices are unknown.

If whoever reads the output goes away, as in `touchdown run "..." | head`, the work stops as with `Ctrl+C`, and `touchdown undo` takes back what was done. To let it work to its end, write the output to a file.

## Editors

`touchdown acp` speaks the [Agent Client Protocol](https://agentclientprotocol.com), so editors that support it can show Touchdown in their agent panel. Run `touchdown login` in a terminal first. In Zed, add to the settings:

```json
{ "agent_servers": { "Touchdown": { "type": "custom", "command": "touchdown", "args": ["acp"] } } }
```

## The check

After the agent edits code, Touchdown runs your project's check command and sends any failure back to the model. It finds the command by itself for Rust, Go, Node, Python, Swift, Elixir, Java, .NET, Ruby, Crystal, Elm, Clojure with Leiningen, Dart, Flutter, PHP, Deno, CMake with a configured `build` folder, Haskell, Gleam, Solidity with Foundry, Zig, Scala with sbt, Perl, Nim, OCaml, Lua with busted, Fortran with fpm, shell scripts with Bats, `just test`, `task test` and `make test`. If there are no tests, it runs the build or type check where it knows one, and says only that it builds. For Ruby, Crystal, PHP and others without tests, nothing is checked until you set a command:

```sh
touchdown check "npm test && npm run lint"
```

For one run: `--check "pytest tests/api"`, or `--check ""` for none. The check runs without internet.

In a Cargo workspace it tests every package. If `Cargo.toml` names `default-members`, it tests only those, as cargo does, and the ref says so. For all of them: `touchdown check "cargo test --workspace"`.

A Nim package (a `.nimble` file at the top) is checked with `nimble test` when it has a `task test,` in its `.nimble` file, or a file such as `tests/tcart.nim` directly in `tests`.

It runs when the agent thinks it is done, not after every edit. While it works, the agent runs only the tests it needs. If the agent changes tests that existed before, you are told which.

**Several projects in one repository.** When the top folder is no project itself and holds at least two, such as `backend` and `frontend`, the check of the repository runs as always. In most of these repositories that is pytest from the top, or nothing. After it, each project that the agent changed runs its own check in its own folder. If that fails, the agent has to repair it, and all checks together share the attempts of one request. A project whose tests already failed before the change ends as failing too, as it does in a repository of its own.

At the end you read which projects were tested, which were not, and which changed files belong to none. If a changed project has no check or its tests cannot start, the work ends as "finished", not as "passed". The same holds when the repository has no check from the top and any project was not tested.

Its limits:

- Touchdown has to recognise at least two projects, by files such as `package.json` or `pyproject.toml`. A folder with Python files and nothing else is not one, so in some repositories with only Python everything stays as it was.
- A project that was not changed does not run, also when it uses one that was.
- When pytest runs from the top and only the tests in the folder of a Python project fail, you read "Not sure" and the agent is not sent back, because some tests only work from the top.
- If only a script or another command changed files that git ignores, Touchdown does not know which project they belong to.
- After a failure, only edits and commands that clearly write files, such as `mv`, start the check again. A repair by a script does not.
- It looks at 20,000 folders at most, and tells you when there are more. It needs git.
- After `touchdown parallel` only the check of the repository runs.

A check that you set replaces all of this. Without a sandbox you are asked once for each of these commands, and again when a command changes. `touchdown trust` shows them all and allows them at once.

**The closest tests first.** When the whole check took longer than 20 seconds last time, Touchdown first runs the tests closest to the changes, with pytest, `go test` and in Cargo workspaces. If they fail, the model hears of it sooner. If they pass, or fail again in the same way, everything still runs, so the whole check always decides.

**Problems right after an edit.** Off by default. With `edit_check = "auto"` in `config.toml`, a quick command such as `cargo check` runs after edits, and the model sees new problems at once. You can also write your own command there.

### Second look

Off by default, because it costs more and we are still measuring whether it helps. With `second_look = true` in `config.toml`, a fresh conversation gets your request and the change after the check has passed. It does not see what the first model thought. It writes two to five small tests in a copy of your project and runs them on the new code and on the old.

Every test has to name its reason: words from your request, or that the behaviour worked before. Touchdown checks that the reason is true, and ignores a failing test without one. Only a test that fails for a true reason can send the work back, at most twice. If a repair breaks your own check, it is taken back, unless you, a command or another agent changed files in the meantime. Then everything stays, and the work counts as failing. The new tests never end up in your project. This needs git and a sandbox.

**Slow tests.** The check may take 15 minutes. Change that with `check_minutes` in `config.toml`, or set a smaller check. A check that runs out of time counts as not tested. It does not count as failed.

**Flaky tests.** When a test fails, Touchdown runs it again before it tells the model:

- If it fails again, the failure is real and goes to the model.
- If it passes, the whole check runs once more. If that passes too, Touchdown names the test as flaky and the work counts as passed.

With pytest, `cargo test` and `go test`, the first repeat runs only the tests that failed. With other test tools the whole check is repeated, but only if it takes less than 20 seconds. This needs a test tool whose failures Touchdown can read by name, which also includes unittest, Jest, Vitest, Mocha, AVA, Node's own, Maven, Gradle, minitest, test-unit, XCTest, Swift Testing, xUnit, ExUnit, RSpec, PHPUnit, CTest, Perl's `prove`, Bun's own and Crystal's own.

**Tests that failed before.** If your tests were run on the same files before the agent changed anything, the model is told which ones already failed, so that it leaves them alone.

After each edit the model is also told which tests use the changed file, so it can run those first.

## The ref

Your coding agent says done. The ref checks the replay.

```sh
touchdown ref                     # run the tests and give a verdict
touchdown ref --since a1b2c3d     # compare with this commit
touchdown ref --last 20           # a verdict for each of the last 20 commits
touchdown ref --json              # for scripts
```

It works with any coding agent, and needs no model, key or account. It runs the check of your project (see above) in the sandbox, without internet, with the same time limit and the same second try for tests that fail. When tests fail, it runs them again on an earlier commit, in a temporary copy that it removes afterwards. Your files, branches, stash and git index stay as they are.

| Verdict | What it means | Exit code |
|---|---|---|
| `TOUCHDOWN` | All tests pass. That means your tests pass, not that the work is right | 0 |
| `NO GOOD` | Something broke since the earlier commit: tests fail that did not fail there. It names them if your test tool does. Without an earlier commit, every test that fails is `NO GOOD` | 2 |
| `FAILED BEFORE TOO` | Every test that fails also failed at the earlier commit, so do not blame the changes since then | 3 |
| `NO CALL` | The tests cannot tell. It says why: there are none, a program or a package is missing, time ran out, they need the internet or a service, they are flaky, or tests failed at the earlier commit too and old and new failures cannot be told apart. It names the tests that fail | 4 |

Exit code 1 is an error, such as a wrong option, and 130 means that you stopped it.

**Skipped and changed tests.** Next to every verdict it lists the test files that were changed or deleted since the earlier commit, and how many tests were skipped, if your test tool says so. If fewer tests ran than at that commit, or more were skipped, it says that too: "1 test ran here. At 6588458, 2 tests ran." After a failure these numbers are known anyway. When all tests pass, finding them out takes one more run of your tests, and one more if the numbers differ. So it does that only when something changed that can leave tests out: lines gone from a test file, a word such as `skip` added, or test settings such as `conftest.py` or `package.json`. This never changes the verdict or the exit code; with `--json`, look at `notes`, `ran_before` and `tests_changed`.

**What it compares with.** While there are changes that are not committed, your last commit. A file that git does not know and that is older than that commit is no change. When everything is committed, as many agents do, the commit where your work left the main branch (`origin/HEAD`, `main` or `master`), or else the commit before the last one. When something was compared, the verdict names the commit. If an agent commits its work and other files are still open, name the commit before the work with `--since`.

**When it does not compare.** First it runs the tests on a clean copy of your files as they are. If other tests fail there and a run takes less than 20 seconds, it tries both places again. What a copy lacks is missing every time. So it goes on only if each test that failed in one place then passes in that same place, which means that it is flaky, and if another test fails every time in both. Before a `NO GOOD` it then tests six more times instead of three. Otherwise the copy proves nothing, and the verdict is `NO CALL`. The same goes for projects with a git submodule that changed, git filters such as large file storage, or a partial checkout. It says that tests failed before only if nothing else can explain it, so not when the packages of the project changed or when git ignores files that the tests may need. It names such a file. That includes a report such as `coverage.xml` that the run writes itself, because a test could read it. If the copy cannot run the tests because it lacks small files of code that git ignores, such as a `_version.py`, both copies get them. A test that passes at the commit with these files and fails now is `NO GOOD`. The ref then adds that a generated file may have to be generated again. A test that fails in both copies never counts as failed before in such a project, because such a file can be broken itself, or lead to your own folder, which is closed to the copies. Alone that is `NO CALL`, and next to a real break a note names these tests. Files that we recognise as secret by their name or content are not taken along. `node_modules`, `.venv` and git submodules are copied along. A project that is installed in its own `.venv`, as `pip install -e .` does, leads to the copy there, and in the sandbox the tests in a copy cannot read your working files. There is one exception to know: `coverage/`, `.coverage` and `.nyc_output` are taken for leftovers. If your own tests read something from there, a test that the change broke can be called `FAILED BEFORE TOO`.

**A step before the tests.** If `npm test` first runs a build or a hook, and that fails here and at the commit, no test runs. That is `NO CALL`. If the ref knows the test tool, it names the command that runs the tests alone. That command does not build your code, so build it yourself before each run, or the tests see the old build.

**Missing packages.** If Cargo, npm, pnpm, Yarn, Bun, uv, pip, Go or the shards tool of Crystal wants to download a package before the first test, it cannot: there is no internet in the sandbox. That is `NO CALL`, after one run, and the ref says what to do, for example to run `cargo fetch` once yourself. A wrong name in `Cargo.toml` looks the same from there. So if a file that names your packages changed since the commit, the ref says that this can be the reason too. It names the first package that the tool asked for, which need not be the wrong one. Yarn does not name any. Of pnpm, the ref only knows the message of version 10 for a package that it cannot look up. If pnpm has a lockfile and the download itself fails, that can still be `NO GOOD`. If something was built or tested before, or if anything else follows that message, the failure counts as any other. There is one exception: a check of plain parts joined with `&&`, such as `npm test && cargo test`. The ref then runs it once more to see where it stops. If every part before that one ended well and no failure was printed, it is `NO CALL`, and the ref says that the first part passes.

**A new package.** An agent can write a package into `package.json` or `requirements.txt`, but it cannot always install it. When Vitest, Jest or pytest only miss a package that your project lists and that is not installed, it is `NO CALL`, with the command that installs it. If a test ran and failed, if there is any other error, or if your project does not list the package, the failure counts as any other.

**Coverage.** A check can also fail because a limit for coverage is missed. The ref knows the messages of Jest, Vitest, nyc, c8 and pytest-cov. If a limit is missed now and was not missed at the commit, that is `NO GOOD`, also next to tests that failed before. If the run at the commit does not show its coverage, it is `NO CALL`. Vitest checks no limits while a test fails, unless `reportOnFailure` is on, so then nothing can be said about them.

**Failures outside of the tests.** Vitest can fail because of an unhandled error, and Jest because of an obsolete snapshot, although every test passes. If one of these is new since the commit, that is `NO GOOD`, also next to tests that failed before. If an error comes only in some runs, or another one was there before, it is `NO CALL`.

**The sandbox can stop a test.** A new test that writes a `.env` file, for example, fails here although it may be right. If the output of a new failure says that something was not allowed, a note says so, also in `notes` with `--json`. It is only a hint, and the verdict stays `NO GOOD`, because a test that the change broke can say the same.

**One failure can hide another.** Many checks stop at the first failure. So after a failure the ref asks cargo, Gradle and Maven to go on to the end. If the check has several steps with tests, such as `node a.test.js && node b.test.js`, also in `package.json` or a Makefile, it cannot see behind the step that failed. Then an old failure gives `NO CALL`, not `FAILED BEFORE TOO`. There is one exception: when the check is `npm test` or `npm run <name>` and the script is a plain chain like `eslint . && jest`, the ref runs each step in its copies, also after one that fails, and compares them one by one. That happens only in the sandbox. It is also `NO CALL` when the test tool counts more failures than it names.

**Flaky tests.** A test that fails by chance can fail with your changes and pass at the earlier commit. So before it says `NO GOOD`, the ref tests your files and that commit again, in new copies: three more times each, twice if your tests take longer than 20 seconds, and once if they take longer than two minutes. With pytest, cargo and Go, slow tests are repeated alone where that shows the same. If the same code gives another answer, that test is not blamed: the verdict is `NO CALL` if nothing else broke, and otherwise a note names it. If a test failed and then passed with your changes and never failed at the commit, it says that the changes may have made it flaky. Look at such a test. Chance is less likely then, but never ruled out. Code that cannot be built is not tried again.

**Good to know.** After a failure it runs your tests at least two more times, and more often before a `NO GOOD`, so slow tests take a while. Your tests run in your project folder, so what they write stays there; the ref tells you when git sees such files. Without a sandbox, it asks before it runs anything, like the check.

With `--json` the last line is the result:

```json
{"type":"result","verdict":"no_good","reason":"…","check":"npm test","passed":12,"failed":["login › sends mail"],"failed_before":[],"passed_before":true,"output":[],"commit":"a1b2c3d Add login","commits_ago":0,"skipped":0,"ran_before":13,"skipped_before":0,"notes":[],"tests_changed":[],"tests_deleted":[],"written":[],"sandbox":true,"seconds":4.2,"error":null}
```

`verdict` is `touchdown`, `no_good`, `failed_before`, `no_call`, `stopped` or `error`. `passed_before` is `null` when nobody knows. `output` has a few lines when no test could be named.

### The record of the last commits

`touchdown ref --last 20` goes over the last 20 commits of the current branch, at most 200, and tests each one:

```text
  shop, the last 6 commits
  T T x = T -
  3 touchdowns, 1 no good (1 repaired), 1 failed before too, 1 no call. Longest streak: 2

  T 4f0c2aa  TOUCHDOWN          Add a basket
  T 9b1d7e0  TOUCHDOWN          Show the total
  x 27c5e13  NO GOOD            Faster discounts
      ✗ test_discount (test_shop.Prices)
      all tests pass again in e80b6f4, 2 commits later
  = 61aa9d2  FAILED BEFORE TOO  Better words
  T e80b6f4  TOUCHDOWN          Round only once
  - c3920bd  NO CALL            Newer packages
```

Below that it says why there was no call. The oldest commit comes first.

**What is compared.** Each commit with the one before it. A merge counts as one commit, compared with the state of the branch before the merge. The commits that it brought in are not listed. Your open changes count for nothing: every commit is tested in a clean copy, also the last one, and your files, branches, stash and index stay as they are.

**When it says `NO GOOD`.** A test failed that this commit did not touch and that passed one commit earlier, and both happened at least three times. If the same test turns out to be flaky at another of these commits, no commit is blamed for it. Or the code cannot be read or built any more. Below it stands the first later commit where all tests pass again, if these tests are still there and not skipped.

**When it says `NO CALL`.** The packages on your computer are those of today. A commit that asks for other packages, or for a newer Node or Python than yours, is not judged, and neither is one whose packages would have to be downloaded. The same goes for a failure in a commit that changed packages, for a new or changed test that fails, for a failure that another one may have hidden before, for flaky tests, for tests that need the internet or a file that git ignores, for a commit with another test command, and for a commit whose tests take too long. After two that take too long, it does not try the older ones. With `--check` the same command runs everywhere.

**It takes a while.** Every commit runs your tests once, and what looks like a break six times or more in all, so that chance blames nobody. It says how much time is left. Commits with the same files are tested once.

**No names.** The record says what happened to the code, and not who did it. It leaves out authors, also from the line that GitHub writes for a merge. The rest of a message is shown as it was written, so read it before you share it.

The exit code is 2 if a commit is `NO GOOD`, otherwise 3 if one is `FAILED BEFORE TOO`, 0 if one is `TOUCHDOWN`, and 4 if there was no call at all. With `--json`, the last line has `verdict` for that, `commits` from old to new, and the sums:

```json
{"type":"result","verdict":"no_good","reason":null,"check":"npm test","commits":[{"commit":"27c5e13","subject":"Faster discounts","merge":false,"verdict":"no_good","reason":"1 test fails that passed at 9b1d7e0.","passed":11,"failed":["discount"],"repaired_by":"e80b6f4","repaired_after":2}],"touchdowns":3,"no_good":1,"failed_before":1,"no_call":1,"repaired":1,"longest_streak":2,"shallow":false,"notes":[],"sandbox":true,"seconds":31.5,"error":null}
```

`reason` at the top says why nothing could be tested, for example because there are no tests.

### In other coding agents

A skill tells Claude Code, Codex, Cursor, OpenCode and Gemini CLI to run the ref before they say that work is done. For Claude Code there is also a plugin that runs it every time. [Copy the line for your agent](ref-in-your-agent.md).

### In a pull request

A GitHub Action runs the ref on each pull request and writes the verdict into the summary of the job. [Three example pull requests](https://github.com/deepvariance/ref-example/pulls) show what it says. If your main branch is always green, it adds little: its use is to say whether the pull request broke the tests or they failed before.

```yaml
name: Ref
on: pull_request
permissions:
  contents: read
jobs:
  ref:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
        with: { fetch-depth: 2, persist-credentials: false }
      - run: npm ci                          # what your tests need
      - uses: deepvariance/touchdown@v0.16.1
        with:
          check: npm test                    # may be left out
```

It compares with the base of the pull request. `fetch-depth: 2` brings that commit along. Without it the action fetches what is missing, which works only while the checkout keeps its credentials or the repository is public. If you check out the branch itself instead of GitHub's merge, use `fetch-depth: 0`.

| Input | What it does |
|---|---|
| `check` | The command that runs your tests. Without it, Touchdown finds it |
| `fail-on` | The verdicts that make the check red. The default is `no-good, failed-before`; add `no-call` to be strict, or leave only `no-good` |

`NO CALL` is a warning by default. A runner where the tests cannot run at all, such as one without a sandbox, is always red. The output `verdict` is `touchdown`, `no_good`, `failed_before`, `no_call` or `error`.

**The tests of the pull request run there**, as in any CI, and so does what you install before. Use `on: pull_request` and give the job no secrets. Never use `pull_request_target`: it runs next to your secrets and a token that can write, so the action refuses it. The tests run in the sandbox, without internet. The action asks for no key, calls no model and does not comment on the pull request.

The version of the action is also the version of Touchdown that it downloads, and it checks the checksum of the download. A tag can be moved; for a fixed version, write the full commit in place of the version. It works on Linux and macOS runners. On GitHub's own Linux runners it installs `bubblewrap` and allows it to make a sandbox; on your own runners, install it yourself, and `jq` as well.

## `.brain`

Touchdown creates `.brain/` in your project. Git ignores it.

| File | What it is |
|---|---|
| `notes.md` | Decisions, habits and lessons. Plain text: edit or delete anything |
| `map.json`, `words.bin` | Where things are defined and used. Rebuilt from your code when it changes |
| `sessions/` | Your conversations |
| `check` | The check command, if you set one |
| `rules.toml` | Your rules for this project, if you write any |

In shell scripts (`.sh`, `.bash`, `.zsh`), the code map finds functions written as `deploy()`, `function deploy()` or `function deploy {`. The opening brace can also be on the next line.

In Clojure files (`.clj`, `.cljs`, `.cljc`), the code map finds `ns`, `def`, `defonce`, `defn`, `defn-`, `defmacro`, `defmulti`, `defrecord`, `deftype` and `defprotocol` only when the opening parenthesis is in the first column. A `defmethod` adds to an existing multimethod, so it does not add another entry.

In Haskell files (`.hs`), the code map finds `data`, `newtype`, `type` and `class` declarations. It finds functions by their type signatures at the start of a line, such as `total :: Cart -> Total`.

In Markdown files (`.md`, `.mdx`), the code map skips headings inside code blocks fenced with backticks or tildes. A shell comment inside a block does not show up as a heading.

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
notify = false         # no notification, no bell and no status in the tab

[presets]
balanced = "deepseek/deepseek-v4.1-flash-1214"
```
