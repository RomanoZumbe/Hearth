//! Test plugin backend for tests/api/wasmhooks.py: answers every hook as its settings say,
//! counts the hooks that only tell, and has routes that report what its database may reach.

use hearth_plugin::serde_json::{json, Value};
use hearth_plugin::*;

fn bump(key: &str) -> Result<(), Error> {
    let n = kv::get(Scope::Shared, key)?.as_i64().unwrap_or(0);
    kv::set(Scope::Shared, key, &json!(n + 1))
}

#[plugin_fn]
pub fn init(_: String) -> FnResult<()> {
    bump("inits")?;
    Ok(())
}

#[plugin_fn]
pub fn hook_queue_add(input: String) -> FnResult<String> {
    let q: Value = serde_json::from_str(&input)?;
    let n = q["items"].as_array().map_or(0, |a| a.len());
    Ok(match setting_str("queue").as_str() {
        "veto" => hooks::veto("hooktest says no"),
        "drop_first" => hooks::keep(&(1..n).collect::<Vec<_>>()),
        "slow" => {
            // longer than Hearth waits (200 ms): a recursive count in the database
            let _ = db::query("WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 5000000) SELECT count(*) FROM c", &[]);
            hooks::veto("too late to matter")
        }
        _ => hooks::pass(),
    })
}

#[plugin_fn]
pub fn hook_track_start(_: String) -> FnResult<String> {
    bump("track_start")?;
    Ok(String::new())
}

#[plugin_fn]
pub fn hook_track_end(_: String) -> FnResult<String> {
    bump("track_end")?;
    Ok(String::new())
}

#[plugin_fn]
pub fn hook_import(input: String) -> FnResult<String> {
    let suffix = setting_str("import_suffix");
    if suffix.is_empty() {
        return Ok(hooks::pass());
    }
    let d: Value = serde_json::from_str(&input)?;
    let album = d["draft"]["album"].as_str().unwrap_or("");
    Ok(json!({ "album": format!("{album}{suffix}") }).to_string())
}

#[plugin_fn]
pub fn hook_scan_track(_: String) -> FnResult<String> {
    let tag = setting_str("tag");
    Ok(if tag.is_empty() { hooks::pass() } else { hooks::tags(&[&tag]) })
}

#[plugin_fn]
pub fn hook_search(input: String) -> FnResult<String> {
    let q: Value = serde_json::from_str(&input)?;
    let text = q["query"].as_str().unwrap_or("");
    Ok(hooks::results(&[(&format!("Hooked: {text}"), "from hooktest", "#/search")]))
}

/// A query's first value, or its error.
fn one(sql: &str) -> Value {
    match db::query(sql, &[]) {
        Ok(r) => r.rows.first().and_then(|row| row.first()).cloned().unwrap_or(Value::Null),
        Err(e) => json!({ "error": e.to_string() }),
    }
}

fn exec(sql: &str) -> Value {
    match db::exec(sql, &[]) {
        Ok((n, _)) => json!(n),
        Err(e) => json!({ "error": e.to_string() }),
    }
}

#[plugin_fn]
pub fn http(input: String) -> FnResult<String> {
    let req = Request::parse(&input)?;
    Ok(match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/hello") => respond(200, &json!({ "user": req.user, "role": req.role, "query": req.query })),
        ("POST", "/echo") => respond(201, &json!({ "got": req.json() })),
        // library.write: tag an album, make a playlist, add a favourite; and try what plugins may not
        ("POST", "/library") => {
            let album = req.json()["album_id"].as_i64().unwrap_or(0);
            let r = |e: Result<Value, Error>| match e {
                Ok(v) => json!({ "ok": v }),
                Err(e) => json!({ "error": e.to_string() }),
            };
            let pl = library::create_playlist(&json!({ "name": "Plugin list" }));
            let pl_id = pl.as_ref().ok().and_then(|v| v["id"].as_i64()).unwrap_or(0);
            respond(
                200,
                &json!({
                    "tag": r(library::tag("album", album, &json!({ "name": "From plugin" }))),
                    "playlist": r(pl),
                    "add": r(library::add_to_playlist(pl_id, &json!({ "album_id": album }))),
                    "favorite": r(library::favorite(&json!({ "kind": "album", "id": album }))),
                    "delete_playlist": r(library::send_raw("DELETE", &format!("/api/playlists/{pl_id}"), None)),
                    "metadata": r(library::send_raw("PATCH", &format!("/api/albums/{album}/meta"), Some(&json!({ "title": "x" })))),
                }),
            )
        }
        ("GET", "/stats") => respond(
            200,
            &json!({
                "track_start": kv::get(Scope::Shared, "track_start")?,
                "track_end": kv::get(Scope::Shared, "track_end")?,
                "inits": kv::get(Scope::Shared, "inits")?,
            }),
        ),
        ("GET", "/db") => respond(
            200,
            &json!({
                "tracks": one("SELECT count(*) FROM hearth.tracks"),
                "join": one("SELECT count(*) FROM hearth.tracks t JOIN hearth.albums a ON a.id = t.album_id"),
                "users": one("SELECT count(*) FROM hearth.users"),
                "settings": one("SELECT count(*) FROM hearth.kv"),
                "sessions": one("SELECT count(*) FROM hearth.sessions"),
                "plays": one("SELECT count(*) FROM hearth.plays"),
                "write_hearth": exec("UPDATE hearth.tracks SET title = 'x'"),
                "drop_hearth": exec("DROP TABLE hearth.tracks"),
                "attach": exec("ATTACH DATABASE 'other.db' AS other"),
                "pragma": one("PRAGMA hearth.table_info(users)"),
                "migrations": one("SELECT count(*) FROM _hearth_migrations"),
                "seed": one("SELECT count(*) FROM notes WHERE text = 'seed'"),
                "own_write": exec("INSERT INTO notes (text) VALUES ('more')"),
            }),
        ),
        _ => respond(404, &json!({ "error": format!("no route {} {}", req.method, req.path) })),
    })
}
