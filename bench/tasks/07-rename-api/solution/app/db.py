USERS = {1: {"name": "Ana", "active": True}, 2: {"name": "Bo", "active": False}}


def load_user(user_id, *, active_only=False):
    if user_id not in USERS or active_only and not USERS[user_id]["active"]:
        raise LookupError(user_id)
    return USERS[user_id]
