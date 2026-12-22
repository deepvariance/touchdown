from app import db


def names(ids):
    return [db.load_user(i)["name"] for i in ids]
