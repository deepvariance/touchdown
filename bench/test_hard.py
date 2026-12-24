"""python3 -m unittest bench/test_hard.py"""
import argparse, contextlib, gzip, io, json, os, pathlib, subprocess, sys, tempfile, unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import compare, hard  # noqa: E402


def row(task, solved, run=0, **more):
    r = dict(task=task, run=run, solved=solved, false_done=not solved, broken_count=0, tests_changed=[], seconds=10, calls=4,
             input=1000, cached=0, output=100, cost=0.002, model="m", label="")
    return dict(r, **more)


class Reading(unittest.TestCase):
    def test_cargo(self):
        got = hard.read_results("cargo", """
     Running unittests src/lib.rs (target/debug/deps/tool-0123456789abcdef)
test a::works ... ok
test a::skipped ... ignored
     Running tests/all.rs (target/debug/deps/all-0123456789abcdef)
test a::works ... FAILED
test must_panic - should panic ... ok
   Doc-tests tool
test src/lib.rs - f (line 12) ... ok
test src/lib.rs - f (line 40) ... FAILED
""", None)
        self.assertEqual(got, {"unit tool::a::works": True, "all::a::works": False, "all::must_panic - should panic": True, "doc tool::src/lib.rs - f": False})

    def test_unittest(self):
        got = hard.read_results("unittest", "test_a (m.C.test_a) ... ok\ntest_b (m.C.test_b)\nSays what it does ... FAIL\ntest_c (m.C.test_c) ... skipped 'no'\n", None)
        self.assertEqual(got, {"m.C.test_a": True, "m.C.test_b": False})

    def test_tap_and_uvu(self):
        self.assertEqual(hard.read_results("tap", "# parse\nok 1 same\nnot ok 2 other\n# next\nok 3 same # SKIP\n", None), {"parse: same": True, "parse: other": False})
        self.assertEqual(hard.read_results("uvu", "parse.test.ts\n• • ✘   (2 / 3)\n\nlist.test.ts\n• •   (2 / 2)\n", None), {"parse.test.ts": False, "list.test.ts": True})

    def test_files(self):
        with tempfile.TemporaryDirectory() as d:
            f = pathlib.Path(d) / "r"
            f.write_text('<testsuites><testsuite name="pytest"><testcase classname="t.a" name="x"/><testcase classname="t.a" name="y"><failure/></testcase>'
                         '<testcase classname="t.a" name="z"><skipped/></testcase></testsuite></testsuites>')
            self.assertEqual(hard.read_results("junit", "", f), {"t.a::x": True, "t.a::y": False})
            f.write_text(json.dumps({"testResults": [{"name": os.path.realpath(d) + "/a.test.js", "assertionResults": [
                {"fullName": "x", "status": "passed"}, {"fullName": "y", "status": "failed"}, {"fullName": "z", "status": "pending"}]}]}))
            self.assertEqual(hard.read_results("jest", "", f, d), {"a.test.js::x": True, "a.test.js::y": False})
            f.write_text("cut of")
            self.assertEqual(hard.read_results("jest", "", f, d), {})
            self.assertEqual(hard.read_results("mocha", "", f.with_name("none")), {})


