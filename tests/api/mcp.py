"""API test "mcp" (AI plan, phases 1–4): Hearth as an MCP server, the plugins/mcp plugin.

A scripted MCP client (tests/fakes/mcp_client.py, no AI involved) talks to
/api/plugins/mcp/r/mcp on a test server with one silent virtual speaker:
1. The protocol: initialize (version, session id), notifications (202), ping, GET → 405,
   batches, parse errors, unknown methods, resources, prompts.
2. Every tool with valid and invalid input (unknown and missing arguments, unknown tools).
3. Suggestions: filed by tools, nothing changes until accepted in Review; accepting edits
   (metadata, room correction), rejecting leaves things as they were.
4. With accounts: a token is needed; tools act as the token's person (their playlist, their
   refusals as a listener, their zone limits), changes show "<person> via <client>".
5. Admin switches: groups of tools switched off, the AI volume cap, the rate limit.
6. `hearth mcp-stdio`: the stdio proxy round trip.
7. `start_radio`: offered only while the Mixes plugin is on; starts a radio on the silent zone
   (the Mixes plugin then follows it); refused for a listener.
argv: the hearth binary."""
import json, os, subprocess, sys, tempfile, time, urllib.error, urllib.request

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "fakes"))
from mcp_client import McpClient  # noqa: E402

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
HEARTH = sys.argv[1]
URL = B + "/api/plugins/mcp/r/mcp"
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else str(info)[:600], flush=True)


def req(path, method="GET", body=None, cookie=None):
    h = {"content-type": "application/json"}
    if cookie:
        h["cookie"] = cookie
    data = json.dumps(body).encode() if body is not None else None
    r = urllib.request.Request(B + path, data=data, method=method, headers=h)
    try:
        res = urllib.request.urlopen(r, timeout=15)
        t = res.read()
        return res.status, (json.loads(t) if t else None), res.headers
    except urllib.error.HTTPError as e:
        t = e.read()
        try:
            return e.code, json.loads(t), e.headers
        except Exception:
            return e.code, None, e.headers


def wait(fn, t=10):
    end = time.time() + t
    while time.time() < end:
        try:
            if fn():
                return True
        except Exception:
            pass
        time.sleep(0.2)
    return False


def plugin(cookie=None, pid="mcp"):
    return next(p for p in req("/api/plugins", cookie=cookie)[1]["plugins"] if p["id"] == pid)


def running(cookie=None, pid="mcp"):
    return wait(lambda: (plugin(cookie, pid).get("backend_status") or {}).get("running"), 20)


def tool_names(client):
    return {t["name"] for t in client.request("tools/list")[2]["result"]["tools"]}


def text_of(result):
    return " ".join(c.get("text", "") for c in result.get("content", []))


# ---- switch the plugin on (no accounts yet: the server is open)
p = plugin()
code, body, _ = req("/api/plugins/mcp", "PUT", {"approve": [x["id"] for x in p["permissions"]], "enabled": True})
check("the plugin switches on with its permissions approved", code == 200, body)
check("…its backend runs", running())

c = McpClient(URL)
status, headers, init = c.initialize()
check("initialize: the protocol version asked for, server info, capabilities",
      status == 200 and init["result"]["protocolVersion"] == "2025-06-18" and init["result"]["serverInfo"]["name"] == "hearth" and "tools" in init["result"]["capabilities"], init)
check("…and a session id", bool(c.session), dict(headers or {}))
check("…instructions for the model", "search language" in init["result"].get("instructions", ""))
status, _, body = McpClient(URL).request("initialize", {"protocolVersion": "1999-01-01", "capabilities": {}, "clientInfo": {"name": "Old"}})
check("an unknown protocol version gets the newest one", body["result"]["protocolVersion"] == "2025-06-18", body)
status, _, body = c.notify("notifications/initialized")
check("notifications: 202 with no body", status == 202 and body is None, (status, body))
check("ping", c.request("ping")[2]["result"] == {})
status, h, body = c.post(None, method="GET")
check("GET: 405, with Allow: POST", status == 405 and (h.get("allow") or "").upper() == "POST", (status, dict(h or {})))
status, _, body = c.post([{"jsonrpc": "2.0", "id": 1, "method": "ping"}])
check("a batch is refused (-32600)", body["error"]["code"] == -32600, body)
status, _, body = c.post(None, raw=b"{not json")
check("a body that isn't JSON: parse error (-32700)", body["error"]["code"] == -32700, body)
check("an unknown method: -32601", c.request("nope/nope")[2]["error"]["code"] == -32601)

