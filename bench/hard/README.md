# The hard benchmark

60 tasks made from real fixes that were merged into well-known public projects between September and December 2026: 24 Rust, 25 Python, 11 JavaScript/TypeScript. The agent gets the project as it was before the fix and a description of the problem. It is judged by the tests that the project's own developers wrote for the fix.

Each folder here is one task. `task.json` says where the project is, which two commits matter, how to set it up and test it, and which tests decide. `goal.txt` is what the agent is told. No project code is stored here: it is fetched from GitHub by `prepare`, and the hidden tests come out of the fix commit at that moment.

## How to run it

You need macOS, Python 3.9 or newer, git, a Rust toolchain from rustup, Node 22 with npm, and `uv`. Everything that is fetched and built goes to one folder outside this repository, about 14 GB. Choose it with `--cache` or `HARDBENCH_CACHE` (default `~/.cache/touchdown-hardbench`) and leave it there: Python environments remember their path, so it cannot be moved.

```sh
export HARDBENCH_CACHE=/path/to/cache
python3 bench/hard.py prepare                 # with internet, once; took 5 to 10 minutes here
python3 bench/hard.py validate --jobs 2       # no internet, no model, no cost; took 17 minutes here

TENSORFACTORY_API_KEY=... python3 bench/hard.py run --binary target/release/touchdown \
    --tasks bench/hard/pilot.txt --runs 3 --limit 3 --label off --out off.jsonl
TENSORFACTORY_API_KEY=... python3 bench/hard.py run --binary target/release/touchdown \
    --tasks bench/hard/pilot.txt --runs 3 --limit 3 --label on --set SOME_SWITCH=1 --out on.jsonl
python3 bench/hard.py report off.jsonl on.jsonl
```

- `--tasks` takes `open` (the default for `run`), `held-out`, `all`, names or patterns with commas (`rs-*,py-click-*`), or a `.txt` file with names.
- `--limit` is in dollars, for the whole command. `--set NAME=VALUE` and `--config file.toml` change the agent. `--jobs` is how many run at once; compare times only between runs with the same `--jobs` on an otherwise quiet machine.
- `--fake fix` and `--fake nothing` replace the agent by one that applies the real fix, or does nothing. They need no key and check the judging: the first must solve everything, the second nothing.
- `--keep-logs folder` keeps what the agent and the tests printed.

## What one run does

1. The prepared project is copied (an APFS clone, so it is quick and takes no space). The copy has one commit, no later history and no address of the original project.
2. The agent works in the copy through a meter that counts calls, tokens and cost. Touchdown's web tools are blocked, because the answers are on the web.
3. The judge puts back every test file as it is in the fix commit, whatever the agent did to it, and runs the tests in the macOS sandbox without internet.
4. A task is **solved** if all tests that the fix made pass do pass, and no test that passed before is broken.

**Claimed** means that the agent ended with exit code 0, which is how it says that it is done; its last words are saved as well. A **false done** is a claim without a solved task. That is the worst result for a user, worse than an honest "I could not do it".

"Broke a passing test" has a blind spot: in a few tasks the hidden tests do not even load without the fix, for example because a name is missing. An agent that does nothing there also "breaks" the tests in those files. An agent that does nothing at all shows about 7% on this line.

## How the tasks were chosen

- Pull requests merged from September to December 2026, so that a model has hardly seen them in training. A newer model may have.
- Known projects with MIT, Apache-2.0, BSD or Unlicense licences, at most 3 tasks from one project.
- The fix changes one to five source files and brings its own tests, the tests need no services and no network, and they run in under a minute.
- Someone who only reads the issue has to be able to know what is wanted. Where the tests check an exact name or message, `goal.txt` gives it. The goals are written in our own words and do not say where the mistake is, unless the original report did.
- About ten are easy. Most are meant to be ones that a good model sometimes gets wrong. That is a guess: no model was run to choose them.
- About 35 more were tried and left out: the tests asked for things that nobody could know from the description, the setup needed something that is not installed here, or the build was too big for the disk.
- The setup scripts, `build.rs` files and install hooks of the projects themselves were read before anything ran, and the install hooks of npm packages are turned off. Those of the many packages that they depend on were not read. They run in the sandbox: writing only into the cache, with no access to your keys and private folders.

`validate` ran the hidden tests before and after the real fix, twice, without internet: they fail before and pass after, both times. Check it again after every new `prepare`.

**Held out:** 15 tasks are marked `"held_out": true`, drawn with `random.Random(20261224).sample(sorted_names, 15)`. Do not look at their results while you change the agent. Use them once, for the final check of a decision that was already made on the open ones.

**Pilot:** `pilot.txt` has ten open tasks (4 Rust, 4 Python, 2 JavaScript), drawn with the same seed. It is there to see that everything works and what a run costs, not to decide anything.

## What it can and cannot show

- **Size of a difference.** The report draws the tasks again 10,000 times and gives a 95% interval. With the 45 open tasks and 3 runs each, expect that interval to be about 7 to 12 points wide on each side, depending on how many tasks are sometimes solved and sometimes not. So a change from 50% to 55% solved cannot be seen here, one from 50% to 65% probably can. With the pilot alone it is 15 to 25 points on each side. More runs help only a little, more tasks help more.
- "Not distinguishable from chance" means just that. It does not prove that two versions are equal.
- Only bug fixes and small features in libraries, only three languages. Nothing about large changes, user interfaces, or work with a person in between.
- Hidden tests can be stricter than the description or miss a wrong solution. Both sides of a comparison have the same tests, so the comparison is fairer than the solved rate itself.
- The agent is not inside our sandbox, only in its own. It runs on your computer with a private home for its own settings. A copy of the answer lies packed in the cache, and an agent that searches the whole disk could find it. If a result looks too good, read the logs.
- Cost is counted at the listed prices, with the lower one for cached input. A run that the spending limit cut off does not count.
- Some Rust projects have no lock file, so a new `prepare` can pick newer packages. Python and npm packages are fixed to the date of the pull request. Run `validate` again after a new `prepare`, and compare only runs that used the same cache.

## The rule for keeping a feature

Written down before any result:

1. Run the open tasks with the feature off and on: same model, same machine, same `--jobs`, at least 3 runs each.
2. A feature becomes a default only if **solved tasks do not drop**, and **false "done", time or cost get better**, where better means that the report calls that line CLEAR.
3. "Solved tasks do not drop" means that the B column is not lower than the A column. If it is lower, the feature stays off, also when the report calls the difference chance.
4. **A tie means that it stays off.** A feature that does nothing still costs code and attention.
5. If it passes, run the held-out tasks once, off and on. If solved tasks drop there, it stays off.
6. Do not run again until you like the answer. If more runs are needed, decide how many before you look.