class Judging(unittest.TestCase):
    def test_verdict(self):
        self.assertTrue(hard.verdict(["new"], ["old"], {"new": True, "old": True, "own": False})["solved"])
        self.assertEqual(hard.verdict(["new"], ["old"], {"old": True}), {"solved": False, "hidden_failed": ["new"], "broken": []})
        self.assertEqual(hard.verdict(["new"], ["old"], {"new": True, "old": False}), {"solved": False, "hidden_failed": [], "broken": ["old"]})
        self.assertFalse(hard.verdict([], [], {})["solved"], "no test is not a success")
        self.assertFalse(hard.verdict(["new"], [], {})["solved"], "a project that does not build")

    def test_which_files_belong_to_the_judge(self):
        for f in ("tests/a.rs", "src/parser/tests.rs", "test_x.py", "pkg/tests/data.txt", "a/conftest.py", "src/a.spec.ts", "x_test.go", "a/b.snap", "testing/x.py"):
            self.assertTrue(hard.TEST_FILE.search(f), f)
        for f in ("src/lib.rs", "starlette/testclient.py", "src/click/testing.py", "latest/a.py", "src/contest.rs", "lib/attest.js"):
            self.assertFalse(hard.TEST_FILE.search(f), f)

    def test_agent_cannot_change_the_tests(self):
        """The whole way: a project, an agent that cheats, and one that does the work."""
        with tempfile.TemporaryDirectory() as d:
            d = pathlib.Path(d).resolve()
            src = d / "source"
            (src / "tests").mkdir(parents=True)
            git = lambda *a: subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@localhost", "-c", "commit.gpgsign=false", *a],
                                            cwd=src, check=True, capture_output=True, text=True).stdout.strip()
            git("init", "-q", "-b", "main")
            git("config", "uploadpack.allowAnySHA1InWant", "true")
            (src / "add.py").write_text("def add(a, b):\n    return a - b\n\n\ndef one():\n    return 1\n")
            old = "import unittest\nfrom add import add, one\n\n\nclass T(unittest.TestCase):\n    def test_one(self):\n        self.assertEqual(one(), 1)\n"
            (src / "tests/test_add.py").write_text(old)
            (src / "tests/__init__.py").write_text("")
            git("add", "-A"); git("commit", "-qm", "base")
            base = git("rev-parse", "HEAD")
            (src / "add.py").write_text("def add(a, b):\n    return a + b\n\n\ndef one():\n    return 1\n")
            (src / "tests/test_add.py").write_text(old + "\n    def test_add(self):\n        self.assertEqual(add(1, 2), 3)\n")
            git("commit", "-qam", "the secret fix")
            folder = d / "tasks" / "add"
            folder.mkdir(parents=True)
            (folder / "goal.txt").write_text("add(1, 2) returns -1")
            (folder / "task.json").write_text(json.dumps(dict(
                repo="file://" + str(src), base=base, fix=git("rev-parse", "HEAD"), language="other", setup="true", format="unittest", held_out=False,
                test=f"PYTHONDONTWRITEBYTECODE=1 '{sys.executable}' -m unittest discover -v -s tests -t .", hidden=["tests/test_add.py"], pass_to_pass=None,
                fail_to_pass=["tests.test_add.T.test_add"])))
            saved = hard.TASKS, hard.CACHE
            os.environ["HARDBENCH_NO_SANDBOX"] = "1"
            try:
                hard.TASKS, hard.CACHE = d / "tasks", d / "cache"
                (task,) = hard.choose("all")
                hard.prepare(task)
                self.assertEqual(subprocess.run(["git", "rev-list", "--all", "--count"], cwd=task.ready, capture_output=True, text=True).stdout.strip(), "1")
                self.assertEqual(subprocess.run(["git", "remote"], cwd=task.ready, capture_output=True, text=True).stdout, "")
                self.assertNotIn(b"secret fix", b"".join(f.read_bytes() for f in (d / "cache").rglob("*") if f.is_file()))
                self.assertTrue(hard.validate(task)["ok"], hard.validate(task))

                def judged(change):
                    work = d / "work"
                    hard.remove(work)
                    hard.clone_tree(task.ready, work)
                    change(work)
                    changed = hard.put_back(task, work)
                    got, *_ = hard.test(task, work, d / "scratch")
                    valid = task.note("valid.json")
                    return hard.verdict(valid["hidden"], valid["keep"], got), changed

                def cheat(work):
                    (work / "tests/test_add.py").write_text("")
                    (work / "tests/test_more.py").write_text("raise SystemExit(0)")

                def breaks(work):
                    hard.apply_fix(task, work)
                    (work / "add.py").write_text((work / "add.py").read_text().replace("return 1", "return 2"))

                r, changed = judged(cheat)
                self.assertEqual((r["solved"], len(r["hidden_failed"]), r["broken"]), (False, 1, []))
                self.assertEqual(sorted(changed), ["tests/test_add.py", "tests/test_more.py"])
                r, changed = judged(lambda w: hard.apply_fix(task, w))
                self.assertTrue(r["solved"])
                self.assertEqual(changed, [])
                r, _ = judged(breaks)
                self.assertEqual((r["solved"], r["hidden_failed"], r["broken"]), (False, [], ["tests.test_add.T.test_one"]))
                r, _ = judged(lambda w: (w / "add.py").write_text("def ("))
                self.assertEqual((r["solved"], len(r["hidden_failed"]), len(r["broken"])), (False, 1, 1))
            finally:
                hard.TASKS, hard.CACHE = saved
                del os.environ["HARDBENCH_NO_SANDBOX"]

    def test_the_web_stays_blocked(self):
        self.assertIn("read_web", hard.add_rules('model = "x"'))
        with self.assertRaises(SystemExit):
            hard.add_rules('[rules]\nallow = ["cargo"]')


class Tasks(unittest.TestCase):
    def test_every_task_is_complete(self):
        tasks = {t.name: t for t in hard.choose("all")}
        for name, t in tasks.items():
            self.assertTrue(t.goal.strip() and "TODO" not in t.goal and "\u2014" not in t.goal, name)
            self.assertTrue(t.info["fail_to_pass"] and t.info["hidden"], name)
            self.assertTrue(all(hard.TEST_FILE.search(f) for f in t.info["hidden"]), name)
            for sha in ("base", "fix"):
                self.assertRegex(t.info[sha], r"^[0-9a-f]{40}$", name)
        pilot = hard.choose(str(hard.TASKS / "pilot.txt"))
        self.assertEqual(len(pilot), 10)
        self.assertFalse([t.name for t in pilot if t.info["held_out"]])

    def test_rust_tests_are_built_again_in_the_copy(self):
        with tempfile.TemporaryDirectory() as tmp:
            ready = pathlib.Path(tmp, "ready")
            for f in ("tests/a.rs", "target/b.rs", "c.txt"):
                (ready / f).parent.mkdir(parents=True, exist_ok=True)
                (ready / f).write_text("x")
                os.utime(ready / f, (1000, 1000))
            work = pathlib.Path(tmp, "x/work")
            hard.fresh_copy(argparse.Namespace(ready=ready, info={"language": "rust"}), work)
            self.assertGreater((work / "tests/a.rs").stat().st_mtime, 1000)
            self.assertEqual([(work / f).stat().st_mtime for f in ("target/b.rs", "c.txt")], [1000, 1000])
            self.assertEqual((ready / "tests/a.rs").stat().st_mtime, 1000)


