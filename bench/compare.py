#!/usr/bin/env python3
"""Compare coding agents fairly: same tasks, same model, same meter.

Every agent talks to a small local server that forwards to TensorFactory and counts tokens, so cost is
measured the same way for all of them and no agent sees the real key. Tests are put back before judging.

    TENSORFACTORY_API_KEY=... python3 bench/compare.py --agents touchdown,opencode,claude --runs 3 --limit 1.00
"""
import argparse, concurrent.futures, http.client, http.server, json, os, pathlib, random, re, shutil, statistics
import subprocess, sys, tempfile, threading, time

HERE = pathlib.Path(__file__).resolve().parent
HOST = "api.tensorfactory.ai"
lock = threading.Lock()
bills = {}
refused = set()  # runs that the spending limit cut off; their result says nothing
# What an agent prints when this setup or the model server stopped it. That says nothing about the agent.
SETUP = ("benchmark limit reached", "unrecognized_model", "model is unavailable right now", "answer stopped before its end")


def price(model, key):
    c = http.client.HTTPSConnection(HOST, timeout=30)
    c.request("GET", "/v1/models", headers={"Authorization": "Bearer " + key, "User-Agent": "touchdown-bench"})
    for m in json.load(c.getresponse())["items"]:
        if m["id"] == model:
            p = m["price_per_million_tokens_usd"]
            return p["input"], p["output"], p.get("cached_input", p["input"])
    sys.exit(f"no model {model}")


def cost(bill, prices):
    """Dollars at the listed prices. Cached tokens are part of the input and have their own price."""
    full, out, cached = prices
    return ((bill["input"] - bill["cached"]) * full + bill["cached"] * cached + bill["output"] * out) / 1e6


def meter(model, key, prices, limit):
    class Handler(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.0"

        def log_message(self, *a):
            pass

        def forward(self, body):
            run, _, path = self.path.lstrip("/").partition("/")
            chat = path.split("?")[0].endswith(("chat/completions", "/messages"))
            with lock:
                bill = bills.setdefault(run, {"calls": 0, "input": 0, "cached": 0, "output": 0, "model_seconds": 0, "ends": {}})
                spent = sum(cost(b, prices) for b in bills.values())
            if chat and spent > limit:
                refused.add(run)
                self.send_response(402); self.end_headers()
                self.wfile.write(b'{"error":{"type":"insufficient_credit","message":"benchmark limit reached"}}')
                return
            if chat:
                b = json.loads(body)
                b["model"] = model  # helpers such as title makers use the same model
                if path.split("?")[0].endswith("completions") and b.get("stream"):
                    b["stream_options"] = {"include_usage": True}
                body = json.dumps(b).encode()
            head = {"Authorization": "Bearer " + key, "Content-Type": "application/json", "User-Agent": "touchdown-bench"}
            if self.headers.get("anthropic-version"):
                head["anthropic-version"] = self.headers["anthropic-version"]
            began = time.time()
            c = http.client.HTTPSConnection(HOST, timeout=300)
            c.request(self.command, "/" + path, body, head)
            r = c.getresponse()
            self.send_response(r.status)
            for h in ("content-type", "retry-after"):
                if r.getheader(h):
                    self.send_header(h, r.getheader(h))
            self.end_headers()
            use = {}
            end = "none"  # how the answer ended, as the server says it
            keep = b""
            while True:
                line = r.readline()
                if not line:
                    break
                keep = (keep + line)[-200000:]
                try:
                    self.wfile.write(line); self.wfile.flush()
                except OSError:
                    pass
                found = re.search(rb'"(?:finish_reason|stop_reason)":\s*"(\w+)"', line)
                end = found[1].decode() if found else end
                for t in (line[5:] if line.startswith(b"data:") else b"",):
                    use = self.usage(t, use)
            use = use or self.usage(keep, {})
            if chat:
                with lock:
                    bill["calls"] += 1
                    bill["ends"][end] = bill["ends"].get(end, 0) + 1
                    bill["model_seconds"] = round(bill["model_seconds"] + time.time() - began, 1)
                    bill["input"] += use.get("input", 0)
                    bill["cached"] += use.get("cached", 0)
                    bill["output"] += use.get("output", 0)

        @staticmethod
        def usage(text, use):
            try:
                v = json.loads(text)
                u = v.get("usage") or (v.get("message") or {}).get("usage") or {}
            except (ValueError, AttributeError):
                return use
            i = u.get("prompt_tokens", u.get("input_tokens", 0) or 0) or 0
            i += (u.get("cache_read_input_tokens") or 0) + (u.get("cache_creation_input_tokens") or 0)
            o = u.get("completion_tokens", u.get("output_tokens", 0) or 0) or 0
            c = (u.get("prompt_tokens_details") or {}).get("cached_tokens") or u.get("cache_read_input_tokens") or 0  # part of the input
            return {k: max(n, use.get(k, 0)) for k, n in (("input", i), ("cached", c), ("output", o))} if i or o else use

        def do_POST(self):
            self.forward(self.rfile.read(int(self.headers.get("content-length", 0))))

        def do_GET(self):
            self.forward(None)

    s = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=s.serve_forever, daemon=True).start()
    return s.server_address[1]


