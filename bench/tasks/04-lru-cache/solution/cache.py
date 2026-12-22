import time


class Cache:
    """Keeps the `size` most recently used items, each for at most `ttl` seconds."""

    def __init__(self, size, ttl=None, clock=time.monotonic):
        self.size = size
        self.ttl = ttl
        self.clock = clock
        self.items = {}

    def _drop_expired(self):
        if self.ttl is not None:
            now = self.clock()
            for k in [k for k, (_, t) in self.items.items() if now - t >= self.ttl]:
                del self.items[k]

    def get(self, key, default=None):
        self._drop_expired()
        if key not in self.items:
            return default
        self.items[key] = self.items.pop(key)
        return self.items[key][0]

    def set(self, key, value):
        self._drop_expired()
        self.items.pop(key, None)
        while len(self.items) >= self.size:
            del self.items[next(iter(self.items))]
        self.items[key] = (value, self.clock())

    def __len__(self):
        self._drop_expired()
        return len(self.items)
