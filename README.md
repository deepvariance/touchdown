<img src="assets/logo.png" alt="Touchdown logo: a player diving across the goal line" width="110">

# Touchdown

Touchdown is a coding agent that lives in your terminal. Tell it what you want in plain words. It reads your project, writes the code, runs your tests, and keeps fixing until they pass. It works with any model, and it is free and open source.

<img src="assets/demo.gif" alt="Touchdown fixes failing tests, builds several parts at once with agents in tabs, and makes a picture" width="820">

<sub>A real session, sped up. It took about a minute.</sub>

## Install

```sh
curl -fsSL https://github.com/deepvariance/touchdown/releases/latest/download/install.sh | bash
```

Or use a package manager:

```sh
npm install -g @deepvariance/touchdown
bun install -g --trust @deepvariance/touchdown
brew install deepvariance/tap/touchdown
```

It runs on macOS and Linux. On Windows, use it [inside WSL](docs/windows.md).

## Get started

Go to your project and start it:

```sh
cd my-app
touchdown
```

The first time, choose a model provider: paste a key, sign in with your ChatGPT plan, or use a free model on your own computer with Ollama. Then type what you need, for example "sessions expire too early, find out why and fix it".

## What it can do

- **Finish the job.** When it thinks it is done, it runs your project's tests. If something fails, it goes back, fixes it and tests again.
- **Work on several things at once.** Ask for a job with separate parts and it starts an agent for each one. Every agent has its own tab, where you can watch it, correct it or stop it. The results are combined and tested together.
- **Use any model.** TensorFactory, your ChatGPT plan, OpenAI, Anthropic, Google, OpenRouter, Ollama and [more](docs/models.md). You can switch in the middle of a conversation.
- **Learn new skills.** Paste a GitHub link or an `npx skills add` line. The skill works right away, without a restart.
- **Make images, video, speech and music** for your project, with a TensorFactory key.
- **Remember your project.** A private `.brain` folder keeps a map of the code and what you decided.
- **Undo.** Go back to any earlier message, together with the files as they were then.

Commands run in a sandbox without internet, and Touchdown asks you before it pushes or publishes anything. [What this protects you from, and what it does not](docs/security.md).

## How fast is it?

The program is about 7 MB and is ready to type in a few milliseconds. On seven small tasks, with the same model for everyone:

| | Time per task | Cost per task |
|---|---|---|
| **Touchdown** | **12.0 s** | **$0.0007** |
| OpenCode | 14.6 s | $0.0012 |
| Cline | 16.4 s | $0.0011 |
| Claude Code | 18.8 s | $0.0020 |
| Goose | 19.7 s | $0.0012 |

These tasks are small and we wrote them ourselves. Claude Code is also made for Claude models, which were not used here. The [benchmark page](docs/benchmark.md) has every agent we tested, including one that is about as fast and a little cheaper. It also has our tests on real projects, and shows how to run it all yourself.

## Documentation

- [Guide](docs/guide.md): keys, commands, agents, scripts, editors and settings
- [Models and providers](docs/models.md)
- [Skills, tool servers, hooks and plugins](docs/extending.md)
- [Security](docs/security.md) and [our promises](docs/promises.md)
- [How it is built](docs/architecture.md)
- [Changelog](CHANGELOG.md) and [roadmap](docs/roadmap.md)

## Privacy

Touchdown collects nothing and has no server of its own. We make [five promises](docs/promises.md), and each one has a test. Your conversations, keys and `.brain` stay on your computer. What the agent reads goes only to the model provider you choose.

## Contributing

Found a bug or have an idea? [Open an issue](https://github.com/deepvariance/touchdown/issues). To change the code, start with [CONTRIBUTING.md](CONTRIBUTING.md). Report security problems [privately](SECURITY.md).

## License

[Apache 2.0](LICENSE)