tools = {t["name"]: t for t in c.request("tools/list")[2]["result"]["tools"]}
want = {"list_zones", "now_playing", "play", "control", "set_volume", "group_zones", "ungroup_zone", "search", "get_album", "get_artist", "library_stats",
        "listening_report", "for_you", "list_playlists", "create_playlist", "add_to_playlist", "suggest_metadata_fixes", "list_suggestions", "get_room_correction", "suggest_correction"}
check("tools/list: every tool", want <= set(tools), sorted(set(want) - set(tools)))
check("…strict schemas (no extra properties)", all(t["inputSchema"].get("additionalProperties") is False for t in tools.values()))
check("start_radio isn't offered while the Mixes plugin is off", "start_radio" not in tools, sorted(tools))

# ---- resources and prompts
res = {r["uri"] for r in c.request("resources/list")[2]["result"]["resources"]}
check("resources: search syntax, library summary, zones", {"hearth://search-syntax", "hearth://library/summary", "hearth://zones"} <= res, res)
r = c.request("resources/read", {"uri": "hearth://search-syntax"})[2]["result"]["contents"][0]
check("…the search syntax reads as Markdown", r["mimeType"] == "text/markdown" and "# Search" in r["text"])
z = json.loads(c.request("resources/read", {"uri": "hearth://zones"})[2]["result"]["contents"][0]["text"])
check("…the zones as JSON", isinstance(z, list) and len(z) >= 1, z)
check("…an unknown resource: -32002", c.request("resources/read", {"uri": "hearth://nope"})[2]["error"]["code"] == -32002)
prompts = {x["name"] for x in c.request("prompts/list")[2]["result"]["prompts"]}
check("prompts: playlist, tidy artists, room", prompts == {"make_playlist", "tidy_artists", "explain_room"}, prompts)
pm = c.request("prompts/get", {"name": "make_playlist", "arguments": {"for": "a rainy Sunday"}})[2]["result"]["messages"][0]["content"]["text"]
check("…a prompt with its argument filled in", "rainy Sunday" in pm and "create_playlist" in pm)
check("…an unknown prompt: -32602", c.request("prompts/get", {"name": "nope"})[2]["error"]["code"] == -32602)

# ---- tools, valid and invalid
zones = c.tool("list_zones")["structuredContent"]
zone = zones[0]
check("list_zones: a zone with its speakers", zone["name"] and zone["speakers"], zone)
s = c.tool("search", {"query": "Tone", "limit": 5})["structuredContent"]
check("search: tracks with ids", s["tracks"] and all("id" in t for t in s["tracks"]) and len(s["tracks"]) <= 5, s)
r = c.tool("play", {"zone": zone["name"], "query": "Tone"})
check("play: a search in a zone, by its name", not r["isError"], r)
check("…the zone plays", wait(lambda: c.tool("now_playing", {"zone": zone["id"]})["structuredContent"]["state"] == "playing"))
r = c.tool("control", {"zone": zone["id"], "action": "pause"})
check("control: pause", not r["isError"] and wait(lambda: c.tool("now_playing", {"zone": zone["id"]})["structuredContent"]["state"] == "paused"), r)
r = c.tool("set_volume", {"zone": zone["id"], "volume": 90})
check("set_volume: capped at the AI cap (60)", r["structuredContent"]["volume"] == 60 and "capped" in r["structuredContent"]["note"], r)
r = c.tool("set_volume", {"zone": zone["id"], "change": -10})
check("…a step down from there", r["structuredContent"]["volume"] == 50, r)
check("library_stats", not c.tool("library_stats")["isError"])
album = s["tracks"][0]["album_id"]
track_id_seed = s["tracks"][0]["id"]
check("get_album", c.tool("get_album", {"album_id": album})["structuredContent"]["tracks"])
check("listening_report", not c.tool("listening_report", {"by": "artist", "period": "all"})["isError"])
check("for_you", not c.tool("for_you")["isError"])
r = c.tool("create_playlist", {"name": "AI Mix", "query": "Tone"})
pl = r["structuredContent"]["playlist"]["id"] if not r["isError"] else None
check("create_playlist from a search", pl and r["structuredContent"]["tracks"] > 0, r)
check("…add_to_playlist", not c.tool("add_to_playlist", {"playlist_id": pl, "album_id": album})["isError"])
check("…list_playlists shows it", any(x["id"] == pl for x in c.tool("list_playlists")["structuredContent"]))
check("an unknown argument is refused", c.tool("search", {"query": "x", "colour": "red"})["isError"])
check("a missing argument is refused", c.tool("play", {"query": "x"})["isError"])
check("play needs exactly one thing to play", "exactly one" in text_of(c.tool("play", {"zone": zone["id"], "query": "x", "album_id": album})))
check("an unknown zone says so", "no zone" in text_of(c.tool("play", {"zone": "Nowhere", "query": "x"})))
check("an unknown tool is an error result", c.tool("drop_tables")["isError"])
check("ungroup on a single zone answers (nothing to split, or done)", "isError" in c.tool("ungroup_zone", {"zone": zone["id"]}))

