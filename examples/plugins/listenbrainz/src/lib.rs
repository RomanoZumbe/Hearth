//! ListenBrainz for Hearth: every counted play (the Last.fm rule) is submitted as a listen,
//! with the token of the person whose play it was (stored by the plugin's web part as their
//! own value "token"), or the admin's token for plays without a person. What is playing now is
//! sent as "playing now". Submissions that fail are kept per person and sent again every ten
//! minutes.

use hearth_plugin::serde_json::{json, Value};
use hearth_plugin::*;

/// Listens waiting to be sent again, per person (at most this many).
const QUEUE_MAX: usize = 100;

#[plugin_fn]
pub fn init(_: String) -> FnResult<()> {
    every("retry", 600)?;
    info("ListenBrainz ready");
    Ok(())
}

#[plugin_fn]
pub fn on_event(input: String) -> FnResult<()> {
    match event(&input)? {
        Event::PlayEnded { play } if play.counted == Some(true) && wanted(&play) => {
            let listen = listen(&play, true);
            if let Some((scope, token)) = token_for(&play) {
                if submit(&token, "single", &listen).is_err() {
                    keep(scope, listen)?;
                } else {
                    count()?;
                }
            }
        }
        Event::PlayStarted { play } if setting_bool("now_playing") && wanted(&play) => {
            if let Some((_, token)) = token_for(&play) {
                let _ = submit(&token, "playing_now", &listen(&play, false));
            }
        }
        _ => {}
    }
    Ok(())
}

#[plugin_fn]
pub fn tick(name: String) -> FnResult<()> {
    if name != "retry" {
        return Ok(());
    }
    // the shared queue (plays without a person) and every person's
    for scope in queued_scopes()? {
        let waiting = kv::get(scope, "queue")?;
        let Some(items) = waiting.as_array().filter(|a| !a.is_empty()) else { continue };
        let token = match scope {
            Scope::Shared => setting_str("token"),
            Scope::User(_) => kv::get(scope, "token")?.as_str().unwrap_or("").to_string(),
        };
        if token.is_empty() {
            continue;
        }
        // ListenBrainz takes many listens at once ("import")
        if submit_many(&token, items).is_ok() {
            kv::remove(scope, "queue")?;
            for _ in items {
                count()?;
            }
        }
    }
    Ok(())
}

/// Library tracks and Hearth's streaming services; radio songs only when chosen.
fn wanted(p: &Play) -> bool {
    !p.title.is_empty() && !p.artist.is_empty() && (p.kind == "library" || p.kind == "stream" || (p.kind == "radio" && setting_bool("radio")))
}

/// Whose token: the person's own, else the admin's for plays without a person.
fn token_for(p: &Play) -> Option<(Scope, String)> {
    if let Some(id) = p.user_id {
        let t = kv::get(Scope::User(id), "token").ok()?;
        let t = t.as_str().unwrap_or("").trim().to_string();
        return (!t.is_empty()).then_some((Scope::User(id), t));
    }
    let t = setting_str("token").trim().to_string();
    (!t.is_empty()).then_some((Scope::Shared, t))
}

fn listen(p: &Play, finished: bool) -> Value {
    let mut info = json!({ "media_player": "Hearth", "submission_client": "Hearth ListenBrainz plugin", "submission_client_version": "1.0.0" });
    if let Some(d) = p.duration_ms {
        info["duration_ms"] = json!(d);
    }
    if !p.album_artist.is_empty() && p.album_artist != p.artist {
        info["release_artist_name"] = json!(p.album_artist);
    }
    let mut meta = json!({ "artist_name": p.artist, "track_name": p.title, "additional_info": info });
    if !p.album.is_empty() {
        meta["release_name"] = json!(p.album);
    }
    let mut l = json!({ "track_metadata": meta });
    if finished {
        l["listened_at"] = json!(p.started / 1000);
    }
    l
}

fn submit(token: &str, kind: &str, listen: &Value) -> Result<(), Error> {
    post(token, &json!({ "listen_type": kind, "payload": [listen] }))
}

fn submit_many(token: &str, listens: &[Value]) -> Result<(), Error> {
    post(token, &json!({ "listen_type": "import", "payload": listens }))
}

fn post(token: &str, body: &Value) -> Result<(), Error> {
    let url = format!("{}/1/submit-listens", setting_str("api_url").trim_end_matches('/'));
    let auth = format!("Token {token}");
    let res = http::post_json(&url, &[("Authorization", &auth)], body)?;
    if res.status == 200 {
        Ok(())
    } else {
        warn(&format!("ListenBrainz answered {}: {}", res.status, res.body.chars().take(200).collect::<String>()));
        Err(Error::msg(format!("HTTP {}", res.status)))
    }
}

/// Keep a listen to send again later.
fn keep(scope: Scope, listen: Value) -> Result<(), Error> {
    let mut q = kv::get(scope, "queue")?.as_array().cloned().unwrap_or_default();
    q.push(listen);
    if q.len() > QUEUE_MAX {
        q.remove(0);
    }
    kv::set(scope, "queue", &Value::Array(q))?;
    // remember whose queue to look at
    let mut who = kv::get(Scope::Shared, "queued")?.as_array().cloned().unwrap_or_default();
    let key = match scope {
        Scope::Shared => json!("shared"),
        Scope::User(id) => json!(id),
    };
    if !who.contains(&key) {
        who.push(key);
        kv::set(Scope::Shared, "queued", &Value::Array(who))?;
    }
    Ok(())
}

fn queued_scopes() -> Result<Vec<Scope>, Error> {
    let who = kv::get(Scope::Shared, "queued")?;
    Ok(who
        .as_array()
        .map(|a| a.iter().filter_map(|v| if v == "shared" { Some(Scope::Shared) } else { v.as_i64().map(Scope::User) }).collect())
        .unwrap_or_default())
}

/// How many listens were submitted (shown on the plugin's tab).
fn count() -> Result<(), Error> {
    let n = kv::get(Scope::Shared, "sent")?.as_i64().unwrap_or(0);
    kv::set(Scope::Shared, "sent", &json!(n + 1))
}
