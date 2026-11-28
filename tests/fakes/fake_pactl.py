"""Fake pactl for the Spotify device tests: null sinks are only remembered, never created.
argv: log file, then pactl's own arguments. A file "<log>.fail" makes every command fail."""
import json, os, sys

LOG, ARGS = sys.argv[1], sys.argv[2:]
STATE = LOG + ".state"


def load():
    try:
        return json.load(open(STATE))
    except Exception:
        return {"next": 17, "modules": {}}


st = load()
with open(LOG, "a") as f:
    f.write(json.dumps(ARGS) + "\n")
if os.path.exists(LOG + ".fail"):
    print("Connection failure: Connection refused", file=sys.stderr)
    sys.exit(1)
if ARGS[:2] == ["load-module", "module-null-sink"]:
    idx = st["next"]
    st["next"] += 1
    st["modules"][str(idx)] = " ".join(ARGS[2:])
    print(idx)
elif ARGS[:1] == ["unload-module"]:
    if st["modules"].pop(ARGS[1], None) is None:
        print("Failure: No such entity", file=sys.stderr)
        sys.exit(1)
elif ARGS[:3] == ["list", "short", "modules"]:
    for idx, args in st["modules"].items():
        print(f"{idx}\tmodule-null-sink\t{args}")
else:
    print(f"fake pactl: unsupported {ARGS}", file=sys.stderr)
    sys.exit(1)
json.dump(st, open(STATE, "w"))
