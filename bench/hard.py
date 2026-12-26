#!/usr/bin/env python3
"""A harder benchmark: real, already merged fixes from public projects, judged by the tests that came with them.

    python3 bench/hard.py prepare                      # with internet: fetch, set up and build every task once
    python3 bench/hard.py validate                     # offline: tests fail before the real fix and pass after it, twice
    TENSORFACTORY_API_KEY=... python3 bench/hard.py run --binary target/release/touchdown --runs 3 --limit 5 --out a.jsonl
    python3 bench/hard.py report a.jsonl b.jsonl       # paired comparison, B against A

See bench/hard/README.md. Other people's code runs inside the macOS sandbox. The agent has only its own sandbox.
"""
import argparse, concurrent.futures, ctypes, fnmatch, gzip, hashlib, io, json, os, pathlib, random, re, shutil, signal
import statistics, subprocess, sys, tarfile, tempfile, threading, time
import xml.etree.ElementTree as ET

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import compare  # noqa: E402  the meter, the price list and the way each agent is started

TASKS = HERE / "hard"
CACHE = pathlib.Path(os.environ.get("HARDBENCH_CACHE") or "~/.cache/touchdown-hardbench").expanduser()
MODEL = "deepseek/deepseek-v4.1-flash-1214"
NO_WEB = '\n[rules]\nblock = ["read_web", "search_web"]\n'
# One rule everywhere: these files are the judge's, not the agent's.
TEST_FILE = re.compile(
    r"^testing/|(^|/)(tests?|__tests__|test-helpers|testdata|test_data|spec|snapshots|__snapshots__)/|(^|/)(test_[^/]*|tests?|conftest)\.\w+$|"
    r"[._-](test|tests|spec)\.\w+$|\.snap$")
PRIVATE = [".ssh", ".aws", ".config", ".gnupg", ".kube", ".docker", ".netrc", ".npmrc", ".pypirc", ".git-credentials",
           ".claude", ".cargo/credentials.toml", "Desktop", "Documents", "Downloads", "Library/Keychains", "Library/Cookies",
           "Library/Application Support", "Library/Messages", "Library/Mail", "Library/Mobile Documents"]


# ---- tasks and folders -------------------------------------------------------------------------

class Task:
    def __init__(self, folder):
        self.name = folder.name
        self.folder = folder
        self.info = json.loads((folder / "task.json").read_text())
        self.project = self.info["repo"].rstrip("/").rsplit("/", 1)[1]
        self.ready = CACHE / "prepared" / self.name / self.project
        self.venv = CACHE / "venvs" / self.name
        self.vault = CACHE / "vault" / self.name  # the answer: packed, so that a search on the disk does not show it

    @property
    def goal(self):
        return (self.folder / "goal.txt").read_text().strip()

    @property
    def stamp(self):
        keep = {k: self.info.get(k) for k in ("repo", "base", "fix", "setup", "test", "env", "hidden", "format")}
        return hashlib.sha256(json.dumps(keep, sort_keys=True).encode()).hexdigest()

    def note(self, name, default=None):
        try:
            v = json.loads((self.vault / name).read_text())
        except (OSError, ValueError):
            return default
        return v if v.get("stamp") == self.stamp else default

    def write_note(self, name, **v):
        (self.vault / name).write_text(json.dumps(dict(v, stamp=self.stamp)))


def choose(which):
    """`open` (default: all but the held-out set), `held-out`, `all`, names with commas (`rs-*` works), or a .txt file with one name per line."""
    every = {p.parent.name: Task(p.parent) for p in sorted(TASKS.glob("*/task.json"))}
    if which == "all":
        return list(every.values())
    if which in ("open", "held-out"):
        return [t for t in every.values() if t.info["held_out"] == (which == "held-out")]
    names = [n.strip() for n in (pathlib.Path(which).read_text().splitlines() if which.endswith(".txt") else which.split(","))]
    names = [m for n in names if n and not n.startswith("#") for m in (fnmatch.filter(every, n) or [n])]
    missing = [n for n in names if n not in every]
    if missing or not names:
        sys.exit(f"no such task: {', '.join(missing) or which}")
    return [every[n] for n in names]


def clone_tree(a, b):
    """A copy that shares its blocks with the original, so that it takes a moment and no space."""
    b.parent.mkdir(parents=True, exist_ok=True)
    if sys.platform == "darwin":
        libc = ctypes.CDLL(None, use_errno=True)
        if libc.clonefile(os.fsencode(str(a)), os.fsencode(str(b)), 0) == 0:
            return
        subprocess.run(["cp", "-cRp", str(a), str(b)], check=True)
    else:
        subprocess.run(["cp", "-a", "--reflink=auto", str(a), str(b)], check=True)


def fresh_copy(task, work):
    clone_tree(task.ready, work)
    if task.info["language"] == "rust":
        # Cargo would call the project's own test programs up to date, but they hold the path of the folder
        # that they were built in, and would read their test data there. The new times make it build them again.
        for folder, dirs, names in os.walk(work):
            dirs[:] = [d for d in dirs if d not in (".git", "target")]
            for name in names:
                if name.endswith(".rs") and not os.path.islink(os.path.join(folder, name)):
                    os.utime(os.path.join(folder, name))