# ---- suggestions: nothing changes until accepted
track = s["tracks"][0]["id"]
before = req(f"/api/tracks/{track}/meta")[1]["current"]["title"]
r = c.tool("suggest_metadata_fixes", {"suggestions": [{"kind": "track", "ids": [track], "set": {"title": "Fixed Title"}, "reason": "typo"}]})
sid = r["structuredContent"]["suggestions"][0].get("id")
check("suggest_metadata_fixes files a suggestion", sid and "Nothing changed" in r["structuredContent"]["note"], r)
check("…the track is unchanged", req(f"/api/tracks/{track}/meta")[1]["current"]["title"] == before)
ls = c.tool("list_suggestions")["structuredContent"]
mine = next((x for x in ls["suggestions"] if x["id"] == sid), None)
check("…list_suggestions shows it, before and after", mine and mine["before"][0]["title"] == before and mine["changes"]["set"]["title"] == "Fixed Title", mine)
check("a field that can't be changed is refused", "error" in c.tool("suggest_metadata_fixes", {"suggestions": [{"kind": "track", "ids": [track], "set": {"path": "/etc"}}]})["structuredContent"]["suggestions"][0])
code, body, _ = req(f"/api/suggestions/{sid}/accept", "POST")
check("accepting edits the track", code == 200 and wait(lambda: req(f"/api/tracks/{track}/meta")[1]["current"]["title"] == "Fixed Title"), body)
check("…accepting twice: conflict", req(f"/api/suggestions/{sid}/accept", "POST")[0] == 409)
r = c.tool("suggest_metadata_fixes", {"suggestions": [{"kind": "track", "ids": [track], "set": {"genre": "Noise"}}]})
sid2 = r["structuredContent"]["suggestions"][0]["id"]
req(f"/api/suggestions/{sid2}/reject", "POST")
check("rejecting leaves the track as it was", req(f"/api/tracks/{track}/meta")[1]["current"].get("genre") != "Noise"
      and next(x for x in req("/api/suggestions?status=all")[1]["suggestions"] if x["id"] == sid2)["status"] == "rejected")
out = zone["speakers"][0]["id"]
rc = c.tool("get_room_correction", {"output": out})
check("get_room_correction: the speaker's correction", not rc["isError"] and "correction" in rc["structuredContent"], rc)
cfg = rc["structuredContent"]["correction"]
cfg = (cfg.get("correction") if isinstance(cfg, dict) else None) or {}
new = dict(cfg)
new["enabled"] = not bool(cfg.get("enabled"))
r = c.tool("suggest_correction", {"output": out, "changes": new, "reason": "try it"})
sid3 = r["structuredContent"].get("id")
check("suggest_correction files a suggestion, the speaker unchanged", sid3 and c.tool("get_room_correction", {"output": out})["structuredContent"]["correction"].get("correction") == rc["structuredContent"]["correction"].get("correction"), r)
code, body, _ = req(f"/api/suggestions/{sid3}/accept", "POST")
after = c.tool("get_room_correction", {"output": out})["structuredContent"]["correction"]
after = after.get("correction") or {}
check("…accepting applies it", code == 200 and bool(after.get("enabled")) == new["enabled"], (code, body, after))

# ---- admin switches: groups, rate limit
req("/api/plugins/mcp", "PUT", {"settings": {"control": False, "rate_per_minute": 5}})
running()
wait(lambda: "play" not in {t["name"] for t in McpClient(URL).request("tools/list")[2]["result"]["tools"]})
c2 = McpClient(URL)
c2.initialize()
names = {t["name"] for t in c2.request("tools/list")[2]["result"]["tools"]}
check("a group switched off: its tools are gone", "play" not in names and "search" in names, names)
check("…and calling one says so", "switched off" in text_of(c2.tool("play", {"zone": "x", "query": "y"})))
results = [c2.tool("library_stats") for _ in range(7)]
check("the rate limit: past 5 calls a minute, refused", any("Too many" in text_of(r) for r in results[5:]) and not results[0]["isError"], [text_of(r)[:40] for r in results])
req("/api/plugins/mcp", "PUT", {"settings": {"control": True, "rate_per_minute": 600}})
running()

