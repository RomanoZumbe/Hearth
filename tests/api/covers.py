"""Metadata plan phase 1: custom album covers. Upload (JPEG/PNG/WebP, at most 10 MB), restore,
cache versions; the online search over fake sources (Cover Art Archive via MusicBrainz, iTunes,
Deezer, Discogs with a token): only the search words are sent, thumbnails come through the server,
a picked result is downloaded and checked by the server, a failing source doesn't spoil the rest,
the Discogs token is never sent back. A custom cover survives a rescan.
argv: fake-source log file."""
import json, os, struct, sys, time, urllib.error, urllib.request, zlib

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
LOG = sys.argv[1]
FAKE = "http://127.0.0.1:18610"
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def call(method, path, body=None, data=None, headers=None):
    hd = dict(headers or {})
    if body is not None:
        data, hd["content-type"] = json.dumps(body).encode(), "application/json"
    r = urllib.request.Request(B + path, method=method, data=data, headers=hd)
    try:
        with urllib.request.urlopen(r, timeout=30) as res:
            return res.status, res.headers, res.read()
    except urllib.error.HTTPError as e:
        return e.code, e.headers, e.read()


def j(method, path, body=None):
    st, _, raw = call(method, path, body)
    try:
        return st, json.loads(raw) if raw else None
    except ValueError:
        return st, raw.decode(errors="replace")


def png(name, size=8):
    h = zlib.crc32(name.encode())
    rgb = bytes([h & 255, (h >> 8) & 255, (h >> 16) & 255])

    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    raw = b"".join(b"\x00" + rgb * size for _ in range(size))
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")


def log():
    with open(LOG) as f:
        return [json.loads(l) for l in f if l.strip()]


def art(aid, v=None):
    st, hd, raw = call("GET", f"/api/albums/{aid}/art" + (f"?v={v}" if v else ""))
    return st, raw


st, albums = j("GET", "/api/albums")
alb = next(a for a in albums if a["title"] == "First Light")
other = next(a for a in albums if a["title"] == "Compressed")
aid = alb["id"]
st, orig = art(aid)
st, d = j("GET", f"/api/albums/{aid}")
check("an album starts without an own cover", d["cover"]["custom"] is False and d["cover"]["v"] is None, d.get("cover"))
st, vers = j("GET", "/api/covers/versions")
check("…no cover versions yet", st == 200 and vers == {}, vers)

# upload
pic = png("uploaded", 16)
st, _, raw = call("PUT", f"/api/albums/{aid}/cover", data=pic, headers={"content-type": "image/png"})
r = json.loads(raw) if st == 200 else {}
v1 = r.get("v")
check("a cover uploaded", st == 200 and v1, (st, raw[:200]))
st, got = art(aid, v1)
check("…served as the album's art", st == 200 and got == pic)
st, d = j("GET", f"/api/albums/{aid}")
check("…the album knows: own cover, from an upload, its version", d["cover"] == {"custom": True, "source": "upload", "v": v1} and d["online_art"] is False, d["cover"])
st, vers = j("GET", "/api/covers/versions")
check("…listed in the cover versions", vers.get(str(aid)) == v1, vers)
st, _, _ = call("PUT", f"/api/albums/{aid}/cover", data=b"GIF89a" + b"\x00" * 40)
check("a GIF is refused", st == 400, st)
st, _, _ = call("PUT", f"/api/albums/{aid}/cover", data=b"\xff\xd8\xff\xe0" + b"\x00" * (10 * 1024 * 1024 + 1))
check("a cover over 10 MB is refused", st in (400, 413), st)
st, got = art(aid)
check("…the uploaded one stays", got == pic)

# the sources
st, src = j("GET", "/api/covers/sources")
check("four sources; Discogs needs a token", [s["id"] for s in src] == ["caa", "itunes", "deezer", "discogs"] and [s["available"] for s in src] == [True, True, True, False], src)

# search (filled in with the album's artist and title by default)
open(LOG, "w").close()
st, res = j("GET", f"/api/albums/{aid}/cover/search")
check("search: results from the Cover Art Archive, iTunes and Deezer", st == 200 and sorted({c["source"] for c in res["results"]}) == ["caa", "deezer", "itunes"] and len(res["results"]) == 6 and not res["errors"], res)
reqs = log()
check("…Discogs isn't asked without a token", not any(r["path"].startswith("/discogs") for r in reqs), reqs)
mb = [r for r in reqs if r["path"] == "/mb/release-group/"]
check("…MusicBrainz searched for the album and its artist", mb and 'releasegroup:"First Light"' in mb[0]["query"].get("query", "") and 'artist:"Test Band"' in mb[0]["query"]["query"], mb)
it = [r for r in reqs if r["path"] == "/itunes/search"]
check("…iTunes got only the search words", it and it[0]["query"].get("term") == "Test Band First Light" and set(it[0]["query"]) == {"term", "media", "entity", "limit"}, it)
check("…with Hearth's User-Agent", all(r["ua"] and r["ua"].startswith("Hearth/") for r in reqs), {r["ua"] for r in reqs})
c0 = res["results"][0]
check("…results carry title, artist, size and a thumbnail address on this server", c0["title"] and c0["artist"] and c0["size"] and c0["thumb"].startswith(f"/api/covers/search/{res['token']}/0/thumb") and "full" not in c0, c0)
st, hd, raw = call("GET", c0["thumb"])
check("…the thumbnail comes through the server", st == 200 and raw[:4] == b"\x89PNG", (st, raw[:20]))
st, res2 = j("GET", f"/api/albums/{aid}/cover/search?artist=Someone&album=Else&sources=itunes")
check("search with own words and one source", st == 200 and {c["source"] for c in res2["results"]} == {"itunes"} and log()[-1]["query"].get("term") == "Someone Else", res2)

