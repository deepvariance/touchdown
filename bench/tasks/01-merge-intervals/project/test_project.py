import unittest
from merge import merge


class T(unittest.TestCase):
    def test_nested(self):
        self.assertEqual(merge([[1, 4], [2, 3]]), [[1, 4]])

    def test_touching(self):
        self.assertEqual(merge([[1, 2], [2, 3]]), [[1, 3]])

    def test_input_is_not_changed(self):
        data = [[5, 6], [1, 5]]
        self.assertEqual(merge(data), [[1, 6]])
        self.assertEqual(data, [[5, 6], [1, 5]])
