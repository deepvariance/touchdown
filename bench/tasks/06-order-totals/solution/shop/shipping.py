RATES = [(500, 390), (2000, 590), (10000, 990)]


def shipping(weight):
    """Price by weight in grams; nothing to ship costs nothing."""
    if weight == 0:
        return 0
    for limit, price in RATES:
        if weight <= limit:
            return price
    raise ValueError("too heavy")
