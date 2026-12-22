import re

PATTERN = re.compile(r"\s*(\d+(?:\.\d+)?|\*\*|[-+*/()])")


def tokens(text):
    out, at = [], 0
    text = text.rstrip()
    while at < len(text):
        m = PATTERN.match(text, at)
        if not m:
            raise ValueError(f"unexpected character at {at}")
        out.append(m.group(1))
        at = m.end()
    return out
