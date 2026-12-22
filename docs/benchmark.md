# Benchmark

Measured on 22 December 2026 on an Apple silicon Mac with 12 cores and 24 GB of memory.

## Against other agents

Same tasks, same model (`deepseek/deepseek-v4.1-flash-1214`), same meter. 7 small Python tasks, 3 runs each, all agents in one session. The original tests were put back before judging.

| | Solved | Time per solved task | Median time | Cost per solved task | Model calls | Tokens read |
|---|---|---|---|---|---|---|
| Touchdown 0.1.0 | 21/21 | 15.6 s | 13.4 s | $0.0028 | 4.0 | 12,200 |
| OpenCode 2.6.7 | 21/21 | 16.9 s | 15.1 s | $0.0087 | 5.1 | 43,500 |
| Claude Code 2.1.355 | 21/21 | 22.5 s | 21.0 s | $0.0148 | 5.5 | 73,000 |

- No run was left out.
- Single runs vary a lot. The slowest for each: Touchdown 56 s (16 calls on `05-expression-parser`, where its other two runs took 14 s and 18 s), OpenCode 32 s, Claude Code 33 s. A lead of 8% in time is within that noise.
- OpenCode became much faster with version 2. An earlier session with OpenCode 1.19.6 gave 24.2 s for it and 12.2 s for Touchdown.
- OpenCode 2 is the npm package `@opencode/cli`. It ran with `--standalone --auto`, so that it starts without a background server and does not stop to ask.

## Against jcode

An earlier session with the same model, tasks and meter, 3 runs each. jcode 1.11.275-dev was built from source with its own release settings.

| | Solved | Time per solved task | Cost per solved task | Model calls | Tokens read |
|---|---|---|---|---|---|
| Touchdown 0.1.0 | 21/21 | 15.8 s | $0.0020 | 3.3 | 8,300 |
| jcode 1.11.275-dev | 21/21 | 50.7 s | $0.0136 | 5.6 | 67,100 |

Here 6 tasks ran at once. One at a time, on 4 of the tasks, it was 11.9 s against 42.1 s. Nearly all of jcode's time went into waiting for the model.

| Starting the app | Touchdown | jcode |
|---|---|---|
| First screen, median of 8 | 14 ms | 136 ms |
| Memory of the app, waiting | 7 MB | 31 MB, plus 39 MB for its background server |
| Program | 7 MB | 185 MB |

The start time includes about 10 ms of the measuring script, for both.

**What this does not show**

- The tasks are small, few, and written by us. They cannot show who solves harder problems. Every agent solved everything.
- jcode does things Touchdown does not, and its size and longer instructions partly pay for them.
- Claude Code is built for Claude models and was used here with another model. With its own models it will behave differently.
- The server reported no cached tokens, so every token counted at full price. Where caching works, the others' longer instructions cost much less and the gap in cost shrinks.

A fair claim about real work needs several hundred varied tasks. Run it yourself:

```sh
TENSORFACTORY_API_KEY=... python3 bench/compare.py --agents touchdown,opencode,claude,jcode --runs 3 --limit 2.00
```

The agents run commands on your computer without asking during this test.

## Does `.brain` help?

First version, 3 tasks, one run each: with the project summary, `auto` needed 4.0 steps instead of 5.0 and 8.7 s instead of 11.6 s; `best` 4.7 instead of 6.3. The cheap model at that time showed no gain. These are small projects and single runs, so treat it as a hint. To repeat: `touchdown bench bench/tasks --compare-brain --runs 5`.

## Size and speed

| | Limit | Measured |
|---|---|---|
| Program | 15 MB | 6.8 MB |
| Memory, waiting | | 7 MB |
| Memory, after a task | 20 MB | 16 MB |
| Start until you can type | | 3 ms |
| Key press until visible | 10 ms | 0.11 ms (99th percentile 0.19 ms) |
| Mapping a project of 4,035 files | | 0.17 s the first time, 0.02 s after |
