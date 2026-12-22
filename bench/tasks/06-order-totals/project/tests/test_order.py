import unittest
from shop.cart import Cart
from shop.money import percent
from shop.order import total
from shop.shipping import shipping


def cart(**lines):
    c = Cart()
    for sku, n in lines.items():
        c.add(sku.replace("_", "-"), n)
    return c


class OrderTest(unittest.TestCase):
    def test_rounding(self):
        self.assertEqual(percent(150, 1), 2)
        self.assertEqual(percent(149, 1), 1)

    def test_adding_twice_adds_up(self):
        c = Cart(); c.add("tea"); c.add("tea", 2)
        self.assertEqual(c.lines["tea"], 3)

    def test_weight_counts_every_piece(self):
        self.assertEqual(cart(tea=3, mug=1).weight(), 650)

    def test_shipping_limits_are_included(self):
        self.assertEqual([shipping(0), shipping(1), shipping(500), shipping(501), shipping(10000)], [0, 390, 390, 590, 990])

    def test_simple_order(self):
        self.assertEqual(total(cart(mug=1)), {"goods": 1250, "tax": 238, "shipping": 390, "total": 1878})

    def test_tax_is_on_the_discounted_price(self):
        self.assertEqual(total(cart(mug=2), "HALF"), {"goods": 1250, "tax": 238, "shipping": 590, "total": 2078})

    def test_gift_cards_have_no_discount(self):
        self.assertEqual(total(cart(gift_card=1, mug=2), "HALF")["goods"], 3750)

    def test_free_shipping_after_discount(self):
        self.assertEqual(total(cart(mug=4))["shipping"], 0)
        self.assertEqual(total(cart(mug=4), "SAVE10")["shipping"], 590)

    def test_unknown_coupon(self):
        with self.assertRaises(ValueError):
            total(cart(mug=1), "NOPE")


if __name__ == "__main__":
    unittest.main()
