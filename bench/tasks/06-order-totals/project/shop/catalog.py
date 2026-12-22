PRODUCTS = {
    "tea": {"price": 499, "tax": "reduced", "weight": 100},
    "mug": {"price": 1250, "tax": "normal", "weight": 350},
    "book": {"price": 1999, "tax": "reduced", "weight": 600},
    "gift-card": {"price": 2500, "tax": "none", "weight": 0},
}
TAX = {"normal": 19, "reduced": 7, "none": 0}


def product(sku):
    return PRODUCTS[sku]
