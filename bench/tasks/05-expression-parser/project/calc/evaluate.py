from calc.tokens import tokens


def evaluate(text):
    left = tokens(text)

    def number():
        return float(left.pop(0))

    def product():
        value = number()
        while left and left[0] in "*/":
            if left.pop(0) == "*":
                value *= number()
            else:
                value /= number()
        return value

    value = product()
    while left:
        if left.pop(0) == "+":
            value += product()
        else:
            value -= product()
    return value