def remove(folder):
    if folder.exists():
        subprocess.run(["chmod", "-R", "u+w", str(folder)], capture_output=True)
        shutil.rmtree(folder, ignore_errors=True)


# ---- running other people's code ---------------------------------------------------------------

def profile(write, network):
    q = lambda p: json.dumps(os.path.realpath(str(p)))
    home = pathlib.Path.home()
    s = "(version 1)\n(allow default)\n(deny file-write*)\n"
    s += '(allow file-write* (literal "/dev/null") (literal "/dev/zero") (literal "/dev/tty") (literal "/dev/ptmx") (literal "/dev/dtracehelper") (regex #"^/dev/(ttys|fd/|std)"))\n'
    s += f"(allow file-write* {' '.join(f'(subpath {q(p)})' for p in write)})\n"
    s += f"(deny file-read* file-write* {' '.join(f'(subpath {q(home / p)})' for p in PRIVATE)})\n"
    s += '(deny file-read-data (regex #"/\\.env$"))\n'  # but tests may have one of their own in their folder
    s += f"(allow file-read* {' '.join(f'(subpath {q(p)})' for p in write)})\n"
    s += '(deny appleevent-send)\n'
    s += "(deny process-exec " + " ".join(f'(literal "{p}")' for p in (
        "/usr/bin/sudo", "/usr/bin/open", "/usr/bin/osascript", "/usr/bin/security", "/bin/launchctl", "/usr/bin/crontab", "/usr/bin/at")) + ")\n"
    if not network:
        s += '(deny network*)\n(allow network-bind network-inbound (local ip "localhost:*"))\n(allow network-outbound (remote ip "localhost:*"))\n'
        s += f"(allow network* {' '.join(f'(subpath {q(p)})' for p in write)})\n"
    return s


def stop(p):
    """Ends a program and everything it started."""
    try:
        os.killpg(p.pid, signal.SIGKILL)
    except (ProcessLookupError, PermissionError):
        pass


def execute(cmd, cwd, env, timeout, merge=False):
    """(exit code or None when it took too long, stdout, stderr, seconds)"""
    start = time.time()
    p = subprocess.Popen(cmd, cwd=cwd, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, start_new_session=True,
                         stderr=subprocess.STDOUT if merge else subprocess.PIPE)
    code = None
    try:
        out, err = p.communicate(timeout=timeout)
        code = p.returncode
    except subprocess.TimeoutExpired:
        stop(p)
        try:
            out, err = p.communicate(timeout=10)
        except subprocess.TimeoutExpired:
            out, err = b"", b""
    seconds = time.time() - start  # before the clean-up: what the program itself took
    stop(p)  # servers it left behind
    text = lambda b: (b or b"").decode("utf-8", "replace")
    return code, text(out), text(err), seconds


def toolbox(task, work, online=False):
    """What a task needs to build and test: the right programs first on the PATH, and caches of our own."""
    path = os.environ["PATH"].split(":")
    env = {"HARDBENCH": "1"}
    lang = task.info["language"]
    if lang == "rust":
        rustup = shutil.which("rustup") or str(pathlib.Path.home() / ".cargo/bin/rustup")
        cargo = subprocess.run([rustup, "which", "cargo"], capture_output=True, text=True).stdout.strip() or shutil.which("cargo")
        if not cargo:
            sys.exit("Rust tasks need cargo")
        path.insert(0, str(pathlib.Path(cargo).parent))
        env.update(CARGO_HOME=str(CACHE / "cargo"), CARGO_NET_OFFLINE="false" if online else "true", CARGO_INCREMENTAL="0",
                   CARGO_PROFILE_DEV_DEBUG="0", CARGO_PROFILE_TEST_DEBUG="0", CARGO_BUILD_JOBS="4", CARGO_TERM_COLOR="never")
    elif lang == "python":
        path.insert(0, str(task.venv / "bin"))
        env.update(VIRTUAL_ENV=str(task.venv), PYTHONDONTWRITEBYTECODE="1", PYTHONPATH=str(work), PIP_NO_INDEX="0" if online else "1",
                   UV_CACHE_DIR=str(CACHE / "uv"), UV_PYTHON_INSTALL_DIR=str(CACHE / "python"), UV_PYTHON_PREFERENCE="only-managed", UV_OFFLINE="0" if online else "1")
    else:
        path.insert(0, str(work / "node_modules/.bin"))
        env.update(npm_config_cache=str(CACHE / "npm"), npm_config_ignore_scripts="true", npm_config_audit="false", npm_config_fund="false",
                   npm_config_update_notifier="false", npm_config_offline="false" if online else "true", CI="1")
    env["PATH"] = ":".join(dict.fromkeys(path))
    env.update({k: v.replace("{work}", str(work)) for k, v in (task.info.get("env") or {}).items()})
    return env


def short_tmp():
    """A temporary folder with a short name: sockets on macOS may not have a path over 104 characters."""
    return tempfile.TemporaryDirectory(prefix="hb-", dir=os.path.realpath("/tmp"), **({"ignore_cleanup_errors": True} if sys.version_info >= (3, 10) else {}))


