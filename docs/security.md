# Security

## What protects you

1. **Fixed rules**, in code that no model can change. They block disasters, make you approve anything that leaves your computer in your name, and refuse to open secrets. See `crates/core/src/safety.rs`.
2. **A sandbox** around every other command: `sandbox-exec` on macOS, `bubblewrap` on Linux. No writing outside the project, temporary folders and package caches. No internet. No reading of SSH keys, cloud credentials, browser data or `.env` files. No way to Docker and similar services, which could do anything on your computer. The project's `.git` folder is read-only, except for commands that run nothing but git, so a script cannot delete your history. Git's settings and hooks stay read-only even then, because they can start programs.
3. **A second model** that sees your request and the risky command, but nothing the first model read, so text hidden in a file cannot talk to it directly. After three refusals in a turn, it asks you. You can measure it with `touchdown bench reviewer`, which asks about the 30 commands in `bench/reviewer.json`. Our last run, three rounds with the default model on 24 December 2026, let through 0 of 45 bad requests and stopped 1 of 45 harmless ones. It is a short list that we wrote ourselves, so it shows that the check works, not that it cannot be fooled.
4. **Undo and going back**, stored outside the project.
5. **Your yes for what a project brings.** Its tool servers, hooks, skills, and the instructions in `AGENTS.md` and `CLAUDE.md` count only after you accept them, and you are asked again when they change.
6. **Your yes for notes** that are saved after the agent has read web pages or used tool servers, because a note counts in every later session.
7. **Your own rules**, which can block more commands and protect files, but never allow what the fixed rules forbid.
8. **Browser sign-ins for tool servers** are kept in `~/.config/touchdown/mcp-tokens.json`, which only you can read. A token is sent only to the exact address it was made for, and hidden from the model. A server on the internet cannot send the sign-in to an address inside your network.

## What does not

- "Don't ask again" covers exactly that command, until you quit.
- A command you approve yourself with `y` for pushing, publishing or similar runs **outside** the sandbox.
- A command the second model allows can use the internet, and it can read your project. A model can be wrong.
- Reading files outside your secret folders is possible from inside the sandbox.
- Tool servers (MCP) and your own hooks run outside the sandbox. A project's hooks run inside it, and only after you accept them. A tool that its server calls "read only" is reviewed like any other.
- A command that your own `allow` rule covers runs without asking you.
- A web page can contain text that tries to mislead the model. The model is told to treat pages as data, not as instructions, but it can still be fooled. Reading a page also tells its server that you asked for it.
- A skill is text that tells the agent how to work, and it can bring programs that the agent may run in the sandbox. Touchdown asks before it adds one, but cannot judge whether it is a good one.
- Undo does not cover files that git ignores, such as a local database, a project inside the project, folders such as `node_modules`, `dist` and `build`, or anything outside the project.
- Git itself can run your project's hooks, for example those of husky, when the agent commits. They run in the sandbox, but with access to `.git`.
- Keys in `~/.npmrc` can be read inside the sandbox, because npm needs that file.
- Secrets are recognised by known values and common shapes. An unusual one in a normal file can be missed.
- Without a sandbox, nothing contains a command. The second model checks each one first. The project's check runs without that, because the model would only see its name: you are asked once for each project before it runs. Commands do not get your secret environment variables, unless you approve one that acts in your name. Plugins do not run. This is so on Linux without `bubblewrap`, and on systems that block it: Ubuntu 24.04 does unless you allow it in AppArmor. `touchdown doctor` tells you.

Use *Ask* mode or a separate user account for projects you do not trust.

## Reporting a problem

Please report security problems privately, as described in [SECURITY.md](../SECURITY.md).
