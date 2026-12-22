import app.db as database

LOOKUPS = {"user": database.fetch_user}


def lookup(kind, key):
    return LOOKUPS[kind](key)
