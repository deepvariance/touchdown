from shop.catalog import product


class Cart:
    def __init__(self):
        self.lines = {}

    def add(self, sku, count=1):
        product(sku)
        self.lines[sku] = count

    def subtotal(self):
        return sum(product(s)["price"] * n for s, n in self.lines.items())

    def weight(self):
        return sum(product(s)["weight"] for s, n in self.lines.items())
