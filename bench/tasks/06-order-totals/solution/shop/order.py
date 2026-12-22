from shop.catalog import TAX, product
from shop.money import percent
from shop.shipping import shipping

COUPONS = {"SAVE10": 10, "HALF": 50}


def total(cart, coupon=None):
    """Discount applies to goods except gift cards. Prices do not include tax. Shipping is free from 50.00 after discount."""
    if coupon is not None and coupon not in COUPONS:
        raise ValueError("unknown coupon")
    off = COUPONS.get(coupon, 0)
    goods = tax = 0
    for sku, count in cart.lines.items():
        item = product(sku)
        price = item["price"] * count
        if sku != "gift-card":
            price -= percent(price, off)
        goods += price
        tax += percent(price, TAX[item["tax"]])
    ship = 0 if goods >= 5000 else shipping(cart.weight())
    return {"goods": goods, "tax": tax, "shipping": ship, "total": goods + tax + ship}
