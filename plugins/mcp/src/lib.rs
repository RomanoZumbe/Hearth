//! AI tools (MCP): Hearth as a Model Context Protocol server, as a plugin (plan/ai-mcp.md).
//!
//! Transport: MCP "Streamable HTTP" at `/api/plugins/mcp/r/mcp`. The client POSTs one JSON-RPC
//! message per request; requests get a JSON answer (no SSE), notifications 202. `GET` and
//! `DELETE` answer 405, which the spec allows (no server-initiated streams, sessions just end).
//! Hearth checks the login (a Hearth API token) before this runs; the plugin's manifest has
//! `act_as_caller`, so every zone, library and suggestion call runs as that person, with their
//! permissions and zone limits, and changes show as "<person> via <tool>".
//!
//! No AI service is called from here: the AI runs in the client the person chose.

use std::cell::RefCell;
use std::collections::HashMap;

use hearth_plugin::serde_json::{json, Map, Value};
use hearth_plugin::*;

/// Protocol revisions this server speaks, newest first. A client asking for one of these gets
/// it; any other gets the first.
const PROTOCOLS: &[&str] = &["2025-06-18", "2025-03-26"];
const SEARCH_SYNTAX: &str = include_str!("../../../docs/search.md");

thread_local! {
    /// Session id → the client's name (from `initialize`), for "via <tool>". Bounded.
    static SESSIONS: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
    /// Caller → the start of the current minute window and the calls in it (rate limit).
    static CALLS: RefCell<HashMap<String, (u64, u32)>> = RefCell::new(HashMap::new());
    static COUNTER: RefCell<u64> = const { RefCell::new(0) };
    /// The role of the person asking, for this request.
    static ROLE: RefCell<String> = const { RefCell::new(String::new()) };
    /// Whether the Mixes plugin's radio answers this person, asked once per request.
    static MIXES: RefCell<Option<bool>> = const { RefCell::new(None) };
}

/// The Mixes plugin's routes, called as the person asking (`plugins.read`).
const MIXES_ROUTES: &str = "/api/plugins/mixes/r";

// ---------- the route ----------

#[plugin_fn]
pub fn http(input: String) -> FnResult<String> {
    let req = Request::parse(&input)?;
    let path = req.path.trim_end_matches('/');
    if path != "/mcp" && !path.is_empty() {
        return Ok(respond(404, &json!({ "error": "the MCP endpoint is /api/plugins/mcp/r/mcp" })));
    }
    if req.method != "POST" {
        return Ok(respond_with(405, Some(&json!({ "error": "POST JSON-RPC messages here (no server-sent event streams)" })), &[("allow", "POST")]));
    }
    // a person (or the admin key on a server without accounts), never guests or devices
    if req.user["id"].as_i64().is_none() && req.role != "admin" {
        return Ok(respond(403, &json!({ "error": "connect with a person's Hearth API token (Settings → AI tools)" })));
    }
    let msg: Value = match serde_json::from_str(&req.body) {
        Ok(v) => v,
        Err(_) => return Ok(rpc_answer(Value::Null, Err((-32700, "parse error: the body isn't JSON".into())), None)),
    };
    if msg.is_array() {
        return Ok(rpc_answer(Value::Null, Err((-32600, "batches aren't supported; send one message per request".into())), None));
    }
    let method = msg["method"].as_str().unwrap_or("").to_string();
    let id = msg.get("id").cloned();
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    if msg["jsonrpc"] != "2.0" || method.is_empty() {
        // a response from the client (we never ask it anything) or garbage
        return Ok(match id {
            Some(id) if !method.is_empty() || msg.get("result").is_none() => rpc_answer(id, Err((-32600, "not a JSON-RPC 2.0 request".into())), None),
            _ => respond_with(202, None, &[]),
        });
    }
    let Some(id) = id else {
        // a notification (`notifications/initialized`, `notifications/cancelled`): nothing to answer
        return Ok(respond_with(202, None, &[]));
    };
    let session = req.header("mcp-session-id");
    if method == "initialize" {
        let (result, sid) = initialize(&params);
        return Ok(rpc_answer(id, Ok(result), Some(&sid)));
    }
    // name the tool in the activity feed and change log ("Ann via Claude Desktop")
    if let Some(name) = session.as_ref().and_then(|s| SESSIONS.with(|m| m.borrow().get(s).cloned())) {
        let _ = act_via(&name);
    }
    let caller = req.user["id"].as_i64().map(|i| i.to_string()).unwrap_or_else(|| "open".into());
    ROLE.with(|r| *r.borrow_mut() = req.role.clone());
    MIXES.with(|m| *m.borrow_mut() = None);
    let result = match method.as_str() {
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => {
            if !rate_ok(&caller) {
                Ok(tool_error("Too many tool calls: wait a minute (the limit is set in Settings → Plugins → AI tools)."))
            } else {
                Ok(call_tool(&params))
            }
        }
        "resources/list" => Ok(json!({ "resources": resources() })),
        "resources/templates/list" => Ok(json!({ "resourceTemplates": [] })),
        "resources/read" => read_resource(params["uri"].as_str().unwrap_or("")),
        "prompts/list" => Ok(json!({ "prompts": prompts() })),
        "prompts/get" => get_prompt(&params),
        "logging/setLevel" => Ok(json!({})),
        other => Err((-32601, format!("method not found: {other}"))),
    };
    Ok(rpc_answer(id, result, None))
}

