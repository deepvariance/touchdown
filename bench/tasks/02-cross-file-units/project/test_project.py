import unittest
from app.clock import add_minutes
from app.config import SESSION_TTL
from app.session import Session


class T(unittest.TestCase):
    def test_expiry(self):
        s = Session("ana", 1000)
        self.assertTrue(s.active(1000 + 1799))
        self.assertFalse(s.active(1000 + 1800))

    def test_helpers_keep_their_meaning(self):
        self.assertEqual(add_minutes(0, 2), 120)
        self.assertEqual(SESSION_TTL, 1800)