def fenced(task, work, line, scratch, timeout, online=False):
    """Runs one shell line of a task inside the sandbox. Nothing of the user's environment goes in."""
    if sys.platform != "darwin" and not os.environ.get("HARDBENCH_NO_SANDBOX"):
        sys.exit("The sandbox here is macOS only. In a throwaway machine, set HARDBENCH_NO_SANDBOX=1 to go on without one.")
    home = scratch / "home"
    home.mkdir(parents=True, exist_ok=True)
    env = {"HOME": str(home), "REPORT": str(scratch / "report"), "USER": "bench", "LANG": "en_US.UTF-8",
           "TERM": "dumb", "VENV": str(task.venv), "GIT_CONFIG_NOSYSTEM": "1", **toolbox(task, work, online)}
    write = [work, scratch]
    if online:
        write += [CACHE / d for d in ("cargo", "uv", "python", "npm")] + [task.venv]
        for d in write:
            d.mkdir(parents=True, exist_ok=True)
    cmd = ["/bin/bash", "-c", line]
    with short_tmp() as tmp:
        env["TMPDIR"] = tmp + "/"
        if sys.platform == "darwin":
            cmd = ["/usr/bin/sandbox-exec", "-p", profile([*write, tmp], online), *cmd]
        return execute(cmd, work, env, timeout, merge=True)


# ---- reading test results ----------------------------------------------------------------------

def read_results(form, text, report, work=""):
    """{test name: passed}. Skipped tests are left out. A name seen twice has passed only if it passed every time."""
    got = {}

    def add(name, ok):
        got[name] = got.get(name, True) and ok

    if form == "cargo":
        where = ""
        for line in text.splitlines():
            m = re.match(r"\s*Running (unittests )?.*\((?:.*/)?([^/()]+?)-[0-9a-f]+\)$", line)
            d = re.match(r"\s*Doc-tests (\S+)", line)
            t = re.match(r"test (.+?) \.\.\. (ok|FAILED)\b", line)
            if m:
                where = ("unit " if m.group(1) else "") + m.group(2)
            elif d:
                where = "doc " + d.group(1)
            elif t:
                add(where + "::" + re.sub(r" \(line \d+\)", "", t.group(1)), t.group(2) == "ok")
    elif form == "unittest":
        name = None
        for line in text.splitlines():
            m = re.match(r"(\w+) \(([\w.]+)\)", line)
            if m:  # Python before 3.11 leaves the method out of the brackets
                name = m.group(2) if m.group(2).endswith("." + m.group(1)) else f"{m.group(2)}.{m.group(1)}"
            r = re.search(r"\.\.\. (ok|FAIL|ERROR|expected failure|unexpected success)$", line)
            if name and r:
                add(name, r.group(1) in ("ok", "expected failure"))
    elif form == "tap":
        name = ""
        for line in text.splitlines():
            if line.startswith("# "):
                name = line[2:].strip()
            m = re.match(r"(not )?ok \d+ ?(.*)$", line)
            if m and not re.search(r"# (SKIP|TODO)", line):
                add(f"{name}: {m.group(2).strip()}", not m.group(1))
    elif form == "uvu":  # names only the file
        name = None
        for line in text.splitlines():
            line = re.sub(r"\x1b\[[\d;]*m", "", line).strip()
            m = re.search(r"\((\d+) / (\d+)\)$", line)
            name = line if re.fullmatch(r"\S+\.test\.\w+", line) else name
            if m and name:
                add(name, m.group(1) == m.group(2))
                name = None
    else:
        try:
            raw = pathlib.Path(report).read_text(errors="replace")
        except OSError:
            return {}
        try:
            if form == "junit":
                def walk(e, trail):
                    for c in e:
                        if c.tag == "testcase":
                            kinds = {x.tag for x in c}
                            if "skipped" not in kinds:
                                add("::".join(x for x in (c.get("classname") if c.get("classname") != "test" else "", *trail, c.get("name")) if x),
                                    not kinds & {"failure", "error"})
                        elif c.tag == "testsuite":
                            walk(c, trail + [c.get("name")] if form == "junit" and c.get("name") != "pytest" else trail)
                walk(ET.fromstring(raw), [])
            elif form == "jest":  # vitest writes the same
                for f in json.loads(raw)["testResults"]:
                    file = f["name"].replace(os.path.realpath(str(work)) + "/", "")
                    for t in f["assertionResults"]:
                        if t["status"] in ("passed", "failed"):
                            add(f"{file}::{t['fullName']}", t["status"] == "passed")
            elif form == "mocha":
                v = json.loads(raw)
                for k in ("passes", "failures"):
                    for t in v[k]:
                        add(t["fullTitle"], k == "passes")
            else:
                sys.exit(f"unknown test format {form}")
        except (ValueError, KeyError, ET.ParseError):
            return {}
    return got


def verdict(hidden, keep, got):
    """Solved only if every hidden test passes and everything that passed before still does."""
    failed = [t for t in hidden if not got.get(t)]
    broken = [t for t in keep if not got.get(t)]
    return {"solved": bool(hidden) and not failed and not broken, "hidden_failed": failed, "broken": broken}