fn rpc_answer(id: Value, r: Result<Value, (i64, String)>, session: Option<&str>) -> String {
    let body = match r {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }),
    };
    let headers: Vec<(&str, &str)> = session.map(|s| vec![("mcp-session-id", s)]).unwrap_or_default();
    respond_with(200, Some(&body), &headers)
}

fn initialize(params: &Value) -> (Value, String) {
    let asked = params["protocolVersion"].as_str().unwrap_or("");
    let version = PROTOCOLS.iter().find(|v| **v == asked).copied().unwrap_or(PROTOCOLS[0]);
    let client = params["clientInfo"]["title"].as_str().or(params["clientInfo"]["name"].as_str()).unwrap_or("an AI tool");
    let client: String = client.chars().filter(|c| !c.is_control()).take(40).collect();
    let sid = COUNTER.with(|c| {
        let mut c = c.borrow_mut();
        *c += 1;
        // unguessable enough together with the token it rides along with: a counter mixed with
        // the request's own bytes
        let mut h: u64 = 0xcbf29ce484222325 ^ *c;
        for b in params.to_string().bytes().chain(c.to_string().bytes()) {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        format!("{:016x}{:08x}", h, *c)
    });
    SESSIONS.with(|m| {
        let mut m = m.borrow_mut();
        if m.len() > 500 {
            m.clear();
        }
        m.insert(sid.clone(), client);
    });
    let result = json!({
        "protocolVersion": version,
        "capabilities": { "tools": { "listChanged": false }, "resources": { "subscribe": false, "listChanged": false }, "prompts": { "listChanged": false } },
        "serverInfo": { "name": "hearth", "title": "Hearth", "version": env!("CARGO_PKG_VERSION") },
        "instructions": "Hearth is a home music server. Zones are rooms or speaker groups that play music; refer to them by name or id from list_zones. Search with Hearth's search language (read the resource hearth://search-syntax): plain words match artists, albums and titles; fields like genre:jazz year:1970-1979 plays:0 combine with AND/OR/NOT. Everything you do runs with the rights of the person who connected you. Library fixes and room correction advice are only suggestions: they wait in Review until a person accepts them. Keep volumes moderate."
    });
    (result, sid)
}

/// Whether `caller` may make another tool call this minute.
fn rate_ok(caller: &str) -> bool {
    let limit = settings()["rate_per_minute"].as_f64().unwrap_or(60.0).max(1.0) as u32;
    // the plugin has no clock of its own: Hearth's status answers with nothing time-like, so a
    // minute is counted in calls between ticks of a cheap counter refreshed by the schedule
    let minute = MINUTE.with(|m| *m.borrow());
    CALLS.with(|c| {
        let mut c = c.borrow_mut();
        let e = c.entry(caller.to_string()).or_insert((minute, 0));
        if e.0 != minute {
            *e = (minute, 0);
        }
        e.1 += 1;
        e.1 <= limit
    })
}

thread_local! {
    /// Advanced once a minute by the schedule (`tick`): the rate limit's window.
    static MINUTE: RefCell<u64> = const { RefCell::new(0) };
}

#[plugin_fn]
pub fn init(_: String) -> FnResult<()> {
    every("minute", 60)?;
    Ok(())
}

#[plugin_fn]
pub fn tick(_: String) -> FnResult<()> {
    MINUTE.with(|m| *m.borrow_mut() += 1);
    Ok(())
}

// ---------- tools ----------

fn on(group: &str) -> bool {
    settings()[group].as_bool().unwrap_or(true)
}

/// A strict JSON schema: these properties, `required` ones, nothing else.
fn schema(props: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": props, "required": required, "additionalProperties": false })
}

fn tool(name: &str, title: &str, description: &str, input: Value, read_only: bool) -> Value {
    json!({ "name": name, "title": title, "description": description, "inputSchema": input, "annotations": { "readOnlyHint": read_only, "openWorldHint": false } })
}

/// Whether the Mixes plugin is on and this person may use it (it has the radio): its answer for
/// a zone that has no radio, asked once per request. Off or not installed, `start_radio` isn't
/// offered.
fn mixes_on() -> bool {
    MIXES.with(|m| *m.borrow_mut().get_or_insert_with(|| get(&format!("{MIXES_ROUTES}/radio/-")).is_ok_and(|v| v.get("active").is_some())))
}

fn zone_prop() -> Value {
    json!({ "type": "string", "description": "A zone's id or name, as list_zones shows them" })
}

fn tools() -> Vec<Value> {
    let mut t = Vec::new();
    if on("control") {
        t.push(tool("list_zones", "List zones", "The zones (rooms and speaker groups): what each plays, its state, volume and speakers.", schema(json!({}), &[]), true));
        t.push(tool("now_playing", "What's playing", "What plays in one zone, or in every zone that plays when no zone is given.", schema(json!({ "zone": zone_prop() }), &[]), true));
        t.push(tool(
            "play",
            "Play",
            "Play music in a zone: a search (Hearth's search language), an album, a playlist or tracks. mode: replace (play now, the default), next (after the current track) or add (to the end).",
            schema(
                json!({
                    "zone": zone_prop(),
                    "query": { "type": "string", "description": "A search in Hearth's search language, e.g. \"genre:jazz year:1950-1965\"" },
                    "album_id": { "type": "integer" },
                    "playlist_id": { "type": "integer" },
                    "track_ids": { "type": "array", "items": { "type": "integer" }, "maxItems": 500 },
                    "mode": { "type": "string", "enum": ["replace", "next", "add"] }
                }),
                &["zone"],
            ),
            false,
        ));
        t.push(tool(
            "control",
            "Control playback",
            "Pause, resume, skip, seek, shuffle or repeat in a zone.",
            schema(
                json!({
                    "zone": zone_prop(),
                    "action": { "type": "string", "enum": ["play", "pause", "play_pause", "stop", "next", "previous", "seek", "shuffle_on", "shuffle_off", "repeat_off", "repeat_all", "repeat_one"] },
                    "position_ms": { "type": "integer", "minimum": 0, "description": "For seek" }
                }),
                &["zone", "action"],
            ),
            false,
        ));
        t.push(tool(
            "set_volume",
            "Set volume",
            "Set a zone's volume (0–100) or change it by a step (e.g. -10). Capped at the highest volume an admin allows for AI tools, and by the person's zone limits.",
            schema(json!({ "zone": zone_prop(), "volume": { "type": "integer", "minimum": 0, "maximum": 100 }, "change": { "type": "integer", "minimum": -100, "maximum": 100 } }), &["zone"]),
            false,
        ));
        t.push(tool(
            "group_zones",
            "Group zones",
            "Join other zones into a zone, so they play the same in sync.",
            schema(json!({ "zone": zone_prop(), "with": { "type": "array", "items": zone_prop(), "minItems": 1, "maxItems": 20 } }), &["zone", "with"]),
            false,
        ));
        t.push(tool("ungroup_zone", "Ungroup", "Split a grouped zone back into its speakers' own zones.", schema(json!({ "zone": zone_prop() }), &["zone"]), false));
        if mixes_on() {
            t.push(tool(
                "start_radio",
                "Start a radio",
                "Play a radio in a zone: tracks like a track, an album or an artist (give exactly one id), replacing the queue. Hearth keeps adding similar tracks until something else is played. Ids come from search.",
                schema(json!({ "zone": zone_prop(), "track_id": { "type": "integer" }, "album_id": { "type": "integer" }, "artist_id": { "type": "integer" } }), &["zone"]),
                false,
            ));
        }
    }
    if on("library") {
        t.push(tool(
            "search",
            "Search the library",
            "Search with Hearth's search language (see the resource hearth://search-syntax). Returns matching artists, albums and tracks with their ids.",
            schema(json!({ "query": { "type": "string", "minLength": 1 }, "limit": { "type": "integer", "minimum": 1, "maximum": 100 } }), &["query"]),
            true,
        ));
        t.push(tool("get_album", "Album details", "An album with its tracks.", schema(json!({ "album_id": { "type": "integer" } }), &["album_id"]), true));
        t.push(tool("get_artist", "Artist details", "An artist with their albums.", schema(json!({ "artist_id": { "type": "integer" } }), &["artist_id"]), true));
        t.push(tool("library_stats", "Library statistics", "How many artists, albums and tracks the library has, and how long it plays.", schema(json!({}), &[]), true));
        t.push(tool(
            "listening_report",
            "Listening report",
            "The most played artists, albums, tracks or genres in a period, for the person who connected you (or everyone, for admins).",
            schema(
                json!({
                    "by": { "type": "string", "enum": ["artist", "album", "track", "genre"] },
                    "period": { "type": "string", "enum": ["today", "week", "month", "year", "7d", "30d", "365d", "all"] },
                    "measure": { "type": "string", "enum": ["plays", "time"] },
                    "whose": { "type": "string", "enum": ["me", "all"] },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 50 }
                }),
                &["by"],
            ),
            true,
        ));
        t.push(tool("for_you", "For you", "Hearth's suggestions for the person: recently played, played a lot but not lately, more like their favourites, new albums.", schema(json!({}), &[]), true));
    }
    if on("playlists") {
        t.push(tool("list_playlists", "List playlists", "The playlists the person can see, with ids.", schema(json!({}), &[]), true));
        t.push(tool(
            "create_playlist",
            "Create a playlist",
            "Make a playlist from track ids and/or a search (up to 500 tracks).",
            schema(json!({ "name": { "type": "string", "minLength": 1, "maxLength": 100 }, "track_ids": { "type": "array", "items": { "type": "integer" }, "maxItems": 500 }, "query": { "type": "string" } }), &["name"]),
            false,
        ));
        t.push(tool(
            "add_to_playlist",
            "Add to a playlist",
            "Add tracks, an album or a search's tracks to a playlist.",
            schema(
                json!({ "playlist_id": { "type": "integer" }, "track_ids": { "type": "array", "items": { "type": "integer" }, "maxItems": 500 }, "album_id": { "type": "integer" }, "query": { "type": "string" } }),
                &["playlist_id"],
            ),
            false,
        ));
    }
    if on("suggestions") {
        t.push(tool(
            "suggest_metadata_fixes",
            "Suggest library fixes",
            "Propose metadata fixes (artist name variants, album artists, genres, years, typos). They wait in Review → Suggestions until a person accepts them; nothing changes now. Track fields: title, artist, album, album_artist, track_no, disc_no, year, genre. Album fields: album, album_artist, year, genre.",
            schema(
                json!({
                    "suggestions": {
                        "type": "array", "minItems": 1, "maxItems": 50,
                        "items": schema(json!({
                            "kind": { "type": "string", "enum": ["track", "album"] },
                            "ids": { "type": "array", "items": { "type": "integer" }, "minItems": 1, "maxItems": 200 },
                            "set": { "type": "object", "description": "Field → new value" },
                            "reason": { "type": "string", "maxLength": 500 }
                        }), &["kind", "ids", "set"])
                    }
                }),
                &["suggestions"],
            ),
            false,
        ));
        t.push(tool(
            "list_suggestions",
            "List suggestions",
            "Suggestions in Review and what became of them.",
            schema(json!({ "status": { "type": "string", "enum": ["open", "accepted", "rejected", "all"] } }), &[]),
            true,
        ));
        t.push(tool(
            "get_room_correction",
            "Room correction of a speaker",
            "A speaker's room correction (EQ bands, speaker setup) and its last measurements, for explaining or advising. Speaker ids come from list_zones.",
            schema(json!({ "output": { "type": "string", "description": "A speaker (output) id" } }), &["output"]),
            true,
        ));
        t.push(tool(
            "suggest_correction",
            "Suggest a room correction",
            "Propose a speaker's room correction config (as get_room_correction shows it: enabled, bands, headroom, speaker setup). It waits in Review until a person accepts it.",
            schema(json!({ "output": { "type": "string" }, "changes": { "type": "object" }, "reason": { "type": "string", "maxLength": 1000 } }), &["output", "changes"]),
            false,
        ));
    }
    t
}

