from app.db import load_user


def login(user_id):
    user = load_user(user_id, active_only=True)
    return f"Welcome {user['name']}"
