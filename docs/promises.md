# Five promises

Each of these has a test in [`crates/core/tests/promises.rs`](../crates/core/tests/promises.rs) that runs on every change. If we break one, the build fails.

1. **Nothing keeps running.** Touchdown is one program without a background service. What a command leaves behind is stopped when the command ends. *The limit:* on macOS, a program that detaches itself on purpose can escape this.
2. **No data collection.** Touchdown reports nothing to anyone. The test lists every internet address the program knows, and each is used only for something you set up or asked for.
3. **No identity in web requests.** A web page sees `touchdown` and its version, nothing about you. Touchdown does not put your git name and email into a prompt. *The limit:* the model provider sees what the agent reads. That can include your user name in a folder path, or names in the output of `git log`.
4. **Nobody answers for you.** When Touchdown asks you something, it waits. In a script, where nobody can answer, the answer is no.
5. **No ads.** Nothing is added to your commits, and the model is never told to mention a product.

## What we leave out, and why

- **A background server.** It uses memory when you are not working, and it is one more thing that can listen.
- **Agents that talk to each other.** They cost several times more, and we found no good evidence that the result is better. Ours each do one separate part.
- **Letting the agent write its own skills.** In one study that made results worse. You choose the skills.
- **A step where the model just reads its work again.** An opinion is cheap. Our optional [second look](guide.md#second-look) has to write a test that fails.
- **Going on by itself after a limit.** That can use up your next allowance while you sleep. You type `/continue`.