# ---- start_radio, once the Mixes plugin is on (still no accounts)
mx = plugin(pid="mixes")
code, body, _ = req("/api/plugins/mixes", "PUT", {"approve": [x["id"] for x in mx["permissions"]], "enabled": True})
check("the Mixes plugin switches on", code == 200 and running(pid="mixes"), body)
check("…now start_radio is offered", wait(lambda: "start_radio" in tool_names(c)), sorted(tool_names(c)))
r = c.tool("start_radio", {"zone": zone["id"], "track_id": track_id_seed, "album_id": album})
check("start_radio needs exactly one seed", r["isError"] and "exactly one" in text_of(r), r)
r = c.tool("start_radio", {"zone": zone["name"], "track_id": track_id_seed})
check("start_radio from a track: queued on the silent zone", not r["isError"] and r["structuredContent"]["tracks"] >= 1 and "keeps adding" in r["structuredContent"]["note"], r)
st = req(f"/api/plugins/mixes/r/radio/{zone['id']}")[1]
check("…and the Mixes plugin follows the zone with that seed", st.get("active") and st["seed"] == {"kind": "track", "id": track_id_seed}, st)
q = req(f"/api/zones/{zone['id']}")[1]["queue"]
check("…the queue starts with the seed track", q and q[0].get("track_id") == track_id_seed, q[:2])
r = c.tool("start_radio", {"zone": zone["id"], "album_id": album})
st = req(f"/api/plugins/mixes/r/radio/{zone['id']}")[1]
check("start_radio from an album replaces it", not r["isError"] and st.get("seed") == {"kind": "album", "id": album}, (r, st))
check("…an unknown zone says so", "no zone" in text_of(c.tool("start_radio", {"zone": "Nowhere", "album_id": album})))

# ---- the stdio proxy (still no accounts: no token needed)
proc = subprocess.run([HEARTH, "mcp-stdio", "--url", URL], input="\n".join([
    json.dumps({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "Stdio"}}}),
    json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    json.dumps({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
]) + "\n", capture_output=True, text=True, timeout=60)
lines = [json.loads(l) for l in proc.stdout.splitlines() if l.strip()]
check("mcp-stdio: one answer line per request, none for the notification", [l.get("id") for l in lines] == [1, 2], (proc.stdout[:300], proc.stderr[:300]))
check("…the tools come through", len(lines) == 2 and len(lines[1]["result"]["tools"]) >= 15)
bad = subprocess.run([HEARTH, "mcp-stdio", "--url", B + "/api/plugins/nope/r/mcp"], input=json.dumps({"jsonrpc": "2.0", "id": 7, "method": "ping"}) + "\n", capture_output=True, text=True, timeout=30)
err = [json.loads(l) for l in bad.stdout.splitlines() if l.strip()]
check("…an error from Hearth becomes a JSON-RPC error for that id", err and err[0]["id"] == 7 and "error" in err[0], (bad.stdout, bad.stderr[:200]))

# ---- accounts: tokens, acting as the person
_, _, h = req("/api/setup", "POST", {"name": "Admin", "password": "admin-pass-1"})
admin = h.get("set-cookie").split(";")[0]
ids = {}
for name, role in [("Uma", "user"), ("Leo", "listener")]:
    ids[name] = req("/api/users", "POST", {"name": name, "role": role, "password": f"{name.lower()}-pass-1"}, cookie=admin)[1]["id"]


def login(name):
    return req("/api/login", "POST", {"name": name, "password": f"{name.lower()}-pass-1"})[2].get("set-cookie").split(";")[0]