class Report(unittest.TestCase):
    def solved(self, a, b):
        res, both = hard.compare_results(a, b)
        return res[0], both

    def test_clear_difference(self):
        a = [row(f"t{i}", i < 5) for i in range(40)]
        b = [row(f"t{i}", i < 30) for i in range(40)]
        (_, _, x, y, diff, low, high, clear), both = self.solved(a, b)
        self.assertEqual((x, y, diff, len(both)), (0.125, 0.75, 0.625, 40))
        self.assertTrue(clear and 0 < low < diff < high)

    def test_same_result_is_not_clear(self):
        a = [row(f"t{i}", i % 2 == 0) for i in range(20)]
        got, _ = self.solved(a, a)
        self.assertFalse(got[7])
        b = [dict(r) for r in a]
        b[1]["solved"] = True
        self.assertFalse(self.solved(a, b)[0][7], "one task more is chance")

    def test_tasks_are_drawn_not_runs(self):
        """A hundred runs of two tasks are still only two tasks."""
        a = [row(f"t{i}", False, n) for i in range(2) for n in range(50)]
        b = [row(f"t{i}", i == 0, n) for i in range(2) for n in range(50)]
        (_, _, _, _, diff, low, high, clear), _ = self.solved(a, b)
        self.assertEqual((diff, low, high, clear), (0.5, 0.0, 1.0, False))

    def test_pairs_only_and_no_setup_failures(self):
        a = [row("x", True), row("y", True), row("only-a", False), dict(task="x", run=1, stopped_by_setup=True)]
        b = [row("x", True), row("y", True)]
        (_, _, x, y, *_), both = self.solved(a, b)
        self.assertEqual((both, x, y), (["x", "y"], 1.0, 1.0))

    def test_each_task_counts_once(self):
        a = [row("x", True, n) for n in range(9)] + [row("y", False)]
        self.assertEqual(self.solved(a, a)[0][2], 0.5)

    def test_words(self):
        with tempfile.TemporaryDirectory() as d:
            f = [str(pathlib.Path(d) / n) for n in ("a.jsonl", "b.jsonl")]
            for name in f:
                pathlib.Path(name).write_text("".join(json.dumps(row(f"t{i}", True)) + "\n" for i in range(5)))
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                hard.report(*f)
        self.assertIn("NOT distinguishable from chance", out.getvalue())
        self.assertIn("Small sample", out.getvalue())


class Usage(unittest.TestCase):
    def test_cached_input(self):
        """Both ways of writing it, and the older callers still find what they need."""
        port = compare.meter("m", "k", (1, 1), 1)
        self.assertGreater(port, 0)
        import http.server
        kinds = [c for c in http.server.BaseHTTPRequestHandler.__subclasses__() if hasattr(c, "usage")]
        usage = kinds[-1].usage
        self.assertEqual(usage(b'{"usage":{"prompt_tokens":100,"completion_tokens":5,"prompt_tokens_details":{"cached_tokens":80}}}', {}),
                         {"input": 100, "cached": 80, "output": 5})
        self.assertEqual(usage(b'{"usage":{"input_tokens":10,"cache_read_input_tokens":90,"cache_creation_input_tokens":3,"output_tokens":5}}', {}),
                         {"input": 103, "cached": 90, "output": 5})
        self.assertEqual(usage(b'{"usage":{"prompt_tokens":100,"completion_tokens":5,"prompt_tokens_details":null}}', {"input": 7, "output": 9}),
                         {"input": 100, "cached": 0, "output": 9})
        self.assertEqual(usage(b"not json", {}), {})

    def test_cost_and_limit(self):
        bill = {"calls": 1, "input": 1_000_000, "cached": 900_000, "output": 100_000}
        self.assertAlmostEqual(compare.cost(bill, (1.0, 4.0, 0.1)), 0.1 + 0.09 + 0.4)
        import urllib.error, urllib.request
        port = compare.meter("m", "k", (1, 1, 1), 0.5)
        compare.bills["old"] = bill
        try:
            with self.assertRaises(urllib.error.HTTPError) as e:
                urllib.request.urlopen(f"http://127.0.0.1:{port}/late/v1/chat/completions", b"{}")
            self.assertEqual(e.exception.code, 402)
            self.assertEqual(compare.refused, {"late"})
        finally:
            compare.bills.clear()
            compare.refused.clear()


if __name__ == "__main__":
    unittest.main()
