//! Synchronous plugin hooks and plugin routes (plugins plan, phase 5), as the rest of Hearth
//! calls them. Without the `plugins` feature there are no backends, and every hook is a no-op.
//!
//! A hook is an export `hook_<name>` of a backend whose manifest lists it in `[backend] hooks`
//! (with the `hooks` permission). Hearth calls the backends that handle a hook one after the
//! other, in the order of their ids, each with what the one before left:
//!
//! | hook | gets | may answer |
//! |---|---|---|
//! | `queue_add` | `{zone, mode, party, user, items: [queue items]}` | `{"veto": "why"}` or `{"keep": [indices into items]}` |
//! | `track_start`, `track_end` | the play (as the `play_started` / `play_ended` events) | nothing: they only tell |
//! | `import` | `{draft}` before a Review draft is filed | `{"veto": "why"}` or changes like a draft edit (`album`, `album_artist`, `year`, `genre`, `tracks: [{id, title, artist}]`) |
//! | `scan_track` | a track that was added or changed by a scan | `{"tags": ["name", …]}` |
//! | `search` | `{query}` | `{"results": [{title, subtitle, url}]}` |
//!
//! **Fail open:** a hook that doesn't answer within [`HOOK_TIMEOUT`], fails or answers nonsense
//! is skipped (and noted in the plugin's log), so the action goes ahead as if the plugin weren't
//! there. A backend busy with something else counts as too slow.

use std::time::Duration;

use serde_json::Value;

/// How long Hearth waits for one hook of one plugin.
pub const HOOK_TIMEOUT: Duration = Duration::from_millis(200);
/// How long Hearth waits for a plugin route.
pub const ROUTE_TIMEOUT: Duration = Duration::from_secs(6);

/// The plugins whose backends handle `hook` now (in order).
pub fn plugins_with(hook: &str) -> Vec<String> {
    #[cfg(feature = "plugins")]
    if let Some(h) = crate::wasmhost::host() {
        return h.with_hook(hook);
    }
    let _ = hook;
    Vec::new()
}

/// Whether any backend handles `hook` (cheap: to skip building the input).
pub fn has(hook: &str) -> bool {
    !plugins_with(hook).is_empty()
}

/// One plugin's answer to a hook (blocking, at most [`HOOK_TIMEOUT`]); None: skipped.
pub fn call(plugin: &str, hook: &str, input: &Value) -> Option<Value> {
    #[cfg(feature = "plugins")]
    if let Some(h) = crate::wasmhost::host() {
        let Some(export) = export_of(hook) else { return None };
        return match h.request(plugin, export, input.to_string(), HOOK_TIMEOUT) {
            Ok(out) if out.trim().is_empty() => Some(Value::Null),
            Ok(out) => match serde_json::from_str::<Value>(&out) {
                Ok(v) => Some(v),
                Err(_) => {
                    h.note(plugin, format!("hook {hook} skipped: its answer isn't JSON"));
                    None
                }
            },
            Err(e) => {
                h.note(plugin, format!("hook {hook} skipped: {e}"));
                None
            }
        };
    }
    let _ = (plugin, hook, input);
    None
}

/// Tell every backend that handles `hook`, without waiting (track_start, track_end).
pub fn notify(hook: &str, input: &Value) {
    #[cfg(feature = "plugins")]
    if let Some(h) = crate::wasmhost::host() {
        if let Some(export) = export_of(hook) {
            let plugins = h.with_hook(hook);
            if !plugins.is_empty() {
                let text = input.to_string();
                for p in plugins {
                    h.tell(&p, export, text.clone());
                }
            }
        }
    }
    let _ = (hook, input);
}

/// A plugin route: the request as JSON to its `http` export; its answer
/// (`{"status", "content_type", "body"}`).
pub async fn route(plugin: &str, req: Value, caller: Option<crate::auth::Who>) -> Result<Value, String> {
    #[cfg(feature = "plugins")]
    if let Some(h) = crate::wasmhost::host() {
        let plugin = plugin.to_string();
        let out = tokio::task::spawn_blocking(move || h.request_as(&plugin, "http", req.to_string(), ROUTE_TIMEOUT, caller)).await.map_err(|e| e.to_string())??;
        return serde_json::from_str(&out).map_err(|_| "its answer isn't JSON".to_string());
    }
    let _ = (plugin, req, caller);
    Err("plugin backends aren't part of this Hearth".into())
}

/// The export behind a hook.
#[cfg(feature = "plugins")]
fn export_of(hook: &str) -> Option<&'static str> {
    Some(match hook {
        "queue_add" => "hook_queue_add",
        "track_start" => "hook_track_start",
        "track_end" => "hook_track_end",
        "import" => "hook_import",
        "scan_track" => "hook_scan_track",
        "search" => "hook_search",
        _ => return None,
    })
}

/// A "veto" answer's reason, with the plugin named.
pub fn veto(plugin: &str, answer: &Value) -> Option<String> {
    let why = answer.get("veto")?;
    let why = why.as_str().map(str::trim).filter(|s| !s.is_empty()).unwrap_or("no reason given");
    Some(format!("the plugin {plugin} stopped this: {}", why.chars().take(200).collect::<String>()))
}

/// `queue_add`: which of `n` items stay (a `keep` answer of indices, in its order; unknown or
/// repeated indices are dropped). None: no change.
pub fn kept(answer: &Value, n: usize) -> Option<Vec<usize>> {
    let keep = answer.get("keep")?.as_array()?;
    let mut out = Vec::new();
    for i in keep.iter().filter_map(|v| v.as_u64()).map(|i| i as usize) {
        if i < n && !out.contains(&i) {
            out.push(i);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn answers() {
        assert_eq!(veto("p", &json!({ "veto": "not now" })).unwrap(), "the plugin p stopped this: not now");
        assert!(veto("p", &json!({})).is_none() && veto("p", &Value::Null).is_none());
        assert_eq!(kept(&json!({ "keep": [2, 0, 0, 9] }), 3).unwrap(), vec![2, 0]);
        assert!(kept(&json!({ "other": 1 }), 3).is_none());
    }
}
