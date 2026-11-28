//! Ratings, an example Hearth plugin backend (plugins plan, phase 6): star ratings per person
//! and album in the plugin's own database (`migrations/001-ratings.sql`), joined with Hearth's
//! library, which is attached read-only as `hearth` (the `library.read` permission).
//!
//! Routes (`/api/plugins/ratings/r/…`):
//! - `GET /album/<id>`: the album's title and track count from Hearth, everyone's average, how
//!   many rated it, and your own stars.
//! - `PUT /album/<id>` `{"stars": 1..5}` (0 removes yours): people only.
//! - `GET /top`: the best rated albums, with their titles.

use hearth_plugin::serde_json::{json, Value};
use hearth_plugin::*;

fn album_id(path: &str) -> Option<i64> {
    path.strip_prefix("/album/")?.parse().ok()
}

fn album(id: i64, me: Option<i64>) -> Result<Value, Error> {
    let a = db::query(
        "SELECT a.title, (SELECT count(*) FROM hearth.tracks t WHERE t.album_id = a.id) FROM hearth.albums a WHERE a.id = ?1",
        &[json!(id)],
    )?;
    let Some(row) = a.rows.first() else { return Ok(Value::Null) };
    let r = db::query("SELECT avg(stars), count(*) FROM ratings WHERE album_id = ?1", &[json!(id)])?;
    let (avg, count) = r.rows.first().map(|x| (x[0].clone(), x[1].clone())).unwrap_or((Value::Null, json!(0)));
    let mine = match me {
        Some(u) => db::query("SELECT stars FROM ratings WHERE album_id = ?1 AND user_id = ?2", &[json!(id), json!(u)])?.rows.first().map(|x| x[0].clone()).unwrap_or(Value::Null),
        None => Value::Null,
    };
    Ok(json!({ "album_id": id, "title": row[0], "tracks": row[1], "average": avg, "count": count, "mine": mine }))
}

#[plugin_fn]
pub fn http(input: String) -> FnResult<String> {
    let req = Request::parse(&input)?;
    let me = req.user_id();
    if req.path == "/top" && req.method == "GET" {
        let r = db::query(
            "SELECT r.album_id, a.title, avg(r.stars) AS average, count(*) AS count
               FROM ratings r JOIN hearth.albums a ON a.id = r.album_id
              GROUP BY r.album_id ORDER BY average DESC, count DESC LIMIT 20",
            &[],
        )?;
        return Ok(respond(200, &json!(r.objects())));
    }
    let Some(id) = album_id(&req.path) else { return Ok(respond(404, &json!({ "error": "no such route" }))) };
    match req.method.as_str() {
        "GET" => {
            let a = album(id, me)?;
            Ok(if a.is_null() { respond(404, &json!({ "error": "no such album" })) } else { respond(200, &a) })
        }
        "PUT" => {
            let Some(user) = me else { return Ok(respond(403, &json!({ "error": "only people can rate" }))) };
            let stars = req.json()["stars"].as_i64().unwrap_or(-1);
            if !(0..=5).contains(&stars) {
                return Ok(respond(400, &json!({ "error": "stars: 1 to 5, or 0 to remove yours" })));
            }
            if album(id, None)?.is_null() {
                return Ok(respond(404, &json!({ "error": "no such album" })));
            }
            if stars == 0 {
                db::exec("DELETE FROM ratings WHERE user_id = ?1 AND album_id = ?2", &[json!(user), json!(id)])?;
            } else {
                db::exec(
                    "INSERT INTO ratings (user_id, album_id, stars) VALUES (?1, ?2, ?3)
                     ON CONFLICT (user_id, album_id) DO UPDATE SET stars = excluded.stars, rated_at = strftime('%s', 'now')",
                    &[json!(user), json!(id), json!(stars)],
                )?;
            }
            Ok(respond(200, &album(id, Some(user))?))
        }
        _ => Ok(respond(405, &json!({ "error": "GET or PUT" }))),
    }
}
