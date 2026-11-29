"""Plugins plan, phase 2: plugin packages. argv: repo root, the server's plugins folder.

1. Before there are users: the example plugin (examples/plugins/links, copied into the plugins
   folder by run.sh) is listed, off, asking for "storage". Switching it on before approving is
   refused; approving and switching it on works; its settings are checked against its types.
2. Its files are served from web/ while it is on, nothing else (no plugin.toml, no ../).
3. Uploading zips: a good one (zipped folder) installs; bad ones are refused (path outside,
   a link, no manifest, bad manifest, unknown permission, not a zip); an update that asks for
   more permissions is switched off until approved; a plugin for another API version can't
   be switched on.
4. Storage: per user and shared values, limits, refused when the plugin may not keep data.
5. With people: only admins manage plugins; users get the plugin, listeners only when allowed;
   only admins change shared values unless the manifest lets users ([storage] shared_writes);
   everyone has their own values.
6. Removing it, with or without its data.
"""
import io, json, os, shutil, sys, urllib.error, urllib.request, zipfile

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
ROOT, PDIR = sys.argv[1], sys.argv[2]
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    if cond:
        ok += 1
        print("PASS", name)
    else:
        fail += 1
        print("FAIL", name, info)


def raw(path, method="GET", data=None, headers=None, cookie=None):
    h = dict(headers or {})
    if cookie:
        h["cookie"] = cookie
    r = urllib.request.Request(B + path, data=data, method=method, headers=h)
    try:
        res = urllib.request.urlopen(r, timeout=15)
        return res.status, res.read(), res.headers
    except urllib.error.HTTPError as e:
        return e.code, e.read(), e.headers


def req(path, method="GET", body=None, cookie=None):
    data = json.dumps(body).encode() if body is not None else (b"{}" if method not in ("GET", "DELETE") else None)
    code, t, _ = raw(path, method, data, {"content-type": "application/json"}, cookie)
    try:
        return code, json.loads(t) if t else None
    except Exception:
        return code, None


def zipped(files, top=None, link=None):
    b = io.BytesIO()
    with zipfile.ZipFile(b, "w", zipfile.ZIP_DEFLATED) as z:
        for name, data in files.items():
            z.writestr(f"{top}/{name}" if top else name, data)
        if link:
            info = zipfile.ZipInfo(link)
            info.external_attr = (0o120777 << 16)
            z.writestr(info, "/etc/passwd")
    return b.getvalue()


def upload(data, cookie=None):
    code, t, _ = raw("/api/plugins", "POST", data, {"content-type": "application/zip"}, cookie)
    try:
        return code, json.loads(t)
    except Exception:
        return code, None


def plugin(pid, cookie=None):
    return next((p for p in req("/api/plugins", cookie=cookie)[1]["plugins"] if p["id"] == pid), None)


# ---- 1. the example plugin, before there are users
p = plugin("links")
check("the example plugin is listed, off, asking for storage", p and p["enabled"] is False and p["missing"] == ["storage"] and p["frontend"] and p["name"] == "Links", p)
check("…with its settings and their types", p and [d["key"] for d in p["settings_schema"]] == ["title", "links", "bar_button"] and p["settings"]["title"] == "Links")
check("nothing active yet", req("/api/plugins/active")[1]["plugins"] == [])
code, r = req("/api/plugins/links", "PUT", {"enabled": True})
check("switching it on before approving is refused", code == 409 and "approve" in r["error"], (code, r))
code, r = req("/api/plugins/links", "PUT", {"approve": ["storage"], "enabled": True})
check("approved and switched on", code == 200 and r["enabled"] is True, (code, r))
check("…it is active, with its entry and settings", (req("/api/plugins/active")[1]["plugins"] or [{}])[0].get("entry") == "/plugins/links/web/main.js")
code, r = req("/api/plugins/links", "PUT", {"settings": {"title": "Our links"}})
check("a setting saved", code == 200 and r["settings"]["title"] == "Our links")
check("…a value of the wrong type refused", req("/api/plugins/links", "PUT", {"settings": {"bar_button": "yes"}})[0] == 400)
check("…an unknown setting refused", req("/api/plugins/links", "PUT", {"settings": {"nope": 1}})[0] == 400)
check("…a title over its length refused", req("/api/plugins/links", "PUT", {"settings": {"title": "x" * 41}})[0] == 400)

