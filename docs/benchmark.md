# Benchmark

Measured on 22 December 2026 on an Apple silicon Mac with 12 cores and 24 GB of memory.

## Against other agents

Same tasks, same model (`deepseek/deepseek-v4.1-flash-1214`), same meter. 7 small Python tasks, 3 runs each, all agents in one session. The original tests were put back before judging.

| | Solved | Time per solved task | Median time | Cost per solved task | Model calls |
|---|---|---|---|---|---|
| Pi 1.11.0 | 21/21 | **12.9 s** | 12.9 s | **$0.0021** | 3.9 |
| **Touchdown** 0.1.0 | 21/21 | 13.6 s | **12.1 s** | $0.0024 | 3.8 |
| OpenCode 2.6.7 | 21/21 | 16.4 s | 14.6 s | $0.0087 | 5.2 |
| Goose 1.64.0 | 21/21 | 18.0 s | 17.4 s | $0.0059 | 6.0 |
| Cline 3.0.77 | 21/21 | 19.1 s | 18.5 s | $0.0057 | 5.5 |
| Claude Code 2.1.355 | 21/21 | 20.9 s | 20.6 s | $0.0138 | 5.1 |
| Aider 0.86.2 | 20/21 | 21.0 s | 18.9 s | $0.0028 | 5.3 |
| Open Interpreter 0.0.71 | 21/21 | 21.9 s | 20.4 s | $0.0157 | 6.5 |
| Kilo Code 7.10.0 | 21/21 | 22.5 s | 22.0 s | $0.0176 | 5.3 |
| Qwen Code 0.31.0 | 21/21 | 28.0 s | 27.5 s | $0.0147 | 7.1 |
| Crush 1.1.0 | 20/21 | 33.4 s | 16.8 s | $0.0341 | 9.3 |

- **Repeated runs.** 20 of the 231 runs were repeated right after the session, because the test setup had stopped them: 12 by our own money limit, 4 that finished after it was reached and may have been affected, 2 by an outage of the model server, and 2 by a setting for unknown models. Runs that failed for any other reason count.
- **Failures.** Aider left one task unsolved (`02-cross-file-units`). Crush got stuck once on the same task, with 82 calls, until the five-minute limit.
- **Single runs vary a lot.** The slowest: Pi 20 s, Touchdown 25 s, OpenCode 33 s, Claude Code 38 s. In a session earlier the same day, Touchdown averaged 15.6 s and once needed 56 s.
- **Settings.** Every agent had a fresh home folder and could edit files and run commands without asking. Aider does not look for tests by itself, so it was given the test command. Open Interpreter ran in its `native` mode, because its recommended one for this model refuses other addresses.
- **Left out.** Editors such as VS Code, because they cannot do a task from a script.
- OpenCode 2 is the npm package `@opencode/cli`. It ran with `--standalone --auto`, so that it starts without a background server and does not stop to ask.

**What this does not show**

- The tasks are small, few, and written by us. They cannot show who solves harder problems. Nearly every run solved its task.
- The other agents do things that Touchdown does not, and part of their longer instructions pays for that.
- Claude Code is built for Claude models and was used here with another model. With its own models it will behave differently.
- The server reported no cached tokens, so every token counted at full price. Where caching works, the others' longer instructions cost much less and the gap in cost shrinks.

A fair claim about real work needs several hundred varied tasks. Run it yourself:

```sh
TENSORFACTORY_API_KEY=... python3 bench/compare.py --agents touchdown,pi,opencode,goose,cline,claude,aider,kilo,qwen,crush,interpreter --runs 3 --limit 5.00
```

The agents run commands on your computer without asking during this test.

## One agent or several?

One job with six separate modules to write in JavaScript, with 37 tests. Six runs each way, mixed together, same model. All twelve runs passed every test.

| | Median time | Fastest | Slowest | Median cost |
|---|---|---|---|---|
| Six agents at once | **38 s** | 26 s | 59 s | $0.031 |
| One agent | 53 s | 37 s | 128 s | $0.031 |

The job was made for splitting, so this is close to the best case. On a smaller job with three modules, several agents were not faster in our earlier tries. Single runs vary a lot either way.

## Does `.brain` help?

First version, 3 tasks, one run each: with the project summary, `auto` needed 4.0 steps instead of 5.0 and 8.7 s instead of 11.6 s; `best` 4.7 instead of 6.3. The cheap model at that time showed no gain. These are small projects and single runs, so treat it as a hint. To repeat: `touchdown bench bench/tasks --compare-brain --runs 5`.

## Memory per session

A scripted model, median of three runs, macOS on Apple silicon. Memory is the physical footprint that macOS reports, added up over all processes.

| Workload | 1 session | 10 sessions | Each extra session |
|---|---|---|---|
| Without a window, five turns | 4.6 MiB | 5.3 MiB | 0.08 MiB |
| Terminal, five turns | 4.0 MiB | 40.3 MiB | 4.0 MiB |
| Fresh terminal | 3.1 MiB | 34.3 MiB | 3.5 MiB |

"Without a window" is `touchdown acp`, which keeps many conversations in one process. Terminal sessions are separate programs without a shared server, so each brings its own memory. Repeat it with `python3 bench/memory.py`; it needs no key.

## Size and speed

| | Limit | Measured |
|---|---|---|
| Program | 15 MB | 6.8 MB |
| Memory, waiting, as `ps` counts it | | 7 MB |
| Memory, after a task | 20 MB | 16 MB |
| Start until you can type | | 3 ms |
| Key press until visible | 10 ms | 0.11 ms (99th percentile 0.19 ms) |
| Mapping a project of 4,035 files | | 0.17 s the first time, 0.02 s after |
