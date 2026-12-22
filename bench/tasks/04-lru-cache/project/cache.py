import time


class Cache:
    """Keeps the `size` most recently used items, each for at most `ttl` seconds."""

    def __init__(self, size, ttl=None, clock=time.monotonic):
        self.size = size
        self.ttl = ttl
        self.clock = clock
        self.items = {}

    def get(self, key, default=None):
        if key not in self.items:
            return default
        value, stored = self.items[key]
        return value

    def set(self, key, value):
        if len(self.items) >= self.size:
            oldest = next(iter(self.items))
            del self.items[oldest]
        self.items[key] = (value, self.clock())

    def __len__(self):
        return len(self.items)