fn tool_result(v: Value) -> Value {
    json!({ "content": [{ "type": "text", "text": serde_json::to_string_pretty(&v).unwrap_or_default() }], "structuredContent": v, "isError": false })
}

fn tool_error(msg: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": msg }], "isError": true })
}

fn call_tool(params: &Value) -> Value {
    let name = params["name"].as_str().unwrap_or("");
    let args = params.get("arguments").cloned().unwrap_or(json!({}));
    if !args.is_object() {
        return tool_error("arguments must be an object");
    }
    if !tools().iter().any(|t| t["name"] == name) {
        return tool_error(&format!("unknown tool \"{name}\" (or switched off by an admin)"));
    }
    // a property the schema doesn't know is refused, as the strict schema says
    if let Some(t) = tools().into_iter().find(|t| t["name"] == name) {
        let props = t["inputSchema"]["properties"].as_object().cloned().unwrap_or_default();
        for k in args.as_object().unwrap().keys() {
            if !props.contains_key(k) {
                return tool_error(&format!("unknown argument \"{k}\""));
            }
        }
        for r in t["inputSchema"]["required"].as_array().cloned().unwrap_or_default() {
            if args.get(r.as_str().unwrap_or("")).is_none() {
                return tool_error(&format!("missing argument \"{}\"", r.as_str().unwrap_or("")));
            }
        }
    }
    match run(name, &args) {
        Ok(v) => tool_result(v),
        Err(e) => tool_error(&e.to_string()),
    }
}