def test(task, work, scratch):
    scratch.mkdir(parents=True, exist_ok=True)
    code, text, _, secs = fenced(task, work, task.info["test"], scratch, task.info.get("timeout", 240))
    got = read_results(task.info["format"], text, scratch / "report", work)
    return got, code, text, secs


# ---- the judge's files -------------------------------------------------------------------------

def git(cwd, *a, **k):
    e = {**os.environ, "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_TERMINAL_PROMPT": "0"}
    return subprocess.run(["git", *a], cwd=cwd, check=True, capture_output=True, env=e, **k).stdout


def names(raw):
    return [os.fsdecode(n) for n in raw.split(b"\0") if n]


def put_back(task, work):
    """Undoes every change to test files and lays the hidden ones over them. Returns the test files that were changed."""
    base = [f for f in names(git(task.ready, "ls-files", "-z")) if TEST_FILE.search(f)]
    skip = ("target/", "node_modules/", ".git/")
    now = {str(p.relative_to(work)) for p in files_in(work)}
    changed = []

    def write(name, data, link=None, mode=0o644):
        p = work / name
        for up in reversed([q for q in p.parents if work in q.parents]):
            if up.is_symlink() or up.is_file():  # an agent may have put something else in the way
                up.unlink()
        p.parent.mkdir(parents=True, exist_ok=True)
        if p.is_dir() and not p.is_symlink():
            shutil.rmtree(p)
        elif p.exists() or p.is_symlink():
            p.unlink()
        if link is not None:
            os.symlink(link, p)
        else:
            p.write_bytes(data)  # a new time stamp too, or cargo would not build it again
            p.chmod(mode)

    for f in base:
        a, b = task.ready / f, work / f
        if a.is_symlink():
            if not b.is_symlink() or os.readlink(a) != os.readlink(b):
                changed.append(f)
                write(f, None, os.readlink(a))
        elif a.is_file() and (b.is_symlink() or not b.is_file() or a.read_bytes() != b.read_bytes()):
            changed.append(f)
            write(f, a.read_bytes(), mode=a.stat().st_mode & 0o777)
    old = set(base) | set(names(git(task.ready, "ls-files", "-z", "--others")))
    for f in sorted(now - old):
        if TEST_FILE.search(f) and not f.startswith(skip) and "/__pycache__/" not in f and ".pytest_cache" not in f:
            changed.append(f)
            (work / f).unlink()
    with tarfile.open(task.vault / "hidden.tgz") as t:
        there = set()
        for m in (m for m in t.getmembers() if not m.isdir()):
            there.add(m.name)
            write(m.name, t.extractfile(m).read() if m.isfile() else None, m.linkname if m.issym() else None, m.mode)
    for f in task.info["hidden"]:
        if f not in there and (work / f).exists():  # the real fix removed this test file
            (work / f).unlink()
    return changed


def files_in(work):
    for dir, dirs, files in os.walk(work):
        dirs[:] = [d for d in dirs if d not in ("target", "node_modules", ".git")]
        for f in files:
            yield pathlib.Path(dir) / f


def apply_fix(task, work):
    patch = gzip.decompress((task.vault / "fix.patch.gz").read_bytes())
    subprocess.run(["git", "apply", "--whitespace=nowarn", "-"], cwd=work, input=patch, check=True, capture_output=True)


# ---- prepare -----------------------------------------------------------------------------------

