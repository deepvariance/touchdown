import app.db as database

LOOKUPS = {"user": database.load_user}


def lookup(kind, key):
    return LOOKUPS[kind](key)
