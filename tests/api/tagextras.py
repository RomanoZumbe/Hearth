"""UI plan phase 5: tag extras. A tag carries an icon, a description and named links; it can
have a picture (JPEG, PNG or WebP, at most 4 MB, served with an ETag). Bad values are refused.
Merging keeps the target's extras and takes the other's where the target has none; deleting a
tag deletes its picture."""
import json, os, struct, urllib.error, urllib.request, zlib

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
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
        with urllib.request.urlopen(r, timeout=15) as res:
            raw = res.read()
            return res.status, res.headers, raw
    except urllib.error.HTTPError as e:
        return e.code, e.headers, e.read()


def j(method, path, body=None):
    st, _, raw = call(method, path, body)
    return st, (json.loads(raw) if raw else None)


def png(w=2, h=2):
    """A tiny valid PNG."""
    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    raw = b"".join(b"\x00" + b"\xff\x80\x00" * w for _ in range(h))
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")


st, t = j("POST", "/api/tags", {"name": "Krautrock"})
tid = t["id"]
check("a new tag has no extras", t.get("icon") is None and t.get("description") is None and t.get("links") == [] and t.get("image_at") is None, t)

# icon, description, links
desc = "German **experimental** rock of the *1970s*.\n\nSee [Wikipedia](https://en.wikipedia.org/wiki/Krautrock)."
links = [{"name": "Wikipedia", "url": "https://en.wikipedia.org/wiki/Krautrock"}, {"name": "Label", "url": "http://example.org/label"}]
st, t = j("PATCH", f"/api/tags/{tid}", {"icon": "z-music", "description": desc, "links": links})
check("icon, description and links set", st == 200 and t["icon"] == "z-music" and t["description"] == desc and t["links"] == links, (st, t))
st, all_tags = j("GET", "/api/tags")
check("…in the tag list", any(x["id"] == tid and x["icon"] == "z-music" and len(x["links"]) == 2 for x in all_tags))
st, t = j("PATCH", f"/api/tags/{tid}", {"name": "Krautrock!"})
check("renaming leaves the extras alone", t["name"] == "Krautrock!" and t["icon"] == "z-music" and t["description"] == desc, t)

for name, body in [("an icon id with odd characters", {"icon": "<svg>"}), ("a description over 10 000 characters", {"description": "x" * 10001}),
                   ("a javascript: link", {"links": [{"name": "x", "url": "javascript:alert(1)"}]}), ("a link without a name", {"links": [{"name": " ", "url": "https://a.b"}]}),
                   ("more than 10 links", {"links": [{"name": f"l{i}", "url": f"https://a.b/{i}"} for i in range(11)]})]:
    st, _ = j("PATCH", f"/api/tags/{tid}", body)
    check(f"refused: {name}", st == 400, st)
st, t = j("PATCH", f"/api/tags/{tid}", {"icon": None, "description": None, "links": []})
check("cleared with null / an empty list", t["icon"] is None and t["description"] is None and t["links"] == [], t)
j("PATCH", f"/api/tags/{tid}", {"icon": "z-music", "description": desc, "links": links})

# the picture
pic = png()
st, _, raw = call("PUT", f"/api/tags/{tid}/image", data=pic, headers={"content-type": "image/png"})
t = json.loads(raw) if st == 200 else {}
check("a picture uploaded", st == 200 and t.get("image_at"), (st, raw[:200]))
st, hd, raw = call("GET", f"/api/tags/{tid}/image")
etag = hd.get("etag")
check("…served as it was, with its type and an ETag", st == 200 and raw == pic and hd.get("content-type") == "image/png" and etag, (st, hd.get("content-type"), etag))
st, _, _ = call("GET", f"/api/tags/{tid}/image", headers={"if-none-match": etag})
check("…unchanged: 304", st == 304, st)
st, _, _ = call("PUT", f"/api/tags/{tid}/image", data=b"GIF89a" + b"\x00" * 50)
check("a GIF is refused (JPEG, PNG or WebP)", st == 400, st)
st, _, _ = call("PUT", f"/api/tags/{tid}/image", data=b"\xff\xd8\xff" + b"\x00" * (4 * 1024 * 1024 + 10))
check("a picture over 4 MB is refused", st in (400, 413), st)
st, _, raw = call("GET", f"/api/tags/{tid}/image")
check("…the old one stays", st == 200 and raw == pic)

# merging: the target keeps its own extras, takes the other's where it has none
st, a = j("POST", "/api/tags", {"name": "Kosmische"})
st, b = j("POST", "/api/tags", {"name": "Motorik"})
j("PATCH", f"/api/tags/{b['id']}", {"icon": "z-party"})
st, _ = j("POST", f"/api/tags/{tid}/merge", {"into": a["id"]})
st, a2 = j("GET", f"/api/tags/{a['id']}")
a2 = a2.get("tag", a2) if isinstance(a2, dict) else a2
check("merged into a tag without extras: it takes them all", a2["icon"] == "z-music" and a2["description"] == desc and a2["links"] == links and a2["image_at"], a2)
st, _, raw = call("GET", f"/api/tags/{a['id']}/image")
check("…the picture too", st == 200 and raw == pic, st)
st, _ = j("POST", f"/api/tags/{a['id']}/merge", {"into": b["id"]})
st, b2 = j("GET", f"/api/tags/{b['id']}")
b2 = b2.get("tag", b2) if isinstance(b2, dict) else b2
check("merged into a tag with an icon: it keeps its own, takes the rest", b2["icon"] == "z-party" and b2["description"] == desc and b2["image_at"], b2)

# deleting
st, _, _ = call("DELETE", f"/api/tags/{b['id']}/image")
st2, _, _ = call("GET", f"/api/tags/{b['id']}/image")
st3, b3 = j("GET", f"/api/tags/{b['id']}")
b3 = b3.get("tag", b3) if isinstance(b3, dict) else b3
check("the picture removed", st == 204 and st2 == 404 and b3["image_at"] is None, (st, st2, b3))
call("PUT", f"/api/tags/{b['id']}/image", data=pic)
call("DELETE", f"/api/tags/{b['id']}")
st, _, _ = call("GET", f"/api/tags/{b['id']}/image")
check("deleting a tag deletes its picture", st == 404, st)

print(json.dumps({"failures": fail, "ok": ok}, separators=(",", ":")))
