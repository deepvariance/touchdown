import unittest
from wrap import wrap


class T(unittest.TestCase):
    def test_basic(self):
        self.assertEqual(wrap("one two three four", 7), ["one two", "three", "four"])

    def test_exact_width(self):
        self.assertEqual(wrap("ab cd ef", 2), ["ab", "cd", "ef"])

    def test_long_word(self):
        self.assertEqual(wrap("unbelievable", 4), ["unbe", "liev", "able"])

    def test_long_word_after_line(self):
        self.assertEqual(wrap("hi unbelievable ok", 4), ["hi", "unbe", "liev", "able", "ok"])

    def test_empty(self):
        self.assertEqual(wrap("", 5), [])


if __name__ == "__main__":
    unittest.main()
