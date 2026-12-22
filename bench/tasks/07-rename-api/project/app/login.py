from app.db import fetch_user


def login(user_id):
    user = fetch_user(user_id)
    return f"Welcome {user['name']}"
