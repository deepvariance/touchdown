from app.clock import add_minutes
from app.config import SESSION_TTL


class Session:
    def __init__(self, user, now):
        self.user = user
        self.expires = add_minutes(now, SESSION_TTL)

    def active(self, now):
        return now <= self.expires
