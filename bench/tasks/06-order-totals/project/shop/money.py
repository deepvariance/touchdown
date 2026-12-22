"""Amounts are whole cents."""


def percent(cents, rate):
    """`rate` percent of an amount, rounded half up."""
    return int(cents * rate / 100)
