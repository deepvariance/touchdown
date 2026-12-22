from app import db


def names(ids):
    return [db.fetch_user(i)["name"] for i in ids]
