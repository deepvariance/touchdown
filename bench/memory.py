#!/usr/bin/env python3
"""Measures what each extra Touchdown session costs in memory (macOS only).

A small local server plays the model, so this needs no key and costs nothing. Memory is the "physical
footprint" that macOS itself reports, added up over all processes.

    python3 bench/memory.py --binary target/release/touchdown
"""
import argparse, fcntl, http.server, json, os, pathlib, pty, re, select, statistics, struct, subprocess, tempfile, termios, threading, time

ANSWER = "Answer: " + "some words " * 120
asked = []


class Model(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def do_GET(self):
        body = json.dumps({"object": "list", "data": [{"id": "test-model", "object": "model"}]}).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        self.rfile.read(int(self.headers.get("content-length", 0)))
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.end_headers()
        send = lambda v: self.wfile.write(f"data: {v}\n\n".encode())
        for word in ANSWER.split(" "):
            send(json.dumps({"choices": [{"index": 0, "delta": {"content": word + " "}, "finish_reason": None}]}))
        send(json.dumps({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}], "usage": {"prompt_tokens": 100, "completion_tokens": 240}}))
        send("[DONE]")
        asked.append(1)


def footprint(pids):
    total = 0
    for p in pids:
        text = subprocess.run(["vmmap", "-summary", str(p)], capture_output=True, text=True).stdout
        n, unit = re.search(r"Physical footprint:\s+([\d.]+)([KMG])", text).groups()
        total += float(n) * {"K": 1 / 1024, "M": 1, "G": 1024}[unit]
    return total


def project(tmp):
    d = pathlib.Path(tempfile.mkdtemp(dir=tmp)).resolve()
    (d / "a.py").write_text("def f():\n    return 1\n")
    subprocess.run(["git", "init", "-q", str(d)], check=True)
    return str(d)


def terminal(binary, env, tmp, n, turns):
    apps = []
    for _ in range(n):
        d = project(tmp)
        pid, fd = pty.fork()
        if pid == 0:
            os.chdir(d)
            os.execve(binary, [binary, "-m", "work:test-model", "--check", ""], env)
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 32, 110, 0, 0))
        apps.append((pid, fd))

    def draw(seconds):
        end = time.time() + seconds
        while time.time() < end:
            for fd in select.select([fd for _, fd in apps], [], [], 0.05)[0]:
                os.read(fd, 65536)

    draw(2)
    for turn in range(turns):
        for keys in (f"question {turn}".encode(), b"\r"):
            for _, fd in apps:
                os.write(fd, keys)
            draw(0.2 if keys != b"\r" else 1.5)
    used = footprint([pid for pid, _ in apps])
    # In this order: a program whose output nobody reads any more only ends when its window is gone everywhere.
    for pid, _ in apps:
        os.kill(pid, 9)
    for _, fd in apps:
        os.close(fd)
    for pid, _ in apps:
        os.waitpid(pid, 0)
    return used


def headless(binary, env, tmp, n, turns):
    p = subprocess.Popen([binary, "acp", "-m", "work:test-model"], env=env, cwd=project(tmp), stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    count = 0

    def ask(method, params):
        nonlocal count
        count += 1
        p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": count, "method": method, "params": params}) + "\n")
        p.stdin.flush()
        while True:
            v = json.loads(p.stdout.readline())
            if v.get("id") == count and "method" not in v:
                return v["result"]

    ask("initialize", {"protocolVersion": 1, "clientCapabilities": {}})
    ids = [ask("session/new", {"cwd": project(tmp), "mcpServers": []})["sessionId"] for _ in range(n)]
    for turn in range(turns):
        for i in ids:
            ask("session/prompt", {"sessionId": i, "prompt": [{"type": "text", "text": f"question {turn}"}]})
    used = footprint([p.pid])
    p.kill()
    p.wait()
    return used


def main():
    a = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    a.add_argument("--binary", default="target/release/touchdown")
    a.add_argument("--runs", type=int, default=3)
    o = a.parse_args()
    binary = str(pathlib.Path(o.binary).resolve())
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Model)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    with tempfile.TemporaryDirectory(prefix="td-memory-") as tmp:
        env = {k: v for k, v in os.environ.items() if not any(s in k.upper() for s in ("KEY", "TOKEN", "SECRET"))}
        env.update(TOUCHDOWN_HOME=tmp + "/home", TERM="xterm-256color")
        subprocess.run([binary, "login", "work", "--url", f"http://127.0.0.1:{server.server_port}/v1"], env=env, input="\n", text=True, capture_output=True, check=True)
        print(f"{'MiB, median of ' + str(o.runs):<26}{'1 session':>11}{'10 sessions':>13}{'each extra':>12}")
        for name, start, turns in (("Headless, five turns", headless, 5), ("Terminal, five turns", terminal, 5), ("Fresh terminal", terminal, 0)):
            both = []
            for n in (1, 10):
                asked.clear()
                both.append(statistics.median(start(binary, env, tmp, n, turns) for _ in range(o.runs)))
                assert len(asked) == n * turns * o.runs, f"{name}: {len(asked)} answers instead of {n * turns * o.runs}"
            print(f"{name:<26}{both[0]:>11.2f}{both[1]:>13.2f}{(both[1] - both[0]) / 9:>12.2f}", flush=True)


if __name__ == "__main__":
    main()
