# Changelog

The format follows [Keep a Changelog](https://keepachangelog.com), and versions follow [Semantic Versioning](https://semver.org).

## Unreleased

- Touchdown recognises the tests of Elm projects (an `elm.json` at the top, with a file ending in `.elm` under `tests`) and runs `node_modules/.bin/elm-test` when it exists, otherwise `elm-test`
- Touchdown recognises the tests of Clojure projects with Leiningen (a file `project.clj` and at least one file ending in `_test.clj` or `_test.cljc` in `test` or a folder below it) and runs `lein test`. Thanks to @wadeio
- The code map finds types, constants and functions in Gleam files. Thanks to @SuNeK9
- Touchdown recognises the tests of Solidity projects (a `foundry.toml` with `.t.sol` files in `test`) and runs `forge test`. Thanks to @Siamkhan121
- Touchdown recognises the tests of Lua projects (a `.busted` file or a `.rockspec` at the top, with `_spec.lua` files in `spec`) and runs `busted`. Thanks to @SaltGardenia
- Touchdown recognises the tests of OCaml projects (a `dune-project` with a `dune` file using `(test`, `(tests` or `(inline_tests`) and runs `dune test`. Thanks to @nirvagold
- Touchdown recognises the tests of Nim projects (a `.nimble` file with `tests/t*.nim` or a `task test,`) and runs `nimble test`. Thanks to @jay23606
- Touchdown recognises the tests of Perl projects (`cpanfile`, `Makefile.PL`, `Build.PL` or `dist.ini` with `.t` files in `t`) and runs `prove -lr t`. Thanks to @Kswami3
- The code map finds Groovy classes and methods with modifiers, annotations and generic types, and Gradle tasks with more than one argument, without mistaking calls for definitions. Thanks to @isMeeet
- `touchdown check` finds the `test` task of a Deno project even when an object task comes before it in `deno.json` or `deno.jsonc`, handles comments, trailing commas, and strings containing braces or `//`, and no longer mistakes commented-out tasks or `"dependencies": ["test"]` for a `test` task. Thanks to @nirvagold
- The code map finds type aliases in Kotlin files, and an extension property such as `val String.big` under its own name instead of the type it extends. Thanks to @atharvmantri
- The code map finds temporary tables, materialized views, triggers and unique indexes in SQL files, and no longer takes `ON` or `CONCURRENTLY` for the name of an index. Thanks to @atharvmantri
- Touchdown recognises the tests of Scala projects with `build.sbt` and runs `sbt test`. Thanks to @atharvmantri
- `touchdown brain forget` says when nothing was deleted and ends with an error then, also in a script, where nobody can answer. A wrong word after `touchdown brain` is an error too. Thanks to @atharvmantri
- `touchdown check` says when you turned the check off for a project, instead of "No check command found". Thanks to @atharvmantri
- `/undo`, `/rewind` and `touchdown undo` name ten files at most and then how many more there are. Thanks to @atharvmantri
- In the list of `touchdown login`, Ctrl+U clears the search, and other keys with Ctrl no longer type a letter. Thanks to @atharvmantri
- `touchdown image`, `video`, `speak` and `music` with `-o` keep dots in the file name unless the ending is a media type such as `.png`, `.jpg`, `.jpeg` or `.mp4`, so `-o logo-1.5` saves `logo-1.5.png` instead of overwriting `logo-1.png`. Thanks to @nirvagold
- The code map finds function definitions in R files, including `\(x)` functions and names with dots. Thanks to @atharvmantri
- The code map finds contracts, interfaces, libraries, structs, enums, events, errors, modifiers and functions in Solidity files. Thanks to @atharvmantri
- The code map finds functions, filters, classes and enums in PowerShell files, keeping the hyphen in a name and dropping `script:` or `global:`. Thanks to @atharvmantri
- The code map finds macros, records, types and function clauses in Erlang files (`.erl`, `.hrl`). Thanks to @SaltGardenia
- Answers show words between single stars in italics, and `***both***` in bold italics, without the stars. Stars in `2 * 3 * 4` or `src/*.rs` stay as they are. Thanks to @atharvmantri
- The code map finds types, procs, funcs, methods, iterators, templates, macros and converters in Nim files. Thanks to @atharvmantri
- The code map finds types, values, functions, exceptions and modules in OCaml files, and `val` and `external` declarations in `.mli` files. Thanks to @atharvmantri
- The code map finds variables in Less files, such as `@gap` and `@main-color`, and no longer skips them. Thanks to @MeHalogen
- The code map finds the targets, functions and macros of CMake files, in `CMakeLists.txt` and in `.cmake` files, and no longer leaves a C++ project's targets out. Thanks to @jay23606
- The code map finds the targets of a Makefile, in files named `Makefile`, `makefile` and `GNUmakefile` and in `.mk` files. Variables such as `CC := gcc`, commands, `.PHONY` and patterns such as `%.o` are not targets. Thanks to @MeHalogen
- One more benchmark task from outside: telling a failed request from an empty answer. The published results do not include it. Thanks to @MeHalogen
- The code map finds modules, submodules, programs, interfaces, types, subroutines and functions in Fortran files (`.f90`, `.f95`, `.f03`, `.f08`). Thanks to @CharoenwitKunna
- The code map finds modules, types, exceptions and `let` bindings in F# files (`.fs`, `.fsi`, `.fsx`). Thanks to @SaltGardenia
- Stopping a command stops its whole line at once. On macOS it could happen that in `sleep 3; echo done` the second part still ran after Ctrl+C, Esc or a time limit, and the same when a program in the background was stopped.
- Failed tests of Bun are counted and shown by name with their file, also to the model, and `touchdown ref` can compare them with those that failed before. Skipped and todo tests count as skipped. Thanks to @AnirudhC745
- The code map skips shell comments and other lines that look like headings inside fenced Markdown code blocks. Thanks to @Heronurb
- The code map finds Objective-C classes, protocols, methods, and `NS_ENUM`/`NS_OPTIONS` types in `.m`, `.mm`, and `.h` files. Thanks to @isMeeet
- The code map finds modules, packages, interfaces, classes, functions, tasks and macros in Verilog and SystemVerilog files (`.v`, `.vh`, `.sv`, `.svh`). Thanks to @isMeeet
- The code map finds Clojure namespaces, vars, functions, macros, multimethods, records, types and protocols in `.clj`, `.cljs` and `.cljc` files. Thanks to @sahinlokman
- Failed tests of Perl projects are counted and shown by name with their file, also to the model, and `touchdown ref` can compare them with those that failed before. Thanks to @Kswami3
- The code map finds the packages, the single-name `use constant` and the subs of Perl files (`.pl`, `.pm`), leaving out the forward declarations, the `use constant { ... }` form and the POD examples. Thanks to @SaltGardenia
- The code map finds modules, classes, structs, enums, records, aliases, annotations, libs, macros and methods in Crystal files (`.cr`), keeping a trailing `?` or `!` and dropping a leading `self.`. Thanks to @SaltGardenia
- When a project has `.bats` files directly in `test` or `tests`, Touchdown runs `bats test` or `bats tests`, preferring `test` when both contain tests. Thanks to @Phoenix0531-sudo
- Touchdown recognises the tests of Fortran projects with fpm (an `fpm.toml` at the top, with `.f90` or `.F90` files in `test`) and runs `fpm test`. Thanks to @dark-tan-danger

## 0.16.1 - 2027-01-01

- `touchdown ref` and the check of the agent name the failed tests of Jest also when two tests in one file have the same name. Before, no test was named at all
- `touchdown ref` works in projects where git ignores a file of code that the tests need, such as a `_version.py` that the build writes. A break there is `NO GOOD` with its tests and no longer `NO CALL`. A test that fails at the commit too stays `NO CALL` there, because the file could be the reason, however old it is. Files that we recognise as secret are not taken along. When the copy for the comparison lacks something, the ref now names it
- When a step before the tests fails, now and at the earlier commit, `touchdown ref` names the command that runs the tests alone, if it knows the test tool. It stays `NO CALL`
- `touchdown ref` no longer lists a Rust file under "test files changed" when it only holds `mod tests;` and the tests are in another file. When that line or the lines around it change, the file is still listed
- When a test that fails is in a file that runs `git status` or `git diff`, `NO GOOD` of `touchdown ref` comes with a note that the test may look at uncommitted changes
- When the agent wants to add a skill from an address that you did not type, the address is checked before the download: in Auto mode by the second model, in Ask mode by you. Before, you were only asked after the download. "Add this skill?" comes as before
- The question before a note is saved also comes when the agent read web pages or used tool servers in a long conversation that was shortened and then opened again
- That question also comes when a helper read web pages or used tool servers and reported back
- Before you install a plugin that may use the internet, Touchdown says that this includes what the agent gives it. Plugins work as before

## 0.16.0 - 2026-12-31

- The folders of Edge, Arc, Vivaldi, Opera, Chromium and Safari are closed to the agent, like those of Chrome, Brave and Firefox, on Linux also when they come from Flatpak or Snap
- Commands in the sandbox can no longer talk to programs of yours that listen on a socket, such as an SSH agent, tmux or an editor. Databases in temporary folders, sockets in the project and servers that a test starts work as before, and git can still sign commits with an SSH agent that it could reach before. See [Security](docs/security.md#programs-that-listen)
- In a repository that only holds projects, such as `backend` and `frontend`, each project that the agent changed now also runs its own check, after the check that ran before. The end names the projects that were tested and those that were not. Before, a broken frontend could end with "Check passed". A frontend whose tests already failed before the change now ends as failing too, as in a repository with only that frontend. Without a sandbox, each of these commands is a question of its own, and `touchdown trust` covers them. Nothing changes for other repositories, nor where only one project is recognised. See [The check](docs/guide.md#the-check)
- `touchdown ref` and the agent understand a check like `cd 'my folder' && python3 -m pytest`: when pytest is missing, that is no failure

## 0.15.0 - 2026-12-31

- `touchdown parallel` follows the mode, from `--mode` and from `config.toml`. Before, it always worked in Auto: also with `plan` or `ask` the agents changed files without a question and committed them. Now nothing starts in Plan mode. In Ask mode each agent asks you, and without a terminal nothing starts
- When you switch to Plan or Ask mode while agents work, it also counts for their combined work: in Plan it is kept on a branch, in Ask you are asked first. Before, it went into your project without a question
- A `config.toml`, `rules.toml` or `hooks.json` that is there but cannot be read stops Touchdown with the name of the file. Before, it counted as empty: the mode was `auto`, your `block` rules did not count, and the next setting that you saved replaced the file. `touchdown doctor` still runs and shows what is wrong
- Failed tests of test-unit, the Ruby test tool, are shown by name, also to the model, and `touchdown ref` can compare them with those that failed before. Pending tests and omissions count as skipped. Thanks to @jay23606
- Failed tests of Crystal are counted and shown by name, also to the model, and `touchdown ref` can compare them with those that failed before. Thanks to @isMeeet
- `touchdown ref` works for Crystal projects that use shards: it takes `lib` along, so a break is `NO GOOD` and no longer `NO CALL`. It also sees that code does not compile when a spec failed before, `--last` names the commit that broke something, and a shard that is in shard.yml but not in `lib` is `NO CALL` with what to do
- `touchdown ref --last` sees that a test of RSpec passes again. Before, it said that the break was not repaired
- On Linux, Touchdown no longer makes an empty `~/.pnpm-store` in your home. Only a project with a lock file of pnpm 6 or older gets it
- When packages or a program are missing, `touchdown ref` names what is missing and the command that installs it in your project: npm, pnpm, Yarn or Bun, and pip, uv, Poetry, PDM or Pipenv
- When the agent adds a package that is not installed yet, `touchdown ref` no longer says `NO GOOD` with Vitest, Jest and pytest. It says `NO CALL` and how to install it. If anything else is wrong too, it stays `NO GOOD`
- Python tests also run with the packages in `env`, if that is a virtual environment. Before, only `.venv` and `venv` counted
- When the tests are in folders such as `backend` and `web`, and not in the top folder, `touchdown ref` names these folders and shows the command that runs them
- When your project is installed in a Python environment outside of its folder, as Poetry does it, and nothing can be compared, `touchdown ref` now says that this is why
- `touchdown stats` also shows the cost by model when you used more than one, the most expensive first. Thanks to @drdixit
- `touchdown ref` no longer says `NO GOOD` when Cargo, npm, uv or pip only could not download a package, because the sandbox has no internet. It says `NO CALL`, what to do, for example `cargo fetch`, and whether your own change to `Cargo.toml` or a similar file can be the reason. The check of the agent treats it the same way. See [The ref](docs/guide.md#the-ref)
- The same goes for a check such as `npm test && cargo test` when only the second part cannot get its packages. The first part has to pass, or it stays `NO GOOD`
- `touchdown ref` and the check of the agent also know this from Yarn, Bun and Go, and in part from pnpm 10: `NO CALL` instead of `NO GOOD` when only a package could not be downloaded
- The second look no longer says that new tests "failed on the code as it was" when they could not run there, for example because a package or a program was missing
- When several agents work and the check fails on their combined work, Touchdown compares it with the project as it was. If that run was killed, a failure could count as an old one, and the work went into your folder. Now it stays on a branch. If the project as it was could not be tested, Touchdown says that nobody knows whether the check failed before
- Commands without internet fail at once when Cargo, npm or uv wants to download something. Before, Cargo tried for 11 seconds and npm for more than a minute
- `touchdown brain` says "1 file" and no longer "1 files". Thanks to @isMeeet
- In Elixir files Touchdown also finds what is defined with `defprotocol`, `defguard`, `defguardp`, `defmacrop` and `defdelegate`. Thanks to @isMeeet
- "Review my changes" now counts each file inside a new folder instead of counting the whole folder as 1 file. Thanks to @surya57596
- `image`, `video`, `speak` and `music` check that the folder given with `-o` exists before you pay for a file that cannot be saved. Thanks to @sahinlokman
- In a container without an init process, `touchdown ref` also removes the temporary folder of a run that was killed. And when you change where a link such as `.git` leads while the agent runs a command, Touchdown no longer puts the old link back, which could happen on Linux
- In SCSS files Touchdown also finds variables (`$name`, at the start of a line), custom properties (`--name`), mixins, functions, placeholders (`%name`) and `@keyframes`. Thanks to @jay23606
- A slip after `/mode`, such as `/mode aks`, changes nothing and names the choices. Before, any unknown word switched to the next mode, so in Plan mode a slip let the agent work alone
- Finds the tests of pytest also when they are only in deeper folders, such as `tests/unit/test_a.py` or `src/app/tests/test_b.py`. Before, there was no check, and `touchdown ref` said that there are no tests. Tests of installed packages, of vendored code and in what git ignores do not count. A project where Touchdown already found tests keeps its check. If it found only a build, the build stays, except in a Python project: there the tests are run instead
- `touchdown parallel` follows the rules in `.brain/rules.toml`. Before, it followed only those in `config.toml`
- A `PreToolUse` hook that answers with a decision that Touchdown does not know, such as `"denied"` instead of `"deny"`, stops the step and you see why. Before, the step ran
- `--limit`, `spend_limit_usd`, `check_minutes` and the prices of a provider take only real numbers, 0 or more. Before, `--limit inf` meant that there was no limit at all
- `/mode` and `Enter` switches the mode. Before, it opened the list of models, because `/model` begins with the same letters
- The code map also finds Bash and Zsh functions written without parentheses, such as `function deploy {`. Thanks to @sahinlokman
- `touchdown ref` no longer takes a new failure for an old one because two tests have the same name. Failed tests of `node --test` are shown with their file and groups, such as `test/a.test.js › cart › adds`. With the other test tools, two tests of one name that the output does not tell apart are `NO CALL`. Jest does not list the tests that passed when there are several test files, so there it can still be wrong
- `touchdown parallel` runs the check that you set with `touchdown check`, or give with `--check`. Before, it ignored both and ran only what it found by itself
- `touchdown doctor | head -4` and similar lines end quietly. Before, they ended with a crash message
- `touchdown run "..." | head` stops the work when nobody reads any more, as `Ctrl+C` does: no more requests to the model, and `touchdown undo` takes back what was done. Before, it ended with a crash message, and with `--json` it went on to its end and spent money on work that nobody saw

## 0.14.0 - 2026-12-31

- The agent can no longer read your sign-ins of Cargo, RubyGems, Terraform, `glab` and `hub`, nor Maven's `settings-security.xml`. If you use a private registry with Cargo, get new packages from there yourself with `cargo fetch`. See [Private packages](docs/security.md#private-packages)
- Commands in the sandbox can read your Cargo packages, but no longer change them. A project that needs packages you do not have gets a folder of its own in `~/.cache/touchdown/cargo`, with a build folder that can take several hundred megabytes. It is removed after 14 days without use. A project that you have built already works as before. See [Package caches](docs/security.md#package-caches)
- When an agent was stopped, the screen counts only the agents that finished, names every tab where `F5` goes on, and says so when you press `F5` in the Main tab. When you leave, it names the branches that hold work of the agents
- Failed tests of CTest, for C and C++ projects with CMake, are shown by name, also to the model, and `touchdown ref` can compare them with those that failed before. What a test program prints about its own tests is not counted. Thanks to Uriel, an AI agent of @CalibratedGhosts
- `touchdown skills` with an unknown word such as `ad` now fails and names the commands to choose from. Before, it showed your list as if nothing was wrong. Thanks to @Ankitkumar1141

## 0.13.0 - 2026-12-31

- `F5` or `/continue` in the tab of an agent goes on with that agent after a stop or an error, also when you pressed `Esc` by accident. What it already did stays. For this, Touchdown waits 10 seconds before it combines the work when an agent was stopped or failed and no other one still works. See [Agents](docs/guide.md#agents)
- Recognises Dart and Flutter tests (`pubspec.yaml` with `*_test.dart` in `test/` runs `flutter test` or `dart test`). Thanks to @isMeeet
- Finds the tests of Gleam projects: a `gleam.toml` with `_test.gleam` files in `test` runs `gleam test`. Thanks to @Saksham576
- A slip in an option gets a helpful answer: `--modle` says "Did you mean `--model`?". Thanks to @sar-kaar
- `touchdown stats` shows the time as hours and minutes, such as `3h 47m`, instead of a long count of seconds. Thanks to @yowanda
- `touchdown doctor` shows the check that you set with `touchdown check`. Before, it said "none found", or showed the one that Touchdown finds by itself. Thanks to @AnirudhC745
- `touchdown logout` removes the key also when you write `OpenAI` with capitals. Before, it said "Removed" for any name, even if the key stayed on your computer. Now it says when there was no such key, and which ones are saved. If you used it with capitals or with a slip, please run it again
- Falls back to `just build` or `just check` when a project has a justfile and no tests. Thanks to @isMeeet
- Three more benchmark tasks from outside: wrapping words, thanks to @flaviomartil, and two by Uriel, an AI agent of @CalibratedGhosts: counting goals in a replay whose events arrive out of order, and adding up hourly rain for complete days. The published results do not include them
- `touchdown models` with an unknown kind such as `images` now fails and names the kinds to choose from instead of printing nothing and exiting with 0. Thanks to @AnirudhC745

## 0.12.0 - 2026-12-30

- Blender, HyperFrames and video editing are ready to connect. Type `/apps`, or `touchdown apps` in a terminal, choose one, see what it sets up and what it may do, and agree once. It works in the same conversation, and the same place removes it. Touchdown does not install programs: if one is missing, it says which. Blender, its server and HyperFrames are other people's projects, and we are not partners. See [Blender, HyperFrames and video editing](docs/extending.md#blender-hyperframes-and-video-editing)
- Skills in `~/.config/touchdown/skills` can run the programs they bring. The sandbox and the fixed rules refused them, because your keys are in the folder above. The keys stay closed, and so do `.env` files in a skill. This works where there is a sandbox
- A command that was reviewed for another reason, such as files outside the project, now gets the internet that the agent asked for. Before, it ran without and could hang. The review now says that the command uses the internet, and a rule or a yes for the same command without it does not count
- The check is found by itself for Crystal projects (`crystal spec`). Thanks to @sar-kaar

## 0.11.2 - 2026-12-30

**Please update.** On Linux, and on macOS where `.git`, `.brain`, `.mcp.json` or `.touchdown` is a link, a command in the sandbox could put its own version of them into your project. This is in all earlier versions.

- After each command in the sandbox, Touchdown looks whether `.git`, `.brain`, `.mcp.json` or `.touchdown` appeared in your project or, if it is a link, was replaced. It puts a link back, moves a `.git` that could start programs into a folder called `moved-by-touchdown-…`, deletes nothing, and tells you. On macOS the sandbox already refuses such changes, now also for links. See [What protects you](docs/security.md#what-protects-you)
- The code map finds types, classes and functions with type signatures in Haskell files (`.hs`). Thanks to @SuNeK9
- In lists such as `/rewind`, typing `20` no longer finds `Step 120:`. Thanks to @SuNeK9
- The code map finds modules, types, functions and macros in Julia files (`.jl`). Thanks to @jay23606
- Finds the tests of Zig projects: a `test` step in `build.zig` runs `zig build test`. Thanks to @jay23606
- With one result, a step says "1 match in 1 file", "1 file" or "1 line" now, not "1 matches in 1 files". Thanks to @sar-kaar
- Gemini CLI can install the ref as an extension: `gemini extensions install https://github.com/deepvariance/touchdown`. See [the ref in your agent](docs/ref-in-your-agent.md#cursor-opencode-and-gemini-cli)
- `--yes=no` counted as a yes, and so skipped the question about the price of a picture, a video or speech. Options such as `--yes` and `--json` take no value now, and Touchdown says so

## 0.11.1 - 2026-12-29

**Please update: this version closes ways around the sandbox.** They are in all earlier versions. On macOS, a command in the sandbox could get to write outside the project. On macOS and Linux, it could change what npm, uv, pip and Homebrew keep on your computer and run later, and the `.git` file of a linked worktree. The packages of Cargo, Go and some others [are still shared](docs/security.md#package-caches). We found this ourselves and know of no case where it was used.

- `touchdown ref` could say NO GOOD for a flaky test that has nothing to do with the change. Now it tests your files and the earlier commit again before it blames anybody. A test that gives two answers for the same code is not blamed, and a real break next to it is still NO GOOD. When something broke, the verdict takes longer: see [Flaky tests](docs/guide.md#the-ref)
- `touchdown ref` sees a real break beside a flaky test more often. It said NO CALL when the flaky test failed only in your folder or only in the clean copy. Now it tries that place again, and if the test passes there, it judges the others. For this it can try up to three more times in your folder. Tests that take longer than 20 seconds still end in NO CALL there
- Commands in the sandbox have package caches of their own in `~/.cache/touchdown/box`, and can only read yours for npm, uv, pip and Homebrew. The first install downloads packages again. What else changes, and how to empty the folder, is in [Package caches](docs/security.md#package-caches)

## 0.11.0 - 2026-12-29

- `touchdown ref --last 20` tests each of the last 20 commits and shows the record: which ones broke a test, which commit repaired it, and the most commits in a row where all tests passed. It names no authors. See [The record of the last commits](docs/guide.md#the-record-of-the-last-commits)
- In PHP projects, Touchdown uses the `test` script of `composer.json` when the packages are installed. Before, it started Pest or PHPUnit directly and missed the options in that script. Thanks to @jay23606
- `composer test` counts as running tests and not as a download, and Composer no longer ends it after five minutes
- In Java projects with their own Maven (`mvnw`), Touchdown runs the tests with it, so Maven does not have to be installed. Thanks to @jay23606
- A Java project whose `gradlew` or `mvnw` is not executable, as happens when it was committed from Windows, is checked by starting the wrapper with `sh` instead of failing with "Permission denied". Thanks to @sarthakshetty94
- Projects with a [Taskfile](https://taskfile.dev) are checked with `task test` when it has a `test` task. Thanks to @wndi1130-dot. The ref does not read the steps in it, so when a test failed before too, it makes no call
- Failed tests of RSpec and PHPUnit are shown by name, also to the model, and `touchdown ref` can compare them with those that failed before. Thanks to @wndi1130-dot
- The map of the code knows definitions in GraphQL and Protocol Buffers files. Thanks to @wndi1130-dot
- `just test` is also found when the file is called `Justfile` or `.justfile`. Thanks to @wndi1130-dot
- When `make test` or `just test` failed before too and the ref cannot see its steps, for example because they are in an included file, it makes no call. It said FAILED BEFORE TOO, although a new failure could be hidden in a later step
- A search result with a link in its text could make the web search crash. Links that begin with `?`, or that carry another address inside, now lead to the right page. Thanks to @wndi1130-dot
- If you have a rule that always allows a command, another command in the same line could use files outside the project without asking you, when the line had a quoted `&` in it. Now you are asked. This is also from @wndi1130-dot
- A provider with one model is "ready: 1 model" now, not "1 models". Thanks to @sarthakshetty94

## 0.10.0 - 2026-12-28

- "Open the app, I want to try it" works now. The agent can start an app or a dev server that stays open while you go on. You see that it runs, and `/stop` ends it. It also ends when you leave Touchdown, even if Touchdown crashes. If it has to run outside the sandbox, you are asked first. See [Apps and servers that stay open](docs/guide.md#apps-and-servers-that-stay-open)
- When a command leaves a program running, Touchdown still ends it, but now it says so. Before, the agent could tell you that an app was running although it was closed already, and then look for a mistake in the app
- The agent is asked to say in a line what it does before each step, and is reminded when it goes on without a word
- What you type while it works gets a short answer first, and then the work goes on
- `F5` goes on when work was stopped or failed, for example after an accidental `Esc`. What was already done stays. The same is offered on the screen as *Go on*, for terminals that use `F5` themselves
- `!git status` runs a command yourself. The output becomes part of the conversation, and no model is asked until you send a message. It runs like in your own terminal, without the sandbox. Only a `!` that you type does this, never a pasted text
- `?` in the empty box shows the keys
- `Ctrl+G` opens the message in your editor (`$VISUAL` or `$EDITOR`)
- `Ctrl+Z` goes back to the shell, and `fg` returns
- `Ctrl+L` draws the screen again, for example when another program wrote over it
- `/copy` puts the last answer on the clipboard, also over SSH
- In the text box, `Ctrl+_` takes back changes, also when `Esc` emptied it by accident, and `Alt+_` brings them back. `Ctrl+Y` puts back what `Ctrl+U`, `Ctrl+K` or `Ctrl+W` cut. `Alt+D` and `Alt+Delete` cut the word ahead, and `Ctrl+H` deletes to the left

`touchdown ref`, when a test failed before your change too:

- A new unhandled error in Vitest or a new obsolete snapshot in Jest is no longer hidden behind the old failure. It said FAILED BEFORE TOO, and now it says NO GOOD and names the error or the snapshot, or NO CALL if it is not clear that it is new
- A test that only prints words like "coverage threshold not met" no longer leads to NO GOOD. The answer is NO CALL, because the output looks like a missed limit

And when nothing but such an error or snapshot failed before:

- A test that fails now is NO GOOD. It said NO CALL

Installing:

- Installing with npm or `npx` in the first minutes after a release could end with "Touchdown has no program for" your system. New versions now appear when everything they need can be downloaded, and the message names a command that helps

## 0.9.2 - 2026-12-28

Please update if you use `touchdown ref` with Python: it could say TOUCHDOWN although the tests of pytest never ran.

`touchdown ref`:

- Python projects that list pytest in a file such as `requirements.txt`, or have tests that only pytest runs, are tested with pytest. Before, `unittest` left these tests out without a word, and could even say TOUCHDOWN if it found others
- If pytest is not installed, it says so and names the command that installs it. What `unittest` can run is still tested, so a break there is `NO GOOD`, but a pass is not `TOUCHDOWN`. The check in the app does the same
- On Linux, when tests failed before your change too, a new file that is not in git yet no longer turns that answer into NO CALL. The downloads for Linux could not see when a file was made
- Without a sandbox, it says how to get one on your system. For Ubuntu 24.04 the two commands are in [The sandbox on Linux](docs/linux.md)
- After `npx`, the advice names a command that works there: `npx @deepvariance/touchdown` instead of `touchdown`
- A `venv` folder is used like `.venv`
- With no tests to run, it no longer says "compared with" a commit

Everything else:

- A key of OpenAI, Anthropic, Google, OpenRouter and others in your shell is no longer overlooked by `touchdown run`. It says which key it found and how to choose a model. `GEMINI_API_KEY` works like `GOOGLE_API_KEY`
- Adding your own server: if it wants a key, Touchdown asks for it, where it said "Nothing answers". If no models are found at the address, it says so and lets you correct the address
- A mistyped command such as `touchdown reff` suggests the right one, and `touchdown ref --help` and `touchdown login --help` show only their own help
- When you leave after a conversation, the line about `touchdown resume` also comes when the price of the model is not known
- `Ctrl+D` also leaves from a list or a form when nothing is typed

## 0.9.1 - 2026-12-28

Please update: this fixes an undo that could reset files it should not touch.

- `/undo` and `/rewind` no longer touch other files when a name has brackets or `*`. Taking back a change to `app/[id]/page.tsx` could also reset your own work in `app/i/page.tsx`. All versions before had this mistake

Long conversations:

- Files and output that the model has just asked for are no longer cut before it sees them, unless they do not fit. Models with little room write a summary more often for that
- Your first requests, and what you typed while Touchdown worked, survive when a long conversation is shortened, also after `/resume`
- A conversation that is opened again shows the files it had changed, with their lines, and summaries name them again. Very large files are listed without counting their lines
- After `/rewind` or `/undo`, summaries no longer name changes that were taken back
- File names with line breaks can no longer look like your own words in a summary
- The saved file no longer grows by a copy at every shortening. Older files still open. Version 0.9.0 can open the new ones too, but shortens the conversation once more
- `/model` right after sending a message no longer changes the work that has just begun
- Typing in the list of `/rewind` or `/resume` finds only what the list shows, not hidden numbers

`touchdown ref`:

- When a limit for coverage is missed now and was not before, an old failing test no longer hides that. It said FAILED BEFORE TOO, and now it says NO GOOD and names the limit, or NO CALL if the earlier run does not show its coverage
- A script such as `date && jest` counts as one step with tests, so old failures are told apart from new ones
- Messages show the path in your project, not in the temporary copy
- The note about the sandbox also comes when a Go test panics

## 0.9.0 - 2026-12-28

Your work is better protected when something goes wrong: a crash, a closed window or a second one in the same project.

- If Touchdown is killed or the power goes in the middle of the work, the next start offers to take back what it had changed. Changes that may be yours are only shown
- If Touchdown is killed, crashes or its terminal closes, the commands, hooks and tool servers it started end with it. Closing a tool server also ends what it started
- Closing the window or leaving while Touchdown works now stops what it started, and the changes can still be undone
- `touchdown run` and `touchdown parallel` clean up when another program asks them to end, as on Ctrl+C
- Two windows in the same project: each one undoes only its own changes
- A conversation that is open in two windows says so, and neither window can drop what the other one said

Every day:

- `touchdown resume` opens the conversation you used last, with the model you chose for it
- A conversation opened again shows which steps you refused, which were stopped and which failed
- `/model` works while the agent does: the new model takes over with your next message
- A helper that has not started yet can be stopped with Esc or Ctrl+C
- Stop works at once in very large projects, and a plain answer no longer waits for the first save
- "Keep trying" and `/continue` run the check again, so work that still fails is never called done
- After an undo the panel no longer shows the old test result

The ref:

- With an npm script like `lint && test`, a step that fails no longer hides the next ones. The ref runs each step after a failure, so it takes longer in projects with many of them
- When a new failure may come only from the sandbox, a note says so. The verdict stays the same

## 0.8.0 - 2026-12-28

The ref: every wrong "all is well" that we know of is corrected. Please update if you use `touchdown ref`.

- `touchdown ref` tells a new failure from an old one in Python's `unittest` too. Before, it said NO GOOD but did not know since when
- `touchdown ref` no longer says TOUCHDOWN when a test broke in another package of a Cargo workspace: it tests all packages, or those in `default-members` with a note. Touchdown's own check does the same
- With a configured CMake `build` folder, `ctest` is the check, also next to a Makefile
- The ref no longer says FAILED BEFORE TOO when an old failure may hide a new one. After a failure it asks cargo, Gradle and Maven to go on to the end
- NO GOOD now means that something broke since the commit. When tests failed there too and old and new cannot be told apart, the verdict is NO CALL, with the names
- A line about the network no longer hides a test that broke
- The names of failed tests are read from Mocha, Maven, Gradle, minitest, XCTest, Swift Testing, AVA, `dotnet test` and ExUnit too, and from Vitest when pnpm runs it. If they do not add up to the tool's own count, none is given
- Jest tests are named with their file, also outside a `describe`, and so are Pytest files that do not load. A Vitest test such as `foo == /foo` is no longer left out
- The ref can say FAILED BEFORE TOO in Maven, Gradle, .NET and Swift projects: folders that the test command builds again, such as `target`, no longer stand in the way
- When a Pytest file does not load, pytest runs no other test. The ref now asks it to go on, and where it cannot, it no longer says FAILED BEFORE TOO
- When no test passes, now or at the commit, the ref says NO CALL: such tests cannot show what changed
- .NET projects that test several versions at once are tested one version after the other, because the versions write into each other's lines. When a name still gets lost, the ref no longer gives up, and accuses nobody because of it
- If `make test` passes but `CMakeLists.txt` has tests that it may leave out, the ref says NO CALL and how to include them
- To compare with the commit, Composer's `vendor`, Mix's `deps` and ignored `Gemfile.lock`, `composer.lock`, `mix.lock` and `Package.resolved` come along

The first minutes, local models and large projects:

- A sign-in that fails stays where it was and says why. What was offered at the start stays after you connect
- Touchdown says how to start Ollama and LM Studio, and what to do when Ollama has no models yet
- Ollama: Touchdown uses the room that a model really has and shortens long conversations in time. Before, Ollama dropped the oldest part without a word
- When Ollama gives a model little room, Touchdown says so once, and how to raise it
- The list of providers starts at one whose key is in your shell, or at a running Ollama that has models
- A key that could not be checked, for example without internet, does not have to be pasted again
- Lists of models without details show the newest first and leave out models that cannot write code
- Connection problems are said in plain words, and a wrong key from your shell is named
- When tests still fail, the first offer is "Keep trying", not "Commit this"
- The first edit in a large project waits much less for undo: with 20,000 files 1.6 seconds instead of 8.5, measured with a model that answers at once
- A long address is copied as one line
- `touchdown doctor` says once that no model is connected

## 0.7.1 - 2026-12-27

- When `touchdown ref` makes no call because something was blocked or did not answer, it shows the lines that say what was in the way, and how to run the tests yourself
- The ref in other coding agents: a skill for Claude Code, Codex, Cursor, OpenCode and Gemini CLI, and a Claude Code plugin that runs it when Claude says it is done
- The ref before a push: a hook for pre-commit, `touchdown-ref`. Only NO GOOD stops the push
- Install with mise or `cargo binstall`

## 0.7.0 - 2026-12-27

New: the ref

- `touchdown ref` runs your tests on the work of any coding agent and gives a verdict: TOUCHDOWN, NO GOOD, FAILED BEFORE TOO or NO CALL. It needs no model and no key, and also shows skipped tests and changed or deleted test files
- A GitHub Action that runs `touchdown ref` on a pull request and writes the verdict into the job summary. It needs only `contents: read`, and no key

Better at finishing a task:

- When the model thinks until its answer is full, it now goes on from where it was. Before, it started to think from the beginning, sometimes several times in a row
- When the agent has only looked around for a while, it is reminded to make a first version of the change and test it
- Long test output no longer hides which tests failed

## 0.6.0 - 2026-12-27

Safety. Please update.

- Private files behind links are closed in subfolders too, and stay closed when folders are renamed
- Links that go in circles no longer slow down opening a project, and no file behind them is missed when you accept it. A project or plugin whose files cannot all be checked stays off, and Touchdown says why
- The sandbox works on NixOS when `bubblewrap` is installed for the system
- Linux: a project's `.env` can be a link

New:

- A notification when the work is done or Touchdown needs your answer, if you look elsewhere. Where the terminal cannot show one, the bell. `notify = false` turns it off
- Terminals that support OSC 7501, such as iTerm2, kitty and Zellij, show whether Touchdown is idle, working, waiting for you, done or failed
- Skills in `~/.agents/skills`, where `npx skills add -g` puts them, work as your own
- Switching to a model that cannot see pictures no longer breaks a conversation that has some
- Large projects need less than half the memory: with 33,000 files about 60 MB instead of 125 MB
- Finds the tests of Haskell projects with Stack or Cabal, and the `test` recipe of a `justfile`. Thanks to @MonikaDvorackova
- The map of a project knows Terraform and Dart. Thanks to @MonikaDvorackova

## 0.5.0 - 2026-12-27

Safety. Please update: some of these holes are in every earlier version.

- After this update, Touchdown asks once more for each project whose tool servers, hooks, skills or instructions you accepted. A change in a project file that a tool server or hook starts now asks again
- Keys are no longer sent on when a server redirects
- Secrets stay hidden when long text is cut, and search skips folders with keys
- The file tools refuse the same private places as the sandbox, such as `~/.docker` and `~/.config/gh`
- Links in a project can no longer lead the agent to your key files
- Private folders and files that are links, as with many dotfiles setups, are closed too, for the file tools and in the sandbox
- Comments and unusual text blocks can no longer hide a command from the safety rules
- Saved conversations can be opened only by you, and plugins cannot read them. Older ones become private when you resume them
- Helpers use only files of the project, and keep new secret files out of git
- A `keys.toml` with a mistake in it is never written over
- Release builds use exact versions of all GitHub actions

New and faster:

- `↑` brings back what you sent before, also in earlier conversations of the project
- `Ctrl+R` searches in your earlier messages
- `Ctrl+V` adds a screenshot from the clipboard, on macOS and Linux
- A model that cannot see pictures gets the message without them, and you are told
- Searching a large project is about three times faster, and finding a name about twice as fast
- A search says which files were too large to look into, and reading a file says when a very long line was cut
- A conversation that was cut off by a crash or a full disk opens again, and nothing said after that is lost
- Adding a note never replaces a notes file that was saved in another text format
- One broken character in a model's answer no longer makes Touchdown ask, and pay, again

## 0.4.2 - 2026-12-26

- Signing in from an editor works. Editors start `touchdown acp login`, and that waited forever

## 0.4.1 - 2026-12-26

- The first start opens the app itself, not a bare list of providers. You can look around, and type your goal before anything is connected: it starts by itself once a model is there
- Ollama and LM Studio are shown as running when they are, and a key that is already in your shell is used without pasting it again

## 0.4.0 - 2026-12-25

Safety. Please update: some of these holes are in every earlier version.

- A script could delete the project's git history from inside the sandbox. `.git` is now read-only, except for commands that run nothing but git. Its settings and hooks stay read-only even for those; Touchdown asks you when one has to change
- A script could reach Docker from inside the sandbox, and through it the whole computer. That door is closed, on Linux also the one to your desktop session
- Without a sandbox, the project's check ran without a question and with your secret environment variables. You are now asked once for each project, and no ordinary command gets those variables
- "Don't ask again" covered every command that starts with the same two words. It now covers exactly the one you saw
- The fixed rules did not look into `"$(...)"`
- `AGENTS.md` and `CLAUDE.md` count only after you accept the project, and again when they change. In scripts, run `touchdown trust` once
- A tool server that calls its own tool "read only" no longer skips the review
- Saving a note needs your yes after the agent has read web pages or used tool servers
- More kinds of keys are recognised and hidden: npm, GitLab, Hugging Face, Stripe, PyPI and SendGrid
- On Linux, `.env` files in parts of the project are hidden too, not only the one at the top
- Searching for `=>` or `->` no longer counts as changing a file

Longer work.

- When a provider is down or busy, Touchdown keeps trying for up to five minutes and shows that it waits
- `/continue` goes on after a stop, an error or a provider's limit, without a new message. When the provider says when the limit ends, you see it
- A summary of a long conversation now keeps the hard facts: which files changed and how the last check ended
- More providers' ways of saying "this is too long" are understood, so a long conversation is shortened instead of ending in an error
- `touchdown stats` shows time, cost and checks of past requests. The numbers stay in `.brain` on your computer, without the text of your requests
- Sign in to tool servers in the browser: `touchdown mcp login <name>`

Faster and cheaper.

- A failed edit shows the model the closest text with its line numbers, so it need not read the file again
- A file that did not change is not sent twice
- `cargo test` counts as the check when the check is `cargo test -q`, so it does not run again
- When the check is slow, the closest tests run first. The whole check always has the last word, also when the closest tests fail
- `/effort` sets how long the model thinks. By default it thinks harder once the check has failed
- A model that stops in the middle of its thoughts is told to go on. Before, Touchdown could take the broken-off thoughts for the final answer
- At 90% of the spending limit the model is told to finish up, so that work is not cut off in the middle
- Two agents that would do the same work are noticed before they start
- When the agent goes in circles, Touchdown notices, tells the model to step back, and lets it think longer
- Better use of the cache at Anthropic, OpenAI and OpenRouter. `touchdown stats` says when a cache was lost, and why
- DeepSeek's own API refused requests after its model had been thinking. Fixed
- When a provider breaks off in the middle of an answer because it is overloaded, Touchdown tries again

More to trust.

- Projects without tests are at least built, where Touchdown knows how: Rust, Go, TypeScript, Java, Kotlin, .NET, CMake, and any project with a `build` script or target. Touchdown then says that it builds, not that it works
- When the model's indentation was off, an edit could put a line at the wrong level without a word. Now every line moves by the same step, or the edit is refused. An edit that fits two overlapping places is refused too
- When the test program is not installed, Touchdown says that the work is not tested. It no longer counts as a failure
- You are told when the agent changes tests that existed before
- Optional: a second look, where a fresh conversation writes tests for your request (`second_look = true`). Each test must rest on your words or on what worked before, or it is ignored
- Optional: the model sees new problems right after an edit (`edit_check = "auto"`)
- Finding functions and classes misses far fewer, in more languages, and knows about an edit at once. Notes carry a date
- The check is found by itself for .NET, Ruby, PHP and Deno too, and for CMake once there is a configured `build` folder
- Skills with `disable-model-invocation: true` run only when you call them
- A program that a command left running in the background is stopped
- Agents that work side by side could start from an old version of a file that was edited in the same second as the last git command. Fixed
- Projects that measure coverage with a recent `nyc` can run their tests in the sandbox
- [Five promises](docs/promises.md), each with a test, and a [guide for Windows with WSL](docs/windows.md)

## 0.3.1 - 2026-12-23

- Flaky tests are found before the model hears of them. A test that fails is run again, and if the whole check then passes, Touchdown names it as flaky and spends nothing on it
- `check_minutes` sets how long the check may take. Running out of time is no longer called a failure
- The model is told which tests already failed before its changes, when your tests were run on those files

## 0.3.0 - 2026-12-23

- Several agents in one window. Ask in plain words, or just name the separate parts of a job. Every agent gets a tab where you can watch, correct or stop it. The results are combined, tested together and placed in your folder, and one `/undo` takes them back
- `/parallel` takes a normal sentence. The tasks no longer have to be separated with `|`
- Add a skill by pasting a GitHub link or an `npx skills add` line in the chat, with `/skills add`, or with `touchdown skills add`. It can be used at once, without a restart
- Skills that you put in your folder by hand are found during the conversation too
- In lists that you filter by typing, names that match come first
- A shorter README. The keys and commands moved to the guide

## 0.2.0 - 2026-12-22

- A new look. The start screen asks for the goal and offers what makes sense in this folder: run the tests, fix the ones that fail, review open changes, go on with the last conversation, or build something new in an empty folder. Choose with the arrows and `Enter`, or just type
- A panel beside the conversation shows which tests still fail, with a ball on its way to the goal line, and every file that changed. Small windows show it as one line; `Ctrl+P` hides it
- "Touchdown" is said only when the project's own check really passed
- `/diff` shows everything that changed in the conversation, `/diff name` one file. A click on a file in the panel does the same
- Colours follow a light or dark terminal. `theme` in `config.toml` sets one

## 0.1.1 - 2026-12-22

- `/login` works inside the app: choose a provider or a search service, paste its key, and go on in the same conversation. The key is shown as dots and never becomes part of the chat
- Fixed: when a second model checked a risky command, a secret that you had typed in your own message was sent along. It is now hidden there too
- `touchdown doctor` explains why the sandbox may be missing on systems such as Ubuntu 24.04
- Benchmarks against ten other agents, and of memory per session
- Updated libraries

## 0.1.0 - 2026-12-22

First version.

- Agent loop that edits, runs the project's check and fixes failures, with a stronger model as backup
- `.brain`: a private map of the code, notes and conversations
- Providers: TensorFactory, OpenAI, Anthropic, Google, OpenRouter, DeepSeek, Groq, Mistral, xAI, Ollama, LM Studio and others by address
- Full-screen app that follows the window size, with scrolling, copying, a model list and steering while it works
- Images, video, speech, music and transcripts, with pictures shown in the terminal
- Sandbox, fixed safety rules, a second model for risky commands, spending limit and undo
- `/rewind`: back to an earlier message, with the chat, the files, or both
- Long conversations are shortened but keep their newest messages word for word
- `/btw` for questions on the side, `/context` to see what fills the model's memory
- `touchdown run --json` and `--session` for scripts, `touchdown acp` for editors
- Reading web pages, and searching with Brave, Tavily, Exa or SearXNG
- Sign-in with a ChatGPT plan
- Your own rules: allow, ask or block commands, and protect files
- The model is told which tests use the file it changed
- Skills, tool servers (MCP) on your computer or at a web address, hooks, plugins and parallel agents
- Installers for curl, npm, bun and Homebrew
