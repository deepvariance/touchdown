import unittest
from calc import evaluate


class CalcTest(unittest.TestCase):
    def check(self, text, want):
        self.assertAlmostEqual(evaluate(text), want, msg=text)

    def test_basics(self):
        self.check("1 + 2 * 3 - 4 / 2", 5)

    def test_parentheses(self):
        self.check("(1 + 2) * (3 - 4)", -3)
        self.check("((2))", 2)

    def test_unary_minus(self):
        self.check("-3 + 5", 2)
        self.check("2 * -3", -6)
        self.check("--4", 4)
        self.check("-(1 + 2)", -3)

    def test_power(self):
        self.check("2 ** 3 ** 2", 512)
        self.check("-2 ** 2", -4)
        self.check("2 ** -1", 0.5)
        self.check("3 * 2 ** 2", 12)

    def test_errors(self):
        for bad in ["", "1 +", "(1", "1)", "1 2", "2 * * 3", "a"]:
            with self.assertRaises(ValueError, msg=bad):
                evaluate(bad)


if __name__ == "__main__":
    unittest.main()
