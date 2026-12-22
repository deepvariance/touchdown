import json
import pathlib
import sys

call = json.load(sys.stdin)
path = pathlib.Path(call["project"]) / call["arguments"]["path"]
print(len(path.read_text().split()), "words")
