USERS = {1: {"name": "Ana", "active": True}, 2: {"name": "Bo", "active": False}}


def fetch_user(user_id):
    if user_id not in USERS:
        raise LookupError(user_id)
    return USERS[user_id]