# pick a result
itn = next(c for c in res["results"] if c["source"] == "itunes")
st, r = j("POST", f"/api/albums/{aid}/cover/pick", {"token": res["token"], "n": itn["n"]})
v2 = (r or {}).get("v") if isinstance(r, dict) else None
check("an iTunes result picked", st == 200 and v2 and v2 > v1, (st, r))
check("…the server fetched its full size (3000 px address)", any(x["path"] == "/img/itunes1-3000x3000bb.png" for x in log()), [x["path"] for x in log()][-4:])
st, got = art(aid, v2)
check("…it's the album's cover now, from iTunes", got == png("itunes1-3000x3000bb.png") and j("GET", f"/api/albums/{aid}")[1]["cover"]["source"] == "itunes")
st, r = j("POST", f"/api/albums/{aid}/cover/pick", {"token": "nope", "n": 0})
check("an unknown search result is refused", st == 400 and "expired" in str(r), (st, r))
st, rg = j("GET", f"/api/albums/{aid}/cover/search?album=Gif&sources=itunes")
st, r = j("POST", f"/api/albums/{aid}/cover/pick", {"token": rg["token"], "n": 0})
check("a result that turns out to be a GIF is refused", st == 400 and "JPEG, PNG or WebP" in str(r), (st, r))
st, rh = j("GET", f"/api/albums/{aid}/cover/search?album=Huge&sources=itunes")
st, r = j("POST", f"/api/albums/{aid}/cover/pick", {"token": rh["token"], "n": 0})
check("…and one over 10 MB", st == 400 and "10 MB" in str(r), (st, r))
st, got = art(aid)
check("…the cover stays", got == png("itunes1-3000x3000bb.png"))

# a failing source
st, rf = j("GET", f"/api/albums/{aid}/cover/search?artist=fail&album=X")
check("a failing source is reported, the others still answer", st == 200 and [e["source"] for e in rf["errors"]] == ["deezer"] and {c["source"] for c in rf["results"]} == {"caa", "itunes"}, rf)

# Discogs
st, r = j("PUT", "/api/settings/discogs", {"token": "wrong-token"})
check("a Discogs token saved; it isn't sent back", st == 200 and r == {"configured": True}, r)
st, rd = j("GET", f"/api/albums/{aid}/cover/search?sources=discogs")
check("…a wrong token: Discogs reports it", rd["errors"] and rd["errors"][0]["source"] == "discogs" and "token" in rd["errors"][0]["error"], rd)
j("PUT", "/api/settings/discogs", {"token": "good-token"})
st, rd = j("GET", f"/api/albums/{aid}/cover/search?sources=discogs")
check("…with the right one: Discogs results (duplicates dropped), artist and title split", [c["source"] for c in rd["results"]] == ["discogs", "discogs"] and rd["results"][0]["artist"] == "Discogs Artist" and rd["results"][0]["title"] == "Discogs Album 1" and rd["results"][0]["year"] == "1987", rd)
dl = [x for x in log() if x["path"] == "/discogs/database/search"][-1]
check("…the token goes only in the Authorization header", dl["auth"] == "Discogs token=good-token" and "good-token" not in json.dumps(dl["query"]), dl)
st, src = j("GET", "/api/covers/sources")
check("…the sources list shows Discogs available, never the token", src[3]["available"] is True and "good-token" not in json.dumps(src))
st, r = j("PUT", "/api/settings/discogs", {"token": None})
check("…the token removed", r == {"configured": False} and j("GET", "/api/covers/sources")[1][3]["available"] is False, r)

# rescan keeps it; the other album is unaffected
call("POST", "/api/library/scan")
for _ in range(50):
    time.sleep(0.2)
    if not j("GET", "/api/status")[1].get("scanning"):
        break
st, got = art(aid)
check("a rescan keeps the own cover", got == png("itunes1-3000x3000bb.png"))
st, d = j("GET", f"/api/albums/{other['id']}")
check("…other albums are untouched", d["cover"]["custom"] is False)

# restore
st, r = j("DELETE", f"/api/albums/{aid}/cover")
v3 = (r or {}).get("v")
check("restored the original", st == 200 and v3 and v3 > v2, (st, r))
st, got = art(aid, v3)
check("…the original cover again (the folder's cover.jpg)", got == orig and got[:3] == b"\xff\xd8\xff")
st, d = j("GET", f"/api/albums/{aid}")
check("…no own cover, but the version moved on", d["cover"] == {"custom": False, "source": None, "v": v3}, d["cover"])
st, _ = j("DELETE", f"/api/albums/{aid}/cover")
check("…restoring again: nothing to restore (404)", st == 404, st)
st, _, _ = call("PUT", "/api/albums/999999/cover", data=pic)
check("an unknown album: refused", st in (400, 404), st)

print(json.dumps({"failures": fail, "ok": ok}, separators=(",", ":")))