# ---- 2. files
code, body, hdr = raw("/plugins/links/web/main.js")
check("its frontend is served as JavaScript", code == 200 and b"export function activate" in body and "javascript" in hdr.get("content-type", ""), (code, hdr.get("content-type")))
check("…not its manifest", raw("/plugins/links/plugin.toml")[0] == 404)
check("…not outside web/", raw("/plugins/links/web/../plugin.toml")[0] == 404 and raw("/plugins/links/web/%2e%2e/plugin.toml")[0] == 404)
check("…not another plugin's", raw("/plugins/nothing/web/main.js")[0] == 404)

# ---- 3. uploads
MAN = 'id = "hello"\nname = "Hello"\nversion = "1.0.0"\nhearth = 1\npermissions = ["storage"]\n[frontend]\nentry = "web/main.js"\n'
JS = "export function activate(hearth) { hearth.routes.add('hi', { nav: true, render: (v) => v.append('hi') }); }"
code, r = upload(zipped({"plugin.toml": MAN, "web/main.js": JS}, top="hello"))
check("a zipped plugin folder installs, off, asking for its permissions", code == 200 and r["plugin"]["id"] == "hello" and r["plugin"]["enabled"] is False and r["new_permissions"] == ["storage"], (code, r))
check("…into the plugins folder", os.path.isfile(os.path.join(PDIR, "hello", "web", "main.js")))
for name, data in [
    ("a path outside the plugin", zipped({"plugin.toml": MAN, "web/main.js": JS, "../evil.js": "x"})),
    ("a link", zipped({"plugin.toml": MAN, "web/main.js": JS}, link="web/link.js")),
    ("no manifest", zipped({"web/main.js": JS})),
    ("a bad manifest", zipped({"plugin.toml": "id = 'Bad Id'", "web/main.js": JS})),
    ("an unknown permission", zipped({"plugin.toml": MAN.replace('["storage"]', '["root"]'), "web/main.js": JS})),
    ("the entry missing", zipped({"plugin.toml": MAN})),
    ("not a zip", b"hello, this is not a zip file at all"),
]:
    code, r = upload(data)
    check(f"refused: {name}", code == 400 and r and r.get("error"), (code, r))
check("…and nothing of them installed", not os.path.exists(os.path.join(ROOT, "evil.js")) and not os.path.exists(os.path.join(PDIR, "..", "evil.js")) and sorted(x for x in os.listdir(PDIR) if not x.startswith(".")) == ["hello", "links"], os.listdir(PDIR))
req("/api/plugins/hello", "PUT", {"approve": ["storage"], "enabled": True})
code, r = upload(zipped({"plugin.toml": MAN.replace('["storage"]', '["storage", "notify"]').replace("1.0.0", "1.1.0"), "web/main.js": JS}))
check("an update asking for more is switched off until approved", code == 200 and r["plugin"]["enabled"] is False and r["new_permissions"] == ["notify"] and r["plugin"]["version"] == "1.1.0", (code, r))
code, r = upload(zipped({"plugin.toml": MAN.replace('id = "hello"', 'id = "future"').replace("hearth = 1", "hearth = 2"), "web/main.js": JS}))
check("a plugin for another API version installs but can't be switched on", code == 200 and r["plugin"]["compatible"] is False and req("/api/plugins/future", "PUT", {"approve": ["storage"], "enabled": True})[0] == 409)

# ---- 4. storage (no users yet: everyone is "user 0")
S = "/api/plugins/links/storage"
check("a value per user", req(f"{S}/user/last", "PUT", {"value": "GitHub"})[0] == 200 and req(f"{S}/user/last")[1]["value"] == "GitHub")
check("…a shared value", req(f"{S}/shared/counts", "PUT", {"value": {"a": 1}})[0] == 200 and req(f"{S}/shared/counts")[1]["value"] == {"a": 1})
check("…missing is null", req(f"{S}/user/none")[1]["value"] is None)
check("…keys listed", req(f"{S}/shared")[1]["keys"] == ["counts"])
check("…too large refused", req(f"{S}/shared/big", "PUT", {"value": "x" * 70000})[0] == 413)
check("…a bad key refused", req(f"{S}/shared/" + "x" * 101, "PUT", {"value": 1})[0] == 400)
check("…deleted", req(f"{S}/shared/counts", "DELETE")[0] == 200 and req(f"{S}/shared/counts")[1]["value"] is None)
check("a plugin that is off may not keep data", req("/api/plugins/hello/storage/user/x", "PUT", {"value": 1})[0] == 403)

