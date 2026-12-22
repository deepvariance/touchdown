# Working on this project

- One job per crate: `models` (APIs), `brain` (code map and notes), `core` (loop, tools, safety, sessions), `tui` (screen), `cli` (commands).
- `core` never depends on `tui` or `cli`.
- Add a dependency only when it is really needed.
- Safety rules in `core` are fixed code. A model can never override them.
- Never log, print or store API keys. Never put `.env` contents in `.brain` or a prompt.
- Every change needs tests. Tests use the fake model server and cost nothing.
