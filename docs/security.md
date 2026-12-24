# Security

## What protects you

1. **Fixed rules**, in code that no model can change. They block disasters, make you approve anything that leaves your computer in your name, and refuse to open secrets. See `crates/core/src/safety.rs`.
2. **A sandbox** around every other command: `sandbox-exec` on macOS, `bubblewrap` on Linux. No writing outside the project, temporary folders and package caches. No internet. No reading of SSH keys, cloud credentials, browser data or `.env` files.
3. **A second model** that sees your request and the risky command, but nothing the first model read, so text hidden in a file cannot talk to it directly. After three refusals in a turn, it asks you.
4. **Undo and going back**, stored outside the project.
5. **Your own rules**, which can block more commands and protect files, but never allow what the fixed rules forbid.
6. **Browser sign-ins for tool servers** are kept in `~/.config/touchdown/mcp-tokens.json`, which only you can read. A token is sent only to the exact address it was made for, and hidden from the model. A server on the internet cannot send the sign-in to an address inside your network.

## What does not

- A command you approve yourself with `y` for pushing, publishing or similar runs **outside** the sandbox.
- A command the second model allows can use the internet, and it can read your project. A model can be wrong.
- Reading files outside your secret folders is possible from inside the sandbox.
- Tool servers (MCP) and your own hooks run outside the sandbox. A project's hooks run inside it, and only after you accept them.
- A command that your own `allow` rule covers runs without asking you.
- A web page can contain text that tries to mislead the model. The model is told to treat pages as data, not as instructions, but it can still be fooled. Reading a page also tells its server that you asked for it.
- A skill is text that tells the agent how to work, and it can bring programs that the agent may run in the sandbox. Touchdown asks before it adds one, but cannot judge whether it is a good one.
- Undo does not cover folders such as `node_modules`, `dist` and `build`, or anything outside the project.
- Secrets are recognised by known values and common shapes. An unusual one in a normal file can be missed.
- Without a sandbox, the second model checks every command, but nothing contains it, and plugins do not run. This is so on Linux without `bubblewrap`, and on systems that block it: Ubuntu 24.04 does unless you allow it in AppArmor. `touchdown doctor` tells you.

Use *Ask* mode or a separate user account for projects you do not trust.

## Reporting a problem

Please report security problems privately, as described in [SECURITY.md](../SECURITY.md).
