"""Metadata plan phase 5: own EQ presets. Create, list (by name), rename, update the curve,
delete; names are 1–60 characters, unique (ignoring case) and can't be a built-in name; curves are
checked like a speaker's EQ (at most 10 bands, values clamped)."""
import json, os, sys, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def j(method, path, body=None):
    data = json.dumps(body).encode() if body is not None else None
    r = urllib.request.Request(B + path, method=method, data=data, headers={"content-type": "application/json"} if data else {})
    try:
        with urllib.request.urlopen(r, timeout=15) as res:
            raw = res.read()
            return res.status, json.loads(raw) if raw else None
    except urllib.error.HTTPError as e:
        raw = e.read()
        try:
            return e.code, json.loads(raw)
        except ValueError:
            return e.code, raw.decode(errors="replace")


def band(kind, freq, gain=0.0, q=0.7):
    return {"kind": kind, "freq": freq, "gain_db": gain, "q": q, "enabled": True}


warm = {"enabled": True, "preamp_db": 0, "auto_preamp": True, "bands": [band("low_shelf", 120, 3), band("peak", 3000, -2, 1.2)]}

st, lst = j("GET", "/api/eq/presets")
check("no presets to start with", st == 200 and lst == [], lst)
st, p = j("POST", "/api/eq/presets", {"name": "  Living room evening ", "eq": warm})
check("a preset created (name trimmed)", st == 200 and p["id"] and p["name"] == "Living room evening" and p["eq"]["bands"] == warm["bands"], p)
st, p2 = j("POST", "/api/eq/presets", {"name": "Air", "eq": {**warm, "bands": [band("high_shelf", 9000, 4)]}})
st, lst = j("GET", "/api/eq/presets")
check("listed by name", [x["name"] for x in lst] == ["Air", "Living room evening"], lst)

for why, body in [("an empty name", {"name": " ", "eq": warm}), ("a name over 60 characters", {"name": "x" * 61, "eq": warm}),
                  ("the same name in other case", {"name": "AIR", "eq": warm}), ("a built-in name", {"name": "warm", "eq": warm}),
                  ("more than 10 bands", {"name": "Many", "eq": {**warm, "bands": [band("peak", 100 * (i + 1)) for i in range(11)]}}),
                  ("no curve", {"name": "Nothing"}), ("a preamp of 40 dB", {"name": "Loud", "eq": {**warm, "preamp_db": 40}})]:
    st, r = j("POST", "/api/eq/presets", body)
    check(f"refused: {why}", st == 400, (st, r))
st, p3 = j("POST", "/api/eq/presets", {"name": "Wild", "eq": {**warm, "bands": [band("peak", 99999, 50, 99)]}})
check("values outside the ranges are clamped (24 kHz, +24 dB, Q 18)", st == 200 and p3["eq"]["bands"][0] == band("peak", 24000, 24, 18), p3)

st, r = j("PATCH", f"/api/eq/presets/{p['id']}", {"name": "Evening"})
check("renamed", st == 200 and r["name"] == "Evening" and r["eq"]["bands"] == warm["bands"], r)
st, r = j("PATCH", f"/api/eq/presets/{p['id']}", {"name": "air"})
check("…not to another preset's name", st == 400, (st, r))
new_curve = {**warm, "bands": [band("low_shelf", 80, -4)], "auto_preamp": False, "preamp_db": -2}
st, r = j("PATCH", f"/api/eq/presets/{p['id']}", {"eq": new_curve})
check("its curve updated", st == 200 and r["eq"]["bands"] == new_curve["bands"] and r["eq"]["preamp_db"] == -2 and r["name"] == "Evening", r)
st, r = j("GET", f"/api/eq/presets/{p['id']}")
check("…read back", st == 200 and r["eq"]["auto_preamp"] is False, r)
st, r = j("PATCH", "/api/eq/presets/99999", {"name": "x"})
check("an unknown preset: 404", st == 404, st)

st, _ = j("DELETE", f"/api/eq/presets/{p3['id']}")
st2, _ = j("DELETE", f"/api/eq/presets/{p3['id']}")
check("deleted; again: 404", st == 204 and st2 == 404, (st, st2))
st, lst = j("GET", "/api/eq/presets")
check("two left", [x["name"] for x in lst] == ["Air", "Evening"], lst)

print(json.dumps({"failures": fail, "ok": ok}, separators=(",", ":")))
