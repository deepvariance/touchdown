from calc.tokens import tokens


def evaluate(text):
    left = tokens(text)

    def peek():
        return left[0] if left else None

    def atom():
        t = left.pop(0) if left else None
        if t == "(":
            v = total()
            if peek() != ")":
                raise ValueError("missing )")
            left.pop(0)
            return v
        if t is None or not t[0].isdigit():
            raise ValueError(f"unexpected {t}")
        return float(t)

    def power():
        base = atom()
        if peek() == "**":
            left.pop(0)
            return base ** unary()
        return base

    def unary():
        if peek() == "-":
            left.pop(0)
            return -unary()
        return power()

    def product():
        v = unary()
        while peek() in ("*", "/"):
            v = v * unary() if left.pop(0) == "*" else v / unary()
        return v

    def total():
        v = product()
        while peek() in ("+", "-"):
            v = v + product() if left.pop(0) == "+" else v - product()
        return v

    v = total()
    if left:
        raise ValueError(f"unexpected {left[0]}")
    return v
