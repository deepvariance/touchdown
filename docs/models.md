# Models and providers

`touchdown models` lists every model with its price. In the app, `/model` switches at any time and keeps the conversation.

| Choice | Use it for |
|---|---|
| `auto` | the default: `balanced`, then `best` when a problem resists |
| `fast` | small jobs at the lowest price; slower than `balanced` |
| `balanced` | everyday work |
| `best` | hard problems |

Any model id works too: `touchdown -m z-ai/glm-5.3`. Part of the name is enough if only one model matches.

## Adding a provider

`touchdown login` shows the list: choose one, paste its key, done. The key is checked before it is saved. Inside the app, `/login` does the same without ending your conversation. To skip the list:

```sh
touchdown login tensorfactory
touchdown login openai
touchdown login anthropic
touchdown login ollama
touchdown login work --url https://models.example.com/v1
touchdown -m openai:<model>
```

For scripts, pipe the key in (`echo "$KEY" | touchdown login openai`) or read it from a file (`--from .env`). `touchdown login --browser` signs in to TensorFactory without a key. `touchdown logout openai` removes a key.

Use `--format anthropic` for servers that speak Anthropic's format. Keys come from `OPENAI_API_KEY` and similar variables, or are stored in `~/.config/touchdown/keys.toml`, readable only by you. Claude subscriptions cannot be used here; use an API key.

Prices of other providers are unknown to Touchdown, so the spending limit cannot cover them unless you give them: `touchdown login openai --input-price 1.25 --output-price 10` (dollars per million tokens).

## Your ChatGPT plan

```sh
touchdown login chatgpt
touchdown -m chatgpt:<model>
```

This opens OpenAI's own sign-in page in your browser. Usage counts against your plan, so Touchdown shows "ChatGPT plan" instead of a price, and the spending limit does not apply. The sign-in is stored in `~/.config/touchdown/chatgpt.json`, readable only by you. `touchdown logout chatgpt` ends it.

## Media

```sh
touchdown image "a paper boat on a wet street" --size 16:9 -o boat.png
touchdown image "make the sky pink" --input boat.png
touchdown video "the boat drifts away" --input boat.png
touchdown speak "Your order has shipped" -o shipped.wav
touchdown music "lo-fi, soft piano" --seconds 60
touchdown transcribe call.mp3
```

The agent can do the same while it works. Anything above $0.05 asks first.
