import unittest
from cache import Cache


class CacheTest(unittest.TestCase):
    def setUp(self):
        self.now = 0
        self.c = Cache(2, ttl=10, clock=lambda: self.now)

    def test_reading_keeps_an_item(self):
        self.c.set("a", 1); self.c.set("b", 2)
        self.c.get("a"); self.c.set("c", 3)
        self.assertEqual((self.c.get("a"), self.c.get("b"), self.c.get("c")), (1, None, 3))

    def test_updating_does_not_evict(self):
        self.c.set("a", 1); self.c.set("b", 2); self.c.set("b", 3)
        self.assertEqual((self.c.get("a"), self.c.get("b")), (1, 3))

    def test_updating_counts_as_use(self):
        self.c.set("a", 1); self.c.set("b", 2); self.c.set("a", 9); self.c.set("c", 3)
        self.assertEqual((self.c.get("a"), self.c.get("b")), (9, None))

    def test_expiry(self):
        self.c.set("a", None); self.now = 9
        self.assertIsNone(self.c.get("a", "gone"))
        self.now = 10
        self.assertEqual(self.c.get("a", "gone"), "gone")

    def test_reading_does_not_extend_life(self):
        self.c.set("a", 1); self.now = 9; self.c.get("a"); self.now = 11
        self.assertIsNone(self.c.get("a"))

    def test_expired_items_leave_before_live_ones(self):
        self.c.set("a", 1); self.now = 5; self.c.set("b", 2); self.c.get("a"); self.now = 11
        self.c.set("c", 3)
        self.assertEqual((self.c.get("b"), self.c.get("c"), len(self.c)), (2, 3, 2))


if __name__ == "__main__":
    unittest.main()