uma, leo = login("Uma"), login("Leo")
running(admin)
status, hdr, _ = McpClient(URL).request("ping")
check("with accounts: no token, no MCP: 401 with a Bearer challenge", status == 401 and (hdr.get("www-authenticate") or "").startswith("Bearer"), (status, dict(hdr or {})))
tok_uma = req("/api/me/tokens", "POST", {"label": "AI: Test"}, cookie=uma)[1]["token"]
tok_leo = req("/api/me/tokens", "POST", {"label": "AI: Test"}, cookie=leo)[1]["token"]
cu, cl = McpClient(URL, tok_uma, "Claude Test"), McpClient(URL, tok_leo, "Claude Test")
cu.initialize()
cl.initialize()
r = cu.tool("create_playlist", {"name": "Uma's AI list", "query": "Tone"})
upl = r["structuredContent"]["playlist"] if not r["isError"] else {}
owner = req(f"/api/playlists/{upl.get('id')}", cookie=uma)[1] if upl else None
check("a tool acts as the token's person: Uma's playlist is hers", owner and (owner.get("owner") == ids["Uma"] or owner.get("playlist", {}).get("owner") == ids["Uma"]), (r, owner))
r = cl.tool("play", {"zone": zone["id"], "query": "Tone"})
check("…a listener (not allowed to use the plugin by default) is refused at the door", r["isError"] and r.get("http") == 403 and "may not use the plugin" in json.dumps(r.get("body")), r)
cu.tool("play", {"zone": zone["id"], "query": "Tone", "mode": "add"})
act = json.dumps(req("/api/activity", cookie=admin)[1])
check("…what Uma does shows as \"Uma via Claude Test\"", "Uma via Claude Test" in act, act[:400])
r = cu.tool("suggest_metadata_fixes", {"suggestions": [{"kind": "track", "ids": [track], "set": {"year": 1999}}]})
src = next(x for x in req("/api/suggestions?status=open", cookie=admin)[1]["suggestions"] if x["id"] == r["structuredContent"]["suggestions"][0]["id"])["source"]
check("…a suggestion names its source", src == "Uma via Claude Test", src)
outs = req("/api/outputs", cookie=admin)[1]
o1 = next(o for o in outs if o["id"] == out)
req("/api/zone-limits", "PUT", {"rules": [{"who": "role:user", "output": o1["id"], "max_volume": 30}]}, cookie=admin)
r = cu.tool("set_volume", {"zone": zone["id"], "volume": 55})
check("…zone limits apply to the person (most 30)", r["isError"] and "30" in text_of(r), r)
check("…within the limit: fine", not cu.tool("set_volume", {"zone": zone["id"], "volume": 25})["isError"])
check("a wrong token: 401", McpClient(URL, "not-a-token").request("ping")[0] == 401)

# ---- start_radio as a person: a user may, a listener may not
r = cu.tool("start_radio", {"zone": zone["id"], "album_id": album})
check("start_radio as Uma: her rights apply (users don't replace what plays, by default)", r["isError"] and "replace what's playing" in text_of(r), r)
req(f"/api/zones/{zone['id']}/control", "POST", {"action": "stop"}, cookie=admin)
wait(lambda: req(f"/api/zones/{zone['id']}", cookie=admin)[1]["state"] == "stopped")
r = cu.tool("start_radio", {"zone": zone["id"], "track_id": track_id_seed})
st = req(f"/api/plugins/mixes/r/radio/{zone['id']}", cookie=admin)[1]
check("start_radio as Uma (a user): the radio follows the zone", not r["isError"] and st.get("active") and st["seed"] == {"kind": "track", "id": track_id_seed}, (r, st))
for pid in ("mcp", "mixes"):
    req(f"/api/plugins/{pid}", "PUT", {"roles": {"listener": True}}, cookie=admin)
running(admin)
before_q = [x.get("track_id") for x in req(f"/api/zones/{zone['id']}", cookie=admin)[1]["queue"]]
check("listeners allowed to use both plugins: Leo sees start_radio", "start_radio" in tool_names(cl), sorted(tool_names(cl)))
r = cl.tool("start_radio", {"zone": zone["id"], "album_id": album})
st = req(f"/api/plugins/mixes/r/radio/{zone['id']}", cookie=admin)[1]
after_q = [x.get("track_id") for x in req(f"/api/zones/{zone['id']}", cookie=admin)[1]["queue"]]
check("…but a listener's start_radio is refused, nothing changed", r["isError"] and "only users and admins" in text_of(r) and st["seed"] == {"kind": "track", "id": track_id_seed} and after_q[:len(before_q)] == before_q, (r, st))
req("/api/plugins/mixes", "PUT", {"enabled": False}, cookie=admin)
check("the Mixes plugin switched off: start_radio is gone again", wait(lambda: "start_radio" not in tool_names(cu)), sorted(tool_names(cu)))
check("…and calling it says so", "switched off" in text_of(cu.tool("start_radio", {"zone": zone["id"], "album_id": album})))

print(json.dumps({"ok": ok, "fail": fail}))
