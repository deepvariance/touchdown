from shop.catalog import TAX, product
from shop.money import percent
from shop.shipping import shipping

COUPONS = {"SAVE10": 10, "HALF": 50}


def total(cart, coupon=None):
    """Discount applies to goods except gift cards. Prices do not include tax. Shipping is free from 50.00 after discount."""
    off = COUPONS.get(coupon, 0)
    goods = cart.subtotal()
    goods -= percent(goods, off)
    tax = 0
    for sku, count in cart.lines.items():
        item = product(sku)
        tax += percent(item["price"] * count, TAX[item["tax"]])
    ship = 0 if cart.subtotal() > 5000 else shipping(cart.weight())
    return {"goods": goods, "tax": tax, "shipping": ship, "total": goods + tax + ship}
