"""Audio analysis: background worker, waveform endpoint, loudness in track details, measured
ReplayGain for files without tags (signal path "(measured)"). Library basic + info (10 tracks:
sine tones at about -18 dBFS peak; Muse has ReplayGain tags)."""
import json, os, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def api(path, body=None, method=None):
    r = urllib.request.Request(B + path, data=json.dumps(body).encode() if body is not None else None,
                               method=method or ("POST" if body is not None else "GET"), headers={"content-type": "application/json"})
    with urllib.request.urlopen(r, timeout=10) as res:
        t = res.read()
        return json.loads(t) if t else None


def raw(path, headers=None):
    try:
        res = urllib.request.urlopen(urllib.request.Request(B + path, headers=headers or {}), timeout=10)
        return res.status, res.read(), res.headers
    except urllib.error.HTTPError as e:
        return e.code, b"", e.headers


def wait(fn, t=60):
    end = time.time() + t
    while time.time() < end:
        v = fn()
        if v:
            return v
        time.sleep(0.5)
    return fn()


p = wait(lambda: (lambda a: a if a and a["total"] == 10 and a["analysed"] == 10 else None)(api("/api/status").get("analysis")), 90)
check("worker analyses the whole library", p is not None, api("/api/status").get("analysis"))

A = {a["title"]: a for a in api("/api/albums")}
tracks = lambda album: api(f"/api/albums/{A[album]['id']}")["tracks"]
fl = tracks("First Light")[0]
code, body, hdr = raw(f"/api/tracks/{fl['id']}/waveform")
check("waveform: 2001 bytes, version 2", code == 200 and len(body) == 2001 and body[0] == 2, (code, len(body)))
mid = sorted(body[1:1001])[500]
check("waveform level matches a -18 dBFS tone (RMS -21 dB)", abs(mid - 166) <= 8, mid)  # (60-21)/60*255
code2, _, _ = raw(f"/api/tracks/{fl['id']}/waveform", {"If-None-Match": hdr["ETag"]})
check("cached by ETag (304)", code2 == 304, code2)

d = api(f"/api/tracks/{fl['id']}/details")["analysis"]
check("loudness of a -18 dBFS mono tone (about -21.8 LUFS)", d and -22.6 < d["lufs"] < -21.0, d)
check("peaks", d and abs(d["peak_db"] - -18.1) < 0.3 and d["true_peak_db"] >= d["peak_db"], d)
check("album loudness", d and d["album_lufs"] is not None)
check("sound starts at once, ends at the track end", d and d["silence_start_ms"] < 20 and abs(d["silence_end_ms"] - 4000) < 30, d)

mp3 = tracks("Compressed")[0]
t = api(f"/api/tracks/{mp3['id']}")
rg = t.get("replaygain")
check("untagged MP3: measured ReplayGain", t.get("rg_measured") is True and rg and rg[0] is not None and rg[2] is not None, t)
m = api(f"/api/tracks/{mp3['id']}/details")["analysis"]
check("measured gain = -18 LUFS - loudness", abs(rg[0] - (-18.0 - m["lufs"])) < 0.15, (rg, m))
muse = api(f"/api/tracks/{tracks('Origin of Symmetry')[0]['id']}")
check("tagged file keeps its tags", not muse.get("rg_measured") and abs(muse["replaygain"][0] - -7.1) < 0.01, muse.get("replaygain"))

# playing with ReplayGain on: the signal path says "(measured)"
api("/api/settings/playback", {"replaygain": {"mode": "track", "preamp_db": 0}}, "PUT")
zone = api("/api/zones")[0]["id"]
api(f"/api/zones/{zone}/queue", {"album_id": A["Compressed"]["id"], "mode": "replace"})
def rg_step():
    p = api(f"/api/zones/{zone}").get("signal_path") or {}
    return next((s for s in p.get("source", []) if s["kind"] == "replaygain"), None)
s = wait(rg_step, 8)
check("signal path: ReplayGain (measured)", s and s["label"].endswith("(measured)") and "no ReplayGain tags" in s["detail"], s)
api(f"/api/zones/{zone}/control", {"action": "stop"})
api("/api/settings/playback", {"replaygain": {"mode": "off", "preamp_db": 0}}, "PUT")
check("unknown track: 404", raw("/api/tracks/999999/waveform")[0] == 404)
print(json.dumps({"ok": ok, "fail": fail}))