fn s<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a[k].as_str()
}

fn enc(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

/// A zone by id or name (case-insensitive), with what list_zones knows of it.
fn find_zone(z: &str) -> Result<Value, Error> {
    let zones = zones::list()?;
    let lower = z.to_lowercase();
    zones
        .iter()
        .find(|x| x["id"] == z)
        .or_else(|| zones.iter().find(|x| x["name"].as_str().is_some_and(|n| n.to_lowercase() == lower)))
        .or_else(|| zones.iter().find(|x| x["outputs"].as_array().is_some_and(|o| o.iter().any(|o| o["id"] == z || o["name"].as_str().is_some_and(|n| n.to_lowercase() == lower)))))
        .cloned()
        .ok_or_else(|| Error::msg(format!("no zone \"{z}\" (see list_zones)")))
}

fn zone_volume(z: &Value) -> Option<i64> {
    let v: Vec<i64> = z["outputs"].as_array()?.iter().filter_map(|o| o["volume"].as_i64()).collect();
    (!v.is_empty()).then(|| v.iter().sum::<i64>() / v.len() as i64)
}

fn brief_zone(z: &Value) -> Value {
    let np = &z["now_playing"];
    json!({
        "id": z["id"], "name": z["name"], "state": z["state"],
        "volume": zone_volume(z),
        "now_playing": if np.is_null() { Value::Null } else { json!({ "title": np["title"], "artist": np["artist"], "album": np["album"], "album_id": np["album_id"], "track_id": np["track_id"] }) },
        "position_ms": z["position_ms"],
        "speakers": z["outputs"].as_array().map(|o| o.iter().map(|o| json!({ "id": o["id"], "name": o["name"], "volume": o["volume"] })).collect::<Vec<_>>()),
        "queue_length": z["queue"].as_array().map(|q| q.len()),
        "shuffle": z["shuffle"], "repeat": z["repeat"],
    })
}

/// Track ids of a search (for playlists), at most `limit`.
fn search_track_ids(q: &str, limit: usize) -> Result<Vec<i64>, Error> {
    let r = get(&format!("/api/query?q={}&limit={limit}", enc(q)))?;
    Ok(r["tracks"].as_array().map(|t| t.iter().filter_map(|t| t["id"].as_i64()).take(limit).collect()).unwrap_or_default())
}

fn run(name: &str, a: &Value) -> Result<Value, Error> {
    match name {
        "list_zones" => Ok(json!(zones::list()?.iter().map(brief_zone).collect::<Vec<_>>())),
        "now_playing" => match s(a, "zone") {
            Some(z) => Ok(brief_zone(&find_zone(z)?)),
            None => Ok(json!(zones::list()?.iter().filter(|z| z["state"] == "playing").map(brief_zone).collect::<Vec<_>>())),
        },
        "play" => {
            let z = find_zone(s(a, "zone").unwrap_or(""))?;
            let mode = match s(a, "mode").unwrap_or("replace") {
                "next" => "next",
                "add" => "append",
                _ => "replace",
            };
            let mut body = Map::new();
            body.insert("mode".into(), mode.into());
            let mut what = 0;
            for k in ["query", "album_id", "playlist_id", "track_ids"] {
                if let Some(v) = a.get(k) {
                    body.insert(k.into(), v.clone());
                    what += 1;
                }
            }
            if what != 1 {
                return Err(Error::msg("give exactly one of query, album_id, playlist_id or track_ids"));
            }
            let r = zones::post(z["id"].as_str().unwrap_or(""), "queue", &Value::Object(body))?;
            Ok(json!({ "zone": z["name"], "mode": mode, "result": r }))
        }
        "control" => {
            let z = find_zone(s(a, "zone").unwrap_or(""))?;
            let body = match s(a, "action").unwrap_or("") {
                "seek" => json!({ "action": "seek", "position_ms": a["position_ms"].as_u64().ok_or_else(|| Error::msg("seek needs position_ms"))? }),
                "shuffle_on" => json!({ "action": "shuffle", "enabled": true }),
                "shuffle_off" => json!({ "action": "shuffle", "enabled": false }),
                "repeat_off" => json!({ "action": "repeat", "mode": "off" }),
                "repeat_all" => json!({ "action": "repeat", "mode": "all" }),
                "repeat_one" => json!({ "action": "repeat", "mode": "one" }),
                a @ ("play" | "pause" | "play_pause" | "stop" | "next" | "previous") => json!({ "action": a }),
                other => return Err(Error::msg(format!("unknown action {other}"))),
            };
            zones::control(z["id"].as_str().unwrap_or(""), &body)?;
            Ok(brief_zone(&find_zone(z["id"].as_str().unwrap_or(""))?))
        }
        "set_volume" => {
            let z = find_zone(s(a, "zone").unwrap_or(""))?;
            let now = zone_volume(&z).unwrap_or(0);
            let want = match (a["volume"].as_i64(), a["change"].as_i64()) {
                (Some(v), _) => v,
                (None, Some(c)) => now + c,
                _ => return Err(Error::msg("give volume or change")),
            }
            .clamp(0, 100);
            let cap = settings()["volume_cap"].as_f64().unwrap_or(60.0) as i64;
            let set = want.min(cap);
            zones::control(z["id"].as_str().unwrap_or(""), &json!({ "action": "volume", "volume": set }))?;
            let note = if set < want { format!("capped at {cap} (the highest volume an admin allows for AI tools)") } else { String::new() };
            Ok(json!({ "zone": z["name"], "volume": set, "was": now, "note": note }))
        }
        "group_zones" => {
            let z = find_zone(s(a, "zone").unwrap_or(""))?;
            let mut others = Vec::new();
            for o in a["with"].as_array().cloned().unwrap_or_default() {
                let oz = find_zone(o.as_str().unwrap_or(""))?;
                if oz["id"] != z["id"] {
                    others.push(oz["id"].clone());
                }
            }
            zones::post(z["id"].as_str().unwrap_or(""), "group", &json!({ "zones": others }))?;
            Ok(json!({ "grouped": z["name"], "zones": zones::list()?.iter().map(brief_zone).collect::<Vec<_>>() }))
        }
        "ungroup_zone" => {
            let z = find_zone(s(a, "zone").unwrap_or(""))?;
            zones::post(z["id"].as_str().unwrap_or(""), "ungroup", &json!({}))?;
            Ok(json!({ "ungrouped": z["name"], "zones": zones::list()?.iter().map(brief_zone).collect::<Vec<_>>() }))
        }
        "start_radio" => {
            // the Mixes plugin keeps a radio going only for users and admins: say so before
            // anything changes (a listener can still play the album or artist)
            let role = ROLE.with(|r| r.borrow().clone());
            if !matches!(role.as_str(), "admin" | "user") {
                return Err(Error::msg("only users and admins may start a radio that keeps going; use play for the album or artist instead"));
            }
            let z = find_zone(s(a, "zone").unwrap_or(""))?;
            let seeds: Vec<(&str, i64)> = [("track", "track_id"), ("album", "album_id"), ("artist", "artist_id")].iter().filter_map(|(k, f)| a[*f].as_i64().map(|id| (*k, id))).collect();
            let &[(kind, id)] = &seeds[..] else { return Err(Error::msg("give exactly one of track_id, album_id or artist_id")) };
            let zid = z["id"].as_str().unwrap_or("");
            // the first batch from the Mixes plugin, queued with the person's rights; then the
            // plugin follows the zone and tops the queue up (as "Start radio" in the web app)
            let first = get(&format!("{MIXES_ROUTES}/radio/seed?kind={kind}&id={id}"))?;
            let ids: Vec<i64> = first["tracks"].as_array().map(|t| t.iter().filter_map(Value::as_i64).collect()).unwrap_or_default();
            if ids.is_empty() {
                return Err(Error::msg("nothing like that in the library"));
            }
            let r = zones::post(zid, "queue", &json!({ "track_ids": ids, "mode": "replace" }))?;
            if r.get("requested").is_some() {
                return Ok(
                    json!({ "zone": z["name"], "tracks": ids.len(), "note": "Party mode is on: the radio's first tracks became a request, and the radio doesn't keep going (the guests decide)." }),
                );
            }
            let note = match plugins::post(&format!("{MIXES_ROUTES}/radio/follow"), &json!({ "zone": zid, "seed": first["radio"], "tracks": ids })) {
                Ok(_) => "Playing. Hearth keeps adding similar tracks until something else is played in the zone.".to_string(),
                Err(e) => format!("Playing the first tracks, but the radio won't keep going: {e}"),
            };
            Ok(json!({ "zone": z["name"], "radio": first["radio"], "tracks": ids.len(), "note": note }))
        }
        "search" => {
            let limit = a["limit"].as_u64().unwrap_or(25).min(100) as usize;
            let r = get(&format!("/api/query?q={}&limit={}", enc(s(a, "query").unwrap_or("")), limit))?;
            let pick = |k: &str, f: &dyn Fn(&Value) -> Value| -> Value { json!(r[k].as_array().map(|v| v.iter().take(limit).map(f).collect::<Vec<_>>()).unwrap_or_default()) };
            Ok(json!({
                "artists": pick("artists", &|x| json!({ "id": x["id"], "name": x["name"] })),
                "albums": pick("albums", &|x| json!({ "id": x["id"], "title": x["title"], "artist": x["artist"], "year": x["year"] })),
                "tracks": pick("tracks", &|x| json!({ "id": x["id"], "title": x["title"], "artist": x["artist"], "album": x["album"], "album_id": x["album_id"] })),
                "total_tracks": r["total_tracks"], "total_albums": r["total_albums"], "error": r["error"],
            }))
        }
        "get_album" => get(&format!("/api/albums/{}", a["album_id"].as_i64().unwrap_or(0))),
        "get_artist" => get(&format!("/api/artists/{}", a["artist_id"].as_i64().unwrap_or(0))),
        "library_stats" => get("/api/library/stats"),
        "listening_report" => {
            let by = s(a, "by").unwrap_or("artist");
            let period = s(a, "period").unwrap_or("month");
            let measure = s(a, "measure").unwrap_or("plays");
            let whose = s(a, "whose").unwrap_or("me");
            let limit = a["limit"].as_u64().unwrap_or(10).min(50);
            get(&format!("/api/reports/top?by={by}&period={period}&measure={measure}&user={whose}&limit={limit}"))
        }
        "for_you" => get("/api/foryou"),
        "list_playlists" => {
            let r = get("/api/playlists")?;
            Ok(json!(r.as_array().map(|p| p.iter().map(|p| json!({ "id": p["id"], "name": p["name"], "tracks": p["track_count"], "owner": p["owner"] })).collect::<Vec<_>>()).unwrap_or_default()))
        }
        "create_playlist" => {
            let mut ids: Vec<i64> = a["track_ids"].as_array().map(|t| t.iter().filter_map(Value::as_i64).collect()).unwrap_or_default();
            if let Some(q) = s(a, "query") {
                ids.extend(search_track_ids(q, 500usize.saturating_sub(ids.len()))?);
            }
            let r = library::create_playlist(&json!({ "name": s(a, "name").unwrap_or("Playlist"), "track_ids": ids }))?;
            Ok(json!({ "playlist": r, "tracks": ids.len() }))
        }
        "add_to_playlist" => {
            let id = a["playlist_id"].as_i64().unwrap_or(0);
            let mut body = Map::new();
            let mut ids: Vec<i64> = a["track_ids"].as_array().map(|t| t.iter().filter_map(Value::as_i64).collect()).unwrap_or_default();
            if let Some(q) = s(a, "query") {
                ids.extend(search_track_ids(q, 500usize.saturating_sub(ids.len()))?);
            }
            body.insert("track_ids".into(), json!(ids));
            if let Some(al) = a["album_id"].as_i64() {
                body.insert("album_id".into(), al.into());
            }
            library::add_to_playlist(id, &Value::Object(body))
        }
        "suggest_metadata_fixes" => {
            let mut made = Vec::new();
            for sug in a["suggestions"].as_array().cloned().unwrap_or_default() {
                let r = suggest(&json!({
                    "kind": "metadata",
                    "target": { "kind": sug["kind"], "ids": sug["ids"] },
                    "changes": { "set": sug["set"] },
                    "reason": sug["reason"].as_str().unwrap_or(""),
                }));
                made.push(match r {
                    Ok(v) => json!({ "id": v["id"], "status": "waiting in Review" }),
                    Err(e) => json!({ "error": e.to_string() }),
                });
            }
            Ok(json!({ "suggestions": made, "note": "Nothing changed yet: a person accepts or rejects these in Review → Suggestions." }))
        }
        "list_suggestions" => get(&format!("/api/suggestions?status={}", s(a, "status").unwrap_or("open"))),
        "get_room_correction" => {
            let out = s(a, "output").unwrap_or("");
            let correction = get(&format!("/api/outputs/{}/correction", enc(out)))?;
            // the measurements live in the room correction plugin, when it's there
            let measurements = get(&format!("/api/plugins/roomcorrection/r/measurements?output={}", enc(out))).unwrap_or(Value::Null);
            Ok(json!({ "output": out, "correction": correction, "measurements": measurements }))
        }
        "suggest_correction" => {
            let r = suggest(&json!({ "kind": "correction", "target": { "output": s(a, "output").unwrap_or("") }, "changes": a["changes"], "reason": s(a, "reason").unwrap_or("") }))?;
            Ok(json!({ "id": r["id"], "status": "waiting in Review", "note": "Nothing changed yet: a person accepts it in Review → Suggestions." }))
        }
        other => Err(Error::msg(format!("unknown tool {other}"))),
    }
}

// ---------- resources and prompts ----------

fn resources() -> Vec<Value> {
    let mut r = vec![json!({ "uri": "hearth://search-syntax", "name": "search-syntax", "title": "Hearth's search language", "mimeType": "text/markdown" })];
    if on("library") {
        r.push(json!({ "uri": "hearth://library/summary", "name": "library-summary", "title": "Library summary", "mimeType": "application/json" }));
    }
    if on("control") {
        r.push(json!({ "uri": "hearth://zones", "name": "zones", "title": "Zones and what they play", "mimeType": "application/json" }));
    }
    r
}

fn read_resource(uri: &str) -> Result<Value, (i64, String)> {
    let content = |mime: &str, text: String| Ok(json!({ "contents": [{ "uri": uri, "mimeType": mime, "text": text }] }));
    match uri {
        "hearth://search-syntax" => content("text/markdown", SEARCH_SYNTAX.to_string()),
        "hearth://library/summary" if on("library") => {
            let stats = get("/api/library/stats").map_err(|e| (-32603, e.to_string()))?;
            content("application/json", stats.to_string())
        }
        "hearth://zones" if on("control") => {
            let z = zones::list().map_err(|e| (-32603, e.to_string()))?;
            content("application/json", json!(z.iter().map(brief_zone).collect::<Vec<_>>()).to_string())
        }
        _ => Err((-32002, format!("resource not found: {uri}"))),
    }
}

fn prompts() -> Vec<Value> {
    vec![
        json!({ "name": "make_playlist", "title": "Make a playlist", "description": "A playlist for a mood or an occasion, from your library", "arguments": [{ "name": "for", "description": "The mood or occasion, e.g. a rainy Sunday morning", "required": true }] }),
        json!({ "name": "tidy_artists", "title": "Tidy artist names", "description": "Find artist name variants and suggest fixes for Review" }),
        json!({ "name": "explain_room", "title": "Explain a room measurement", "description": "Explain a speaker's room correction and suggest improvements", "arguments": [{ "name": "output", "description": "The speaker id", "required": true }] }),
    ]
}

fn get_prompt(p: &Value) -> Result<Value, (i64, String)> {
    let args = &p["arguments"];
    let text = match p["name"].as_str().unwrap_or("") {
        "make_playlist" => format!(
            "Make a playlist in Hearth for: {}. Search the library with the search tool (genres, years, artists that fit), pick 20–40 tracks that flow well, and create it with create_playlist. Tell me what you chose and why.",
            args["for"].as_str().unwrap_or("any time")
        ),
        "tidy_artists" => "Look through my Hearth library for artist names that are spelled in several ways (case, \"The\", feat. credits, typos). Use search to find their tracks, then file suggest_metadata_fixes for the variants, with a short reason each. Don't change anything else; I'll review the suggestions.".to_string(),
        "explain_room" => format!(
            "Use get_room_correction for the speaker {} and explain in plain words what the measurements and the current correction show (room modes, dips, the target). Suggest an improvement with suggest_correction only if it clearly helps, and explain it.",
            args["output"].as_str().unwrap_or("?")
        ),
        other => return Err((-32602, format!("no prompt {other}"))),
    };
    Ok(json!({ "messages": [{ "role": "user", "content": { "type": "text", "text": text } }] }))
}
