#!/usr/bin/env python3
"""A fake `busctl --user --json=short …` for the bridge's MPRIS reader. It answers ListNames,
the player properties (PlaybackStatus Metadata Position) and Identity from the JSON file in
HEARTH_FAKE_MPRIS: {"players": [{"name", "identity", "status", "title", "artist": [..],
"album", "length_us", "position_us" or "started_at", "art"}]}. No real session bus is touched."""
import time, json, os, sys

args = [a for a in sys.argv[1:] if not a.startswith("--")]
try:
    state = json.load(open(os.environ["HEARTH_FAKE_MPRIS"]))
except Exception:
    state = {"players": []}
players = {p["name"]: p for p in state.get("players", [])}
out = lambda v: print(json.dumps(v, separators=(",", ":")))

if args[:1] == ["call"] and args[-1] == "ListNames":
    out({"type": "as", "data": [["org.freedesktop.DBus", ":1.7"] + list(players)]})
elif args[:1] == ["get-property"]:
    name, iface, props = args[1], args[3], args[4:]
    p = players.get(name)
    if p is None:
        sys.exit(1)
    if iface == "org.mpris.MediaPlayer2":
        out({"type": "s", "data": p.get("identity", "")})
    else:
        for prop in props:
            if prop == "PlaybackStatus":
                out({"type": "s", "data": p.get("status", "Stopped")})
            elif prop == "Metadata":
                md = {}
                if p.get("title"):
                    md["xesam:title"] = {"type": "s", "data": p["title"]}
                if p.get("artist"):
                    md["xesam:artist"] = {"type": "as", "data": p["artist"]}
                if p.get("album"):
                    md["xesam:album"] = {"type": "s", "data": p["album"]}
                if p.get("length_us"):
                    md["mpris:length"] = {"type": "t", "data": p["length_us"]}
                if p.get("art"):
                    md["mpris:artUrl"] = {"type": "s", "data": p["art"]}
                out({"type": "a{sv}", "data": md})
            elif prop == "Position":
                # "started_at" (epoch seconds): the position runs like a real player's
                pos = int((time.time() - p["started_at"]) * 1e6) if "started_at" in p else p.get("position_us", 0)
                out({"type": "x", "data": max(0, pos)})
else:
    sys.exit(1)
