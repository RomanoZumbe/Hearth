//! Test plugin backend for tests/api/wasmplugins.py: counts what it gets in its shared storage
//! and misbehaves on purpose when its "mode" setting says so (on the next zone change).

use hearth_plugin::serde_json::{json, Value};
use hearth_plugin::*;

fn bump(key: &str) -> Result<(), Error> {
    let n = kv::get(Scope::Shared, key)?.as_i64().unwrap_or(0);
    kv::set(Scope::Shared, key, &json!(n + 1))
}

#[plugin_fn]
pub fn init(_: String) -> FnResult<()> {
    bump("inits")?;
    every("beat", 1)?;
    if setting_str("mode") == "trap_init" {
        panic!("trapping in init, as asked");
    }
    info("wasmtest ready");
    Ok(())
}

#[plugin_fn]
pub fn on_event(input: String) -> FnResult<()> {
    let ev = raw(&input)?;
    let ty = ev["type"].as_str().unwrap_or("").to_string();
    bump("events")?;
    let mut types = kv::get(Scope::Shared, "types")?.as_array().cloned().unwrap_or_default();
    if !types.contains(&json!(ty)) && types.len() < 40 {
        types.push(json!(ty));
        kv::set(Scope::Shared, "types", &Value::Array(types))?;
    }
    if let Event::PlayEnded { play } = event(&input)? {
        kv::set(Scope::Shared, "last_play", &json!({ "title": play.title, "counted": play.counted, "heard_ms": play.heard_ms }))?;
    }
    if ty != "zone_changed" {
        return Ok(());
    }
    match setting_str("mode").as_str() {
        "trap" => panic!("trapping on a zone change, as asked"),
        "spin" => loop {
            std::hint::black_box(());
        },
        "memory" => {
            let v = vec![1u8; 200 << 20];
            std::hint::black_box(&v);
        }
        "http" => {
            let ok = match http::get(&setting_str("url_ok"), &[]) {
                Ok(r) => json!({ "status": r.status, "body": r.body }),
                Err(e) => json!({ "error": e.to_string() }),
            };
            kv::set(Scope::Shared, "http_ok", &ok)?;
            let bad = match http::get(&setting_str("url_bad"), &[]) {
                Ok(r) => json!({ "status": r.status }),
                Err(e) => json!({ "error": e.to_string() }),
            };
            kv::set(Scope::Shared, "http_bad", &bad)?;
            bump("http_rounds")?;
        }
        "notify" => {
            notify("Test plugin", "a zone changed", None)?;
            bump("notified")?;
        }
        "denied" => {
            // phase 5 calls this plugin has no permission for: refused, never a trap
            let r = |e: Result<String, Error>| match e {
                Ok(v) => json!({ "ok": v }),
                Err(e) => json!({ "error": e.to_string() }),
            };
            kv::set(
                Scope::Shared,
                "denied",
                &json!({
                    "zones": r(zones::list().map(|z| z.len().to_string())),
                    "control": r(zones::control("zone-1", &json!({ "action": "pause" })).map(|_| String::new())),
                    "library": r(get("/api/albums").map(|v| v.to_string())),
                    "outside": r(get("/api/users").map(|v| v.to_string())),
                    "levels": r(follow_levels("zone-1").map(|_| String::new())),
                    "serial": r(serial::devices().map(|d| d.len().to_string())),
                    "write": r(library::favorite(&json!({ "kind": "album", "id": 1 })).map(|v| v.to_string())),
                }),
            )?;
        }
        "nostorage" => {}
        _ => {}
    }
    Ok(())
}

#[plugin_fn]
pub fn tick(name: String) -> FnResult<()> {
    if name == "beat" {
        bump("ticks")?;
    }
    Ok(())
}
