import unittest
from csvlite import parse_line


class T(unittest.TestCase):
    def test_plain(self):
        self.assertEqual(parse_line("a,b,,c"), ["a", "b", "", "c"])

    def test_quotes(self):
        self.assertEqual(parse_line('a,"b,c",d'), ["a", "b,c", "d"])
        self.assertEqual(parse_line('"say ""hi""",x'), ['say "hi"', "x"])
        self.assertEqual(parse_line('"",x'), ["", "x"])

    def test_unclosed(self):
        with self.assertRaises(ValueError):
            parse_line('a,"b')