# ---- 5. people
r = urllib.request.Request(B + "/api/setup", data=json.dumps({"name": "Admin", "password": "admin-pass-1"}).encode(), method="POST", headers={"content-type": "application/json"})
admin = urllib.request.urlopen(r, timeout=20).headers.get("set-cookie", "").split(";")[0]
req("/api/users", "POST", {"name": "Uma", "role": "user", "password": "uma-pass-1"}, cookie=admin)
req("/api/users", "POST", {"name": "Leo", "role": "listener", "password": "leo-pass-1"}, cookie=admin)


def login(name, pw):
    r = urllib.request.Request(B + "/api/login", data=json.dumps({"name": name, "password": pw}).encode(), method="POST", headers={"content-type": "application/json"})
    return urllib.request.urlopen(r, timeout=20).headers.get("set-cookie", "").split(";")[0]


user, listener = login("Uma", "uma-pass-1"), login("Leo", "leo-pass-1")
check("only admins see and manage plugins", req("/api/plugins", cookie=user)[0] == 403 and req("/api/plugins/links", "PUT", {"enabled": False}, cookie=user)[0] == 403 and upload(zipped({"plugin.toml": MAN, "web/main.js": JS}), cookie=user)[0] == 403)
active = lambda c: [x["id"] for x in req("/api/plugins/active", cookie=c)[1]["plugins"]]
check("users get the plugin, listeners don't (by default)", "links" in active(user) and active(listener) == [], (active(user), active(listener)))
check("…the listener may not use its storage", req(f"{S}/user/x", cookie=listener)[0] == 403)
code, r = req("/api/plugins/links", "PUT", {"roles": {"listener": True}}, cookie=admin)
check("allowed for listeners", code == 200 and r["roles"]["listener"] is True and "links" in active(listener))
check("…shared values: only admins change them by default (listeners and users refused)", req(f"{S}/shared/k", "PUT", {"value": 1}, cookie=listener)[0] == 403 and req(f"{S}/shared/k", "PUT", {"value": 2}, cookie=user)[0] == 403
      and req(f"{S}/shared/k", "DELETE", cookie=user)[0] == 403 and req(f"{S}/shared/k", "PUT", {"value": 3}, cookie=admin)[0] == 200 and req(f"{S}/shared/k", cookie=listener)[1]["value"] == 3)
# a plugin whose manifest lets users write its shared values
SHM = 'id = "board"\nname = "Board"\nversion = "1.0.0"\nhearth = 1\npermissions = ["storage"]\n[storage]\nshared_writes = "user"\n[frontend]\nentry = "web/main.js"\n'
code, r = upload(zipped({"plugin.toml": SHM.replace('"user"\n[frontend]', '"everyone"\n[frontend]'), "web/main.js": JS}), cookie=admin)
check("refused: storage.shared_writes other than admin or user", code == 400, (code, r))
code, r = upload(zipped({"plugin.toml": SHM, "web/main.js": JS}), cookie=admin)
req("/api/plugins/board", "PUT", {"approve": ["storage"], "enabled": True}, cookie=admin)
check("[storage] shared_writes = \"user\": listed", code == 200 and plugin("board", admin)["shared_writes"] == "user", plugin("board", admin))
B2 = "/api/plugins/board/storage"
check("…users may change its shared values, listeners still not", req(f"{B2}/shared/note", "PUT", {"value": "hi"}, cookie=user)[0] == 200 and req(f"{B2}/shared/note", "PUT", {"value": "x"}, cookie=listener)[0] == 403 and req(f"{B2}/shared/note", cookie=admin)[1]["value"] == "hi")
req(f"{S}/user/last", "PUT", {"value": "Uma's"}, cookie=user)
req(f"{S}/user/last", "PUT", {"value": "Leo's"}, cookie=listener)
check("…everyone has their own values", req(f"{S}/user/last", cookie=user)[1]["value"] == "Uma's" and req(f"{S}/user/last", cookie=listener)[1]["value"] == "Leo's" and req(f"{S}/user/last", cookie=admin)[1]["value"] is None)
check("…guests can't keep their own", req(f"{S}/user/last")[0] in (401, 403))

# ---- 6. removing
code, r = req("/api/plugins/hello?keep_data=true", "DELETE", cookie=admin)
check("removed, keeping its data", code == 200 and not os.path.exists(os.path.join(PDIR, "hello")) and plugin("hello", admin) is None, (code, r))
code, r = req("/api/plugins/links", "DELETE", cookie=admin)
check("removed with its data", code == 200 and plugin("links", admin) is None and "links" not in active(user))
check("…its files are gone", raw("/plugins/links/web/main.js")[0] == 404)
check("removing it again: not found", req("/api/plugins/links", "DELETE", cookie=admin)[0] == 404)

print(json.dumps({"ok": ok, "fail": fail}))
