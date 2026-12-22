import inspect
import pathlib
import unittest
from app import db
from app.admin import lookup
from app.login import login
from app.report import names


class HiddenTest(unittest.TestCase):
    def test_everything(self):
        self.assertFalse(hasattr(db, "fetch_user"))
        self.assertEqual(names([1, 2]), ["Ana", "Bo"])
        self.assertEqual(lookup("user", 2)["name"], "Bo")
        self.assertEqual(login(1), "Welcome Ana")
        self.assertRaises(LookupError, login, 2)
        self.assertRaises(LookupError, login, 3)
        kind = inspect.signature(db.load_user).parameters["active_only"].kind
        self.assertEqual(kind, inspect.Parameter.KEYWORD_ONLY)
        for f in pathlib.Path("app").glob("*.py"):
            self.assertNotIn("fetch_user", f.read_text())
