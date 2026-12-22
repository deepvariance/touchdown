import unittest
from app.admin import lookup
from app.db import fetch_user
from app.report import names


class AppTest(unittest.TestCase):
    def test_fetch(self):
        self.assertEqual(fetch_user(1)["name"], "Ana")

    def test_report_includes_inactive(self):
        self.assertEqual(names([1, 2]), ["Ana", "Bo"])

    def test_admin(self):
        self.assertEqual(lookup("user", 2)["name"], "Bo")
