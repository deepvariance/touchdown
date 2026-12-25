"""python3 bench/test_compare.py: the judge, without a model and without cost."""
import pathlib, sys, tempfile, unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import compare


class Judge(unittest.TestCase):
    def judged(self, code, patience=20):
        with tempfile.TemporaryDirectory() as tmp:
            task, work = pathlib.Path(tmp, "task"), pathlib.Path(tmp, "work")
            (task / "project").mkdir(parents=True)
            work.mkdir()
            (task / "project/test_it.py").write_text(
                "import unittest, it\nclass T(unittest.TestCase):\n    def test(self): self.assertEqual(it.f(), 1)\n")
            (work / "test_it.py").write_text("")  # an agent that empties the tests gains nothing
            (work / "it.py").write_text(code)
            return compare.judge(task, work, patience)

    def test_right_and_wrong(self):
        self.assertTrue(self.judged("def f(): return 1\n"))
        self.assertFalse(self.judged("def f(): return 2\n"))

    def test_code_that_never_ends_is_not_solved(self):
        self.assertFalse(self.judged("def f():\n    while True: pass\n", patience=2))


if __name__ == "__main__":
    unittest.main()
