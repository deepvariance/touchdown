# Architecture

```
cli ──► tui ──► core ──► brain
 └────────────────┴────► models
```

`core` never depends on `tui` or `cli`, so the agent can run in the app, in a script or in a test.

| Crate | Job | Start reading at |
|---|---|---|
| `models` | Requests to providers in the OpenAI and Anthropic formats, ChatGPT sign-in, streaming, retries, prices, media, web pages and search. Also the fake server used by tests | `lib.rs`, `types.rs` |
| `brain` | Finds definitions and uses in the code, keeps notes, recognises the check command | `lib.rs`, `map.rs` |
| `core` | The loop, tools, safety, sandbox, undo, going back, sessions, rules, hooks, skills, plugins, tool servers, parallel agents | `agent.rs`, `tools.rs` |
| `tui` | The full-screen app and the plain output for scripts | `app.rs`, `screen.rs` |
| `cli` | Arguments, commands, adding providers, JSON output, editors (ACP) | `main.rs`, `setup.rs`, `acp.rs` |

## One turn

1. `Agent::turn` in `core/src/agent.rs` sends the conversation to the model that `router.rs` picked.
2. The answer streams to the `Ui` as events. A `Ui` is the app, plain output, or a test.
3. Tool calls go to `tools.rs`. Calls that only read run at the same time.
4. `safety.rs` sorts every command into allow, check with a second model, ask the user, or deny. This is fixed code: no model can change the outcome.
5. Allowed commands run through `sandbox.rs`.
6. When files changed and the model says it is done, the project's check runs. A test that fails is run again first, so a flaky one costs no tokens. A real failure becomes the next message, up to `max_fix_rounds`. In `auto`, the `best` model takes over at the second failure.
7. When the same output comes back again and again, or a task takes very many steps, the model is told to stop and think, and gets more time for it.

The first part of every request stays the same from call to call, so providers that cache prompts can reuse it.

## Decisions

- **Threads, not async.** An agent waits for one model and a few programs. Threads are enough, and the code stays simple and small.
- **Own screen code.** The app keeps the conversation as parts that lay themselves out for any window size, compares pages, and sends only lines that changed.
- **Undo is a separate git store** outside the project, so your history is never touched.
- **Plugins are programs, not libraries.** One sandboxed process per call, JSON in and text out.
- **Trust is bound to content.** Accepting a project's tools or a plugin stores a fingerprint; any change asks again.
- **Several agents work in git worktrees.** The main agent starts them with a tool. Each tests its own part. The results are merged one by one and the full check runs on all of it before your folder changes.
- **The instructions never change during a session.** News, such as a skill that was just added, goes into the next message, so that providers can keep reusing the start of the request.

## Limits we keep

| | |
|---|---|
| Program | under 15 MB |
| One session | under 20 MB of memory |
| Key press to screen | under 10 ms |
