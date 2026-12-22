"""Amounts are whole cents."""


def percent(cents, rate):
    """`rate` percent of an amount, rounded half up."""
    return (cents * rate + 50) // 100