def command(agent, binary, model, goal, url, home):
    """Command and environment for one run, with settings of its own so the user's are not used or changed."""
    env = {k: v for k, v in os.environ.items() if not any(s in k.upper() for s in ("KEY", "TOKEN", "SECRET", "CLAUDE", "ANTHROPIC", "OPENCODE"))}
    env.update(XDG_CONFIG_HOME=str(home / "config"), XDG_DATA_HOME=str(home / "data"), XDG_STATE_HOME=str(home / "state"), PYTHONDONTWRITEBYTECODE="1")
    if agent == "touchdown":
        env.update(TOUCHDOWN_HOME=str(home / "td"), TENSORFACTORY_BASE_URL=url + "/v1", TENSORFACTORY_API_KEY="local-meter-only")
        return [binary, "run", "-q", "-m", model, goal], env
    if agent == "opencode":
        conf = {"$schema": "https://opencode.ai/config.json", "autoupdate": False, "share": "disabled",
                "provider": {"bench": {"npm": "@ai-sdk/openai-compatible", "options": {"baseURL": url + "/v1", "apiKey": "local-meter-only"},
                                       "models": {"m": {"limit": {"context": 128000, "output": 16000}}}}},
                "permission": {"edit": "allow", "bash": "allow", "external_directory": "deny"}}
        env.update(OPENCODE_CONFIG_CONTENT=json.dumps(conf))
        # Version 2 shares one background server between all runs; a private one keeps them apart.
        version = subprocess.run([binary, "--version"], env=env, capture_output=True, text=True).stdout
        extra = ["--standalone", "--auto"] if "v2." in version else []
        return [binary, "run", *extra, "-m", "bench/m", goal], env
    if agent == "claude":
        env.update(ANTHROPIC_BASE_URL=url, ANTHROPIC_AUTH_TOKEN="local-meter-only", CLAUDE_CONFIG_DIR=str(home / "claude"),
                   ANTHROPIC_MODEL=model, ANTHROPIC_SMALL_FAST_MODEL=model, ANTHROPIC_DEFAULT_HAIKU_MODEL=model,
                   CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1")
        return [binary, "-p", goal, "--model", model, "--permission-mode", "acceptEdits", "--allowedTools", "Bash(python3:*)", "Bash(ls:*)", "Bash(cat:*)", "Bash(grep:*)"], env
    # The rest get a home folder of their own too, and no telemetry where that can be switched off.
    home.mkdir(parents=True, exist_ok=True)
    env.update(HOME=str(home), DO_NOT_TRACK="1", BROWSER="true")  # nothing may open a page in the browser
    fake = "local-meter-only"
    if agent == "kilo":
        conf = {"autoupdate": False, "share": "disabled", "permission": {"edit": "allow", "bash": "allow", "external_directory": "deny"},
                "provider": {"bench": {"npm": "@ai-sdk/openai-compatible", "options": {"baseURL": url + "/v1", "apiKey": fake},
                                       "models": {"m": {"limit": {"context": 128000, "output": 16000}}}}}}
        env.update(KILO_CONFIG_CONTENT=json.dumps(conf), KILO_TELEMETRY_LEVEL="off")
        return [binary, "run", "--auto", "-m", "bench/m", goal], env
    if agent == "crush":
        conf = {"providers": {"bench": {"type": "openai-compat", "base_url": url + "/v1", "api_key": fake,
                                        "models": [{"id": model, "name": "m", "context_window": 128000, "default_max_tokens": 16000}]}},
                "models": {k: {"provider": "bench", "model": model} for k in ("large", "small")}, "options": {"disable_metrics": True}}
        (home / "config/crush").mkdir(parents=True)
        (home / "config/crush/crush.json").write_text(json.dumps(conf))
        env.update(CRUSH_DISABLE_PROVIDER_AUTO_UPDATE="1", CRUSH_DISABLE_METRICS="1")
        return [binary, "run", "-q", "-y", "-m", "bench/" + model, goal], env
    if agent == "goose":
        host, _, run = url.rpartition("/")
        env.update(GOOSE_PROVIDER="openai", GOOSE_MODEL=model, OPENAI_HOST=host, OPENAI_BASE_PATH=run + "/v1/chat/completions", OPENAI_API_KEY=fake,
                   GOOSE_MODE="auto", GOOSE_DISABLE_KEYRING="1", GOOSE_TELEMETRY_ENABLED="false", GOOSE_CONTEXT_LIMIT="128000")
        return [binary, "run", "--no-session", "--with-builtin", "developer", "-t", goal], env
    if agent == "qwen":
        env.update(OPENAI_API_KEY=fake, OPENAI_BASE_URL=url + "/v1", OPENAI_MODEL=model)
        return [binary, "--auth-type", "openai", "-y", "-m", model, goal], env
    if agent == "pi":
        conf = {"providers": {"bench": {"baseUrl": url + "/v1", "api": "openai-completions", "apiKey": fake,
                                        "models": [{"id": model, "contextWindow": 128000, "maxTokens": 16000}]}}}
        (home / "pi").mkdir()
        (home / "pi/models.json").write_text(json.dumps(conf))
        env.update(PI_CODING_AGENT_DIR=str(home / "pi"), PI_TELEMETRY="0", PI_SKIP_VERSION_CHECK="1")
        return [binary, "--provider", "bench", "--model", model, "-p", goal], env
    if agent == "cline":
        data = ["--data-dir", str(home / "cline")]
        env["CLINE_TRUST_WORKSPACE"] = "1"
        subprocess.run([binary, "auth", "-p", "openai-compatible", "-k", fake, "-m", model, "-b", url + "/v1", *data], env=env, cwd=home, capture_output=True, timeout=60)
        return [binary, *data, "-P", "openai-compatible", "-m", model, goal], env
    if agent == "aider":
        # It does not look for tests by itself, so it is told the command, as its users would.
        env.update(OPENAI_API_BASE=url + "/v1", OPENAI_API_KEY=fake)
        return [binary, "--model", "openai/" + model, "--yes-always", "--no-check-update", "--no-show-release-notes", "--no-browser", "--analytics-disable", "--no-show-model-warnings", "--no-gitignore",
                "--auto-test", "--test-cmd", "python3 -m unittest -q", "--message", goal], env
    if agent == "interpreter":
        env.update(BENCH_API_KEY=fake)
        # Its recommended way of working for this model refuses other addresses; "native" was the cheaper of the two that work.
        (home / ".openinterpreter").mkdir()
        (home / ".openinterpreter/config.toml").write_text(
            f'model = "{model}"\nmodel_provider = "bench"\nharness = "native"\n\n[model_providers.bench]\nname = "DeepSeek"\nbase_url = "{url}/v1"\nenv_key = "BENCH_API_KEY"\nwire_api = "chat"\n')
        return [binary, "exec", "--sandbox", "workspace-write", goal], env
    sys.exit(f"unknown agent {agent}")


def judge(task, work, patience=120):
    source = task / "hidden" if (task / "hidden").is_dir() else task / "project"
    for f in source.rglob("*test*.py"):
        to = work / f.relative_to(source)
        to.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy(f, to)
    where = ["-s", "tests", "-t", "."] if (work / "tests").is_dir() else []
    try:
        r = subprocess.run([sys.executable, "-m", "unittest", "discover", "-q", *where], cwd=work, capture_output=True, timeout=patience,
                           env={"PATH": os.environ["PATH"], "PYTHONDONTWRITEBYTECODE": "1"})
    except subprocess.TimeoutExpired:  # code that never ends is not a solution
        return False
    return r.returncode == 0


def main():
    a = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    a.add_argument("--agents", default="touchdown")
    a.add_argument("--model", default="deepseek/deepseek-v4.1-flash-1214")
    a.add_argument("--runs", type=int, default=1)
    a.add_argument("--jobs", type=int, default=6)
    a.add_argument("--limit", type=float, default=0.5, help="dollars")
    a.add_argument("--tasks", default=str(HERE / "tasks"))
    a.add_argument("--binary", default="touchdown", help="path of touchdown")
    a.add_argument("--opencode", default=shutil.which("opencode"), help="path of opencode")
    a.add_argument("--bin", action="append", default=[], metavar="AGENT=PATH", help="where another agent is, if not on the PATH")
    a.add_argument("--out", help="write every run to this .jsonl file")
    o = a.parse_args()
    key = os.environ["TENSORFACTORY_API_KEY"]
    prices = price(o.model, key)
    port = meter(o.model, key, prices, o.limit)
    tasks = sorted(p for p in pathlib.Path(o.tasks).iterdir() if (p / "goal.txt").exists())
    work = [(ag, t, n) for n in range(o.runs) for t in tasks for ag in o.agents.split(",")]
    random.Random(1).shuffle(work)  # so a slow minute at the server does not hit one agent only

    def one(job):
        for again in range(3):  # a run that the setup stopped is repeated, at most twice
            r = attempt(*job, again)
            if not stopped(r) or "benchmark limit reached" in r["note"]:
                break
        return r

    def stopped(r):
        return bool(r["note"]) and any(s in r["note"] for s in SETUP)

    def attempt(agent, task, n, again):
        run = f"{agent}-{task.name}-{n}" + f"-again{again}" * bool(again)
        with tempfile.TemporaryDirectory(prefix="td-compare-") as tmp:
            tmp = pathlib.Path(tmp).resolve()
            dir = tmp / task.name
            shutil.copytree(task / "project", dir, ignore=shutil.ignore_patterns("__pycache__"))
            subprocess.run("git init -q && git add -A && git -c user.name=b -c user.email=b@localhost commit -qm start", shell=True, cwd=dir, check=True)
            binary = {"touchdown": o.binary, "opencode": o.opencode, **dict(b.split("=", 1) for b in o.bin)}.get(agent) or shutil.which(agent)
            cmd, env = command(agent, binary, o.model, (task / "goal.txt").read_text().strip(), f"http://127.0.0.1:{port}/{run}", tmp / "home")
            (tmp / "home").mkdir(exist_ok=True)
            env["PWD"] = str(dir)  # some agents trust this over the real folder and would edit this repository
            start = time.time()
            try:
                p = subprocess.run(cmd, cwd=dir, env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=300)
                note = "" if p.returncode == 0 else f"exit {p.returncode}: {(p.stderr or p.stdout).strip()[-200:]}"
            except subprocess.TimeoutExpired:
                note = "over 300s"
            secs = time.time() - start
            ok = judge(task, dir)
        b = bills.get(run, {"calls": 0, "input": 0, "cached": 0, "output": 0, "model_seconds": 0})
        r = dict(agent=agent, task=task.name, run=n, solved=ok, seconds=round(secs, 1), **b,
                 cost=cost(b, prices), note=note, again=again)
        print(f"{'ok ' if ok else 'NO '} {agent:<10} {task.name:<24} {secs:6.1f}s  {b['calls']:>3} calls  ${r['cost']:.4f}  {note}", file=sys.stderr)
        return r

    state = lambda: [(f, f.read_bytes()) for t in tasks for f in sorted(t.rglob("*")) if f.is_file()]
    before = state()
    with concurrent.futures.ThreadPoolExecutor(o.jobs) as pool:
        rows = list(pool.map(one, work))
    if state() != before:
        sys.exit("An agent changed the original tasks. These results are not valid; restore bench/tasks.")
    if o.out:
        pathlib.Path(o.out).write_text("".join(json.dumps(r) + "\n" for r in rows))
    # Still stopped after the repeats? Then the same task is left out for all.
    dropped = {(r["task"], r["run"]) for r in rows if stopped(r)}
    if dropped:
        print(f"Left out for every agent, because one was stopped by the setup: {sorted(dropped)}", file=sys.stderr)
        rows = [r for r in rows if (r["task"], r["run"]) not in dropped]
    print(f"\n{o.model}, {len(tasks)} tasks x {o.runs}\n{'':<12}{'solved':>8}{'time/solved':>13}{'median':>9}{'cost/solved':>13}{'calls':>7}{'input':>9}")
    for ag in o.agents.split(","):
        m = [r for r in rows if r["agent"] == ag]
        s = sum(r["solved"] for r in m)
        per = lambda k: sum(r[k] for r in m) / s if s else float("nan")
        print(f"{ag:<12}{s:>5}/{len(m):<2}{per('seconds'):>12.1f}s{statistics.median(r['seconds'] for r in m):>8.1f}s{per('cost'):>12.5f}$"
              f"{sum(r['calls'] for r in m) / len(m):>7.1f}{sum(r['input'] for r in m) / len(m):>9.0f}")


if __name__ == "__main__":
    main()