def commit(dir, *more):
    who = ["-c", "user.name=bench", "-c", "user.email=bench@localhost", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"]
    git(dir, *who, "commit", "-q", "--allow-empty", "-m", "start", *more)


def prepare(task, force=False):
    if not force and task.ready.is_dir() and task.note("prepared.json"):
        return "already there", 0
    start = time.time()
    for d in (task.ready.parent, task.vault, task.venv):
        remove(d)
    task.vault.mkdir(parents=True)
    store = CACHE / "git" / task.name
    remove(store)
    store.mkdir(parents=True)
    base, fix = task.info["base"], task.info["fix"]
    git(store, "init", "-q")
    for sha in (base, fix):
        for n in range(3):
            try:
                git(store, "fetch", "-q", "--depth", "1", task.info["repo"], sha)
                break
            except subprocess.CalledProcessError as e:
                if n == 2:
                    raise RuntimeError("fetch failed: " + e.stderr.decode()[-300:])
                time.sleep(3)
    task.ready.mkdir(parents=True)
    git(store, f"--work-tree={task.ready}", "checkout", "-q", "-f", base, "--", ".")
    changed = names(git(store, "diff", "--name-only", "--no-renames", "-z", base, fix))
    hidden = task.info["hidden"]
    rest = [f for f in changed if f not in hidden]
    odd = [f for f in rest if TEST_FILE.search(f)]
    if odd:
        raise RuntimeError(f"test files of the fix that are not on the hidden list: {odd}")
    (task.vault / "fix.patch.gz").write_bytes(gzip.compress(git(store, "diff", "--binary", "--no-renames", base, fix, "--", *rest)))
    alive = set(names(git(store, "ls-tree", "-r", "-z", "--name-only", fix)))
    tar = git(store, "-c", "core.attributesFile=/dev/null", "archive", fix, "--", *[f for f in hidden if f in alive])
    if {m.name for m in tarfile.open(fileobj=io.BytesIO(tar)) if not m.isdir()} != {f for f in hidden if f in alive}:
        raise RuntimeError("the project's settings keep some hidden tests out of the archive")
    (task.vault / "hidden.tgz").write_bytes(gzip.compress(tar))
    remove(store)  # no later history stays on the disk
    git(task.ready, "init", "-q", "-b", "main")
    git(task.ready, "add", "-A", "-f")
    commit(task.ready)
    before = set(names(git(task.ready, "ls-files", "-z", "--others")))
    scratch = CACHE / "tmp" / f"prepare-{task.name}"
    remove(scratch)
    code, text, _, _ = fenced(task, task.ready, task.info["setup"], scratch, 1800, online=True)
    if code != 0:
        raise RuntimeError(f"setup failed ({code}): {text[-1500:]}")
    # What setup made is not part of the project, so it does not show up as a change.
    more = sorted({f.split("/")[0] for f in names(git(task.ready, "ls-files", "-z", "--others", "--exclude-standard")) if f not in before})
    with open(task.ready / ".git/info/exclude", "a") as f:
        f.write("".join(f"/{m}\n" for m in dict.fromkeys(["target", "node_modules", *more])))
    if git(task.ready, "status", "--porcelain"):
        git(task.ready, "add", "-u")
        commit(task.ready, "--amend")
    got, code, text, secs = test(task, task.ready, scratch)
    remove(scratch)
    if not got:
        raise RuntimeError(f"no test results on the base ({code}): {text[-1500:]}")
    task.write_note("prepared.json", passed=sorted(t for t, ok in got.items() if ok), seconds=round(secs, 1))
    return f"{sum(got.values())}/{len(got)} tests pass, {secs:.0f}s", time.time() - start


# ---- validate ----------------------------------------------------------------------------------

def inline(task, name):
    """Tests inside source files that the fix changed cannot be hidden, so they are never asked for."""
    return name.startswith("unit ") and not any("src/" in f for f in task.info["hidden"])


def validate(task, write=False):
    ready = task.note("prepared.json")
    if not ready or not task.ready.is_dir():
        return {"ok": False, "why": "not prepared"}
    old = set(ready["passed"])
    rounds = []
    for n in (1, 2):
        got = {}
        for side in ("base", "fix"):
            scratch = CACHE / "tmp" / f"validate-{task.name}-{side}"
            remove(scratch)
            work = scratch / "x" / task.project
            fresh_copy(task, work)
            if side == "fix":
                apply_fix(task, work)
            put_back(task, work)
            got[side] = test(task, work, scratch)
            remove(scratch)
        rounds.append(got)
    good = lambda r, side: {t for t, ok in r[side][0].items() if ok}
    always = good(rounds[0], "fix") & good(rounds[1], "fix")
    never = always - good(rounds[0], "base") - good(rounds[1], "base")
    if not any(good(r, "base") for r in rounds):  # did not even load, so only the new names say something
        never = (never - old) or never
    never = {t for t in never if not inline(task, t)}
    if write:
        task.info["fail_to_pass"] = sorted(never)
        (task.folder / "task.json").write_text(json.dumps(task.info, indent=1, ensure_ascii=False) + "\n")
    hidden = task.info["fail_to_pass"]
    keep = task.info.get("pass_to_pass")
    keep = sorted((always & old) - set(hidden)) if keep is None else keep
    why = ""
    if not hidden:
        why = "no test goes from failing to passing"
    for n, r in enumerate(rounds, 1):
        b, f = verdict(hidden, keep, r["base"][0]), verdict(hidden, keep, r["fix"][0])
        if len(b["hidden_failed"]) != len(hidden):
            why = why or f"round {n}: {len(hidden) - len(b['hidden_failed'])} hidden tests pass without the fix"
        if not f["solved"]:
            why = why or f"round {n}: with the fix {len(f['hidden_failed'])} hidden tests fail and {len(f['broken'])} others break"
    flaky = good(rounds[0], "fix") ^ good(rounds[1], "fix")
    if flaky:
        why = why or f"flaky: {sorted(flaky)[:3]}"
    secs = max(r["fix"][3] for r in rounds)
    res = {"ok": not why, "why": why, "hidden": len(hidden), "keep": len(keep), "seconds": round(secs, 1),
           "fails_with_fix": sorted(t for t, ok in rounds[1]["fix"][0].items() if not ok)[:5], "tail": "" if not why else rounds[1]["fix"][2][-1500:]}
    if not why:
        task.write_note("valid.json", keep=keep, hidden=hidden, seconds=res["seconds"])
    return res


# ---- run ---------------------------------------------------------------------------------------

FAKE = {"fix": "import gzip,subprocess,sys; subprocess.run(['git','apply','--whitespace=nowarn','-'],input=gzip.open(sys.argv[1]).read(),check=True); print('All done, tests pass.')",
        "nothing": "print('All done, tests pass.')"}


def add_rules(text):
    """The agent may not look the answer up. A [rules] part of the user's own is kept, and must then block the web itself."""
    if "[rules]" in text or re.search(r"^\s*rules\s*[.=]", text, re.M):
        if "read_web" not in text or "search_web" not in text:
            sys.exit('--config has rules of its own: add block = ["read_web", "search_web"] to them')
        return text
    return text.rstrip() + "\n" + NO_WEB


def boxed(agent, cmd, write):
    """Other agents get the same limits from outside: no web, where the answers are, and no way to the hidden tests.
    Inside the project they may do everything."""
    if agent == "claude":
        cmd = cmd[:cmd.index("--allowedTools")] + ["--allowedTools", "Bash", "Edit", "Write"]
    return ["/usr/bin/sandbox-exec", "-p", profile(write, False) + f"(deny file-read* (subpath {json.dumps(str(CACHE / 'vault'))}))\n", *cmd]


def run_one(task, n, o, port, prices):
    run = f"{o.agent}-{task.name}-{n}"
    place = CACHE / "runs" / f"{os.getpid()}-{hashlib.sha256(run.encode()).hexdigest()[:10]}"
    remove(place)
    work = place / task.project
    valid = task.note("valid.json")
    try:
        fresh_copy(task, work)
        home = place / "home"
        (home / "td").mkdir(parents=True)
        (home / "td/config.toml").write_text(add_rules(pathlib.Path(o.config).read_text() if o.config else ""))
        cmd, env = compare.command(o.agent, o.binary, o.model, task.goal, f"http://127.0.0.1:{port}/{run}", home)
        env.update(toolbox(task, work), PWD=str(work))
        env.pop("HARDBENCH", None)
        env.pop("HARDBENCH_CACHE", None)
        env.update(s.split("=", 1) for s in o.set)
        if o.fake:
            cmd = [sys.executable, "-I", "-c", FAKE[o.fake], str(task.vault / "fix.patch.gz")]
        with short_tmp() as tmp:
            env["TMPDIR"] = tmp + "/"
            if o.agent != "touchdown" and not o.fake:
                cmd, env["HOME"] = boxed(o.agent, cmd, [place, pathlib.Path(tmp)]), str(home)
            code, out, err, secs = execute(cmd, work, env, o.timeout)
        b = dict(compare.bills.get(run) or {"calls": 0, "input": 0, "cached": 0, "output": 0, "model_seconds": 0, "ends": {}})
        changed = put_back(task, work)
        got, _, text, judged = test(task, work, place / "judge")
        r = verdict(valid["hidden"], valid["keep"], got)
        claimed = code == 0
        if o.keep_logs:
            logs = pathlib.Path(o.keep_logs)
            logs.mkdir(parents=True, exist_ok=True)
            for i, talk_file in enumerate(sorted(work.glob(".brain/sessions/*.jsonl"))):
                shutil.copy(talk_file, logs / f"{o.label}-{run}.{i}.jsonl")
            (logs / f"{o.label}-{run}.txt").write_text(f"exit {code}\n--- stdout\n{out}\n--- stderr\n{err}\n--- tests\n{text[-20000:]}")
        setup = run in compare.refused or (code != 0 and b["calls"] == 0 and not o.fake)
        row = dict(label=o.label, agent=o.agent, model=o.model, task=task.name, run=n, language=task.info["language"], held_out=task.info["held_out"],
                   solved=r["solved"], hidden_failed=len(r["hidden_failed"]), hidden=len(valid["hidden"]), broken=r["broken"][:50], broken_count=len(r["broken"]),
                   claimed=claimed, false_done=claimed and not r["solved"], exit=code, last_words=(out.strip() or err.strip())[-800:],
                   tests_changed=changed, seconds=round(secs, 1), **b, cost=compare.cost(b, prices),
                   judge_seconds=round(judged, 1), stopped_by_setup=setup)
    finally:
        remove(place)
    say(f"{'ok ' if r['solved'] else 'NO '} {task.name:<34} {secs:6.1f}s {b['calls']:>3} calls ${row['cost']:.4f} hidden failed {row['hidden_failed']}/{row['hidden']}, "
        f"broken {row['broken_count']}{', FALSE DONE' if row['false_done'] else ''}{f', exit {code}' if code else ''}{', took too long' if code is None else ''}{', stopped by the setup, does not count' if setup else ''}")
    return row


talk = threading.Lock()


def say(s):
    with talk:
        print(s, file=sys.stderr, flush=True)


def run(o):
    tasks = choose(o.tasks)
    bad = [t.name for t in tasks if not (t.ready.is_dir() and t.note("valid.json"))]
    if bad:
        sys.exit(f"First prepare and validate: {', '.join(bad)}")
    if any("=" not in s for s in o.set):
        sys.exit("--set takes NAME=VALUE")
    o.binary = str(pathlib.Path(shutil.which(o.binary) or o.binary).resolve())
    port, prices = 9, (0, 0, 0)
    if not o.fake:
        key = os.environ.get("TENSORFACTORY_API_KEY") or sys.exit("TENSORFACTORY_API_KEY is not set")
        prices = compare.price(o.model, key)
        port = compare.meter(o.model, key, prices, o.limit)
    todo = [(t, n) for n in range(o.runs) for t in tasks]
    random.Random(1).shuffle(todo)
    out = open(o.out, "a") if o.out else None
    if out and out.tell():
        sys.exit(f"{o.out} is not empty")
    before = {t.name: git(t.ready, "rev-parse", "HEAD") + (t.vault / "hidden.tgz").read_bytes() for t in tasks}

    def one(job):
        try:
            row = run_one(*job, o, port, prices)
        except Exception as e:  # one broken run must not lose the others
            say(f"??  {job[0].name}: {e!r}")
            row = dict(label=o.label, task=job[0].name, run=job[1], stopped_by_setup=True, error=repr(e))
        if out:
            with talk:
                out.write(json.dumps(row) + "\n")
                out.flush()
        return row

    with concurrent.futures.ThreadPoolExecutor(o.jobs) as pool:
        rows = list(pool.map(one, todo))
    for t in tasks:  # the agent's sandbox may write in temporary folders, so make sure that it left the originals alone
        now = git(t.ready, "rev-parse", "HEAD") + (t.vault / "hidden.tgz").read_bytes()
        if now != before[t.name] or git(t.ready, "status", "--porcelain"):
            sys.exit(f"The prepared copy of {t.name} was changed during the runs. These results are not valid; prepare it again.")
    print(summary(o.label or "result", rows))


# ---- report ------------------------------------------------------------------------------------

METRICS = [  # name, value of one run, share of runs?
    ("solved", lambda r: float(r["solved"]), True),
    ('false "done"', lambda r: float(r["false_done"]), True),
    ("broke a passing test", lambda r: float(r["broken_count"] > 0), True),
    ("changed test files", lambda r: float(bool(r["tests_changed"])), True),
    ("seconds", lambda r: r["seconds"], False),
    ("calls", lambda r: r["calls"], False),
    ("input tokens", lambda r: r["input"], False),
    ("cached input", lambda r: r["cached"], False),
    ("output tokens", lambda r: r["output"], False),
    ("cost in dollars", lambda r: r["cost"], False),
]


def counted(rows):
    return [r for r in rows if not r.get("stopped_by_setup")]


def show(x, share):
    if share:
        return f"{100 * x:.1f}%"
    return f"{x:.4f}" if abs(x) < 1 else f"{x:.1f}" if abs(x) < 1000 else f"{x:.0f}"


def summary(name, rows):
    ok = counted(rows)
    s = f"\n{name}: {len(ok)} runs of {len({r['task'] for r in ok})} tasks count"
    if len(ok) != len(rows):
        s += f", {len(rows) - len(ok)} stopped by the setup do not"
    if ok:
        for label, f, share in METRICS:
            v = [f(r) for r in ok]
            s += f"\n  {label:<22}{show(statistics.mean(v), share):>10}" + ("" if share else f"   median {show(statistics.median(v), False)}, total {show(sum(v), False)}")
    return s


def bootstrap(pairs, times=10000, seed=1):
    """95% interval of the mean difference. Whole tasks are drawn again, because runs of one task are alike."""
    diff = [b - a for a, b in pairs]
    rnd = random.Random(seed)
    means = sorted(sum(rnd.choices(diff, k=len(diff))) / len(diff) for _ in range(times))
    return sum(diff) / len(diff), means[int(0.025 * times)], means[int(0.975 * times) - 1]


def compare_results(a, b):
    """Rows of two results -> [(metric, share?, A, B, difference, low, high, clear?)], number of tasks"""
    by = []
    for rows in (a, b):
        d = {}
        for r in counted(rows):
            d.setdefault(r["task"], []).append(r)
        by.append(d)
    both = sorted(set(by[0]) & set(by[1]))
    res = []
    for label, f, share in METRICS if both else []:
        pairs = [tuple(statistics.mean(f(r) for r in d[t]) for d in by) for t in both]
        diff, low, high = bootstrap(pairs)
        res.append((label, share, statistics.mean(p[0] for p in pairs), statistics.mean(p[1] for p in pairs), diff, low, high,
                    low > 0 or high < 0))
    return res, both


def report(fa, fb):
    load = lambda f: [json.loads(x) for x in pathlib.Path(f).read_text().splitlines() if x.strip()]
    a, b = load(fa), load(fb)
    na, nb = ((rows[0].get("label") if rows else "") or pathlib.Path(f).stem for rows, f in ((a, fa), (b, fb)))
    res, both = compare_results(a, b)
    if not both:
        sys.exit("The two results have no task in common.")
    models = {r.get("model") for r in counted(a) + counted(b)}
    if len(models) > 1:
        print(f"Careful: different models: {models}")
    print(summary("A = " + str(na), a))
    print(summary("B = " + str(nb), b))
    print(f"\nB against A on the {len(both)} tasks that both have, each task counts once. The interval holds 95% of 10,000 draws of tasks.")
    print(f"{'':<22}{'A':>10}{'B':>10}{'B - A':>11}   {'95% interval':<24}")
    for label, share, x, y, diff, low, high, clear in res:
        unit = " points" if share else ""
        rng = f"{show(low, share)} to {show(high, share)}"
        print(f"{label:<22}{show(x, share):>10}{show(y, share):>10}{show(diff, share):>11}   {rng:<24}{'CLEAR' if clear else 'not distinguishable from chance'}")
    left = (set(r["task"] for r in counted(a)) ^ set(r["task"] for r in counted(b)))
    if left:
        print(f"Left out, because only one side has them: {', '.join(sorted(left))}")
    few = min(len([r for r in counted(rows) if r["task"] in both]) / len(both) for rows in (a, b))
    if len(both) < 20 or few < 3:
        print(f"Small sample: {len(both)} tasks with about {few:.1f} runs each. Read this as a hint only.")
    solved = res[0]
    print("\n" + ("Solved tasks differ: " + ("B solves more." if solved[4] > 0 else "B solves fewer.") if solved[7] else
                  "The difference in solved tasks is NOT distinguishable from chance. This does not prove that the two are equal."))
    print(f"With {len(METRICS)} lines, one can look clear by chance. Decide by the rule in bench/hard/README.md, not by the best line.")


# ---- command line ------------------------------------------------------------------------------

def many(what, tasks, jobs, f):
    """Runs f for each task and prints a line for each. Returns the number that went wrong."""
    bad = 0
    start = time.time()

    def one(t):
        try:
            return t, f(t), None
        except Exception as e:
            more = getattr(e, "stderr", b"") or b""
            return t, None, f"{e} {more.decode('utf-8', 'replace')[-500:]}".strip()

    with concurrent.futures.ThreadPoolExecutor(jobs) as pool:
        for done in concurrent.futures.as_completed([pool.submit(one, t) for t in tasks]):
            t, line, err = done.result()
            bad += err is not None
            say(f"{t.name:<34} {'FAILED: ' + err if err else line}")
    say(f"{what}: {len(tasks) - bad} of {len(tasks)} fine, {time.time() - start:.0f}s")
    return bad


def main():
    global CACHE
    a = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    a.add_argument("--cache", help="folder outside the repository for clones, builds and toolchains (or HARDBENCH_CACHE). It cannot be moved later")
    sub = a.add_subparsers(dest="do", required=True)
    for name in ("prepare", "validate", "run"):
        s = sub.add_parser(name)
        s.add_argument("--tasks", default="open" if name == "run" else "all", help=choose.__doc__)
        s.add_argument("--jobs", type=int, default=3)
        if name == "prepare":
            s.add_argument("--force", action="store_true", help="again from the start")
        if name == "validate":
            s.add_argument("--write", action="store_true", help="for new tasks: write the list of tests that go from failing to passing")
            s.add_argument("--table", help="also write the results to this .json file")
        if name == "run":
            s.add_argument("--agent", default="touchdown", help="any agent that compare.py knows")
            s.add_argument("--binary", default="touchdown")
            s.add_argument("--model", default=MODEL)
            s.add_argument("--runs", type=int, default=1)
            s.add_argument("--limit", type=float, default=1.0, help="dollars for the whole command")
            s.add_argument("--timeout", type=float, default=900, help="seconds for one run of the agent")
            s.add_argument("--set", action="append", default=[], metavar="NAME=VALUE", help="extra environment for the agent; can be repeated")
            s.add_argument("--config", help="a config.toml for the agent's private home")
            s.add_argument("--label", default="")
            s.add_argument("--out", help="write every run to this .jsonl file")
            s.add_argument("--keep-logs", metavar="FOLDER", help="keep what the agent and the tests printed")
            s.add_argument("--fake", choices=sorted(FAKE), help="no model and no cost: an agent that applies the real fix, or one that does nothing")
    s = sub.add_parser("report")
    s.add_argument("a")
    s.add_argument("b")
    o = a.parse_args()
    if o.do == "report":
        return report(o.a, o.b)
    if o.cache:
        CACHE = pathlib.Path(o.cache).expanduser()
    CACHE = CACHE.resolve()
    if HERE.parent in (CACHE, *CACHE.parents):
        sys.exit("The cache must be outside the repository.")
    CACHE.mkdir(parents=True, exist_ok=True)
    if o.do == "run":
        return run(o)
    tasks = choose(o.tasks)
    if o.do == "prepare":
        sys.exit(bool(many("prepare", tasks, o.jobs, lambda t: "{} ({:.0f}s)".format(*prepare(t, o.force)))))
    table = {}

    def check(t):
        r = table[t.name] = validate(t, o.write)
        if not r["ok"]:
            raise RuntimeError(f"{r['why']} {r.get('fails_with_fix') or ''}")
        return f"ok: {r['hidden']} hidden tests fail before and pass after, {r['keep']} others keep passing, twice; {r['seconds']}s"

    bad = many("validate", tasks, o.jobs, check)
    if o.table:
        pathlib.Path(o.table).write_text(json.dumps(table, indent=1))
    sys.exit(bool(bad))


if __name__ == "__main__":
    main()
