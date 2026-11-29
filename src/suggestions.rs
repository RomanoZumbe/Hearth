//! Review → Suggestions (AI plan, phase 1): the API around [`crate::library::suggestions`].
//!
//! - `GET /api/suggestions?status=open|accepted|rejected|all`: those who may edit metadata.
//! - `POST /api/suggestions`: any person (or an admin key); plugins file theirs through the
//!   `hearth_suggest` host function instead.
//! - `POST /api/suggestions/{id}/accept`: applied through the normal edit route as the person
//!   accepting (metadata: `PATCH /api/tracks/meta` or `/api/albums/{id}/meta`; correction:
//!   `PUT /api/outputs/{id}/correction`), so permissions, write-back, the change log and undo
//!   are those of any edit.
//! - `POST /api/suggestions/{id}/reject`.

use axum::extract::{Path, Query, State};
use axum::http::{Method, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::api::{ApiError, ApiResult, AppState, blocking};
use crate::auth::Who;
use crate::events::Event;
use crate::library::suggestions::{Suggestion, validate};

pub fn routes(r: Router<AppState>) -> Router<AppState> {
    r.route("/api/suggestions", get(list).post(create)).route("/api/suggestions/{id}/accept", post(accept)).route("/api/suggestions/{id}/reject", post(reject))
}

fn bad(e: impl std::fmt::Display) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, e.to_string())
}

/// May see and decide suggestions: those who may edit metadata.
fn may_review(s: &AppState, who: &Who) -> Result<(), ApiError> {
    crate::permissions::require(s.zones.settings(), who, crate::permissions::Cap::Metadata)
}

#[derive(Deserialize)]
struct ListQuery {
    status: Option<String>,
    limit: Option<usize>,
}

async fn list(State(s): State<AppState>, axum::Extension(who): axum::Extension<Who>, Query(q): Query<ListQuery>) -> ApiResult<Value> {
    may_review(&s, &who)?;
    let status = q.status.unwrap_or_else(|| "open".into());
    if !["open", "accepted", "rejected", "all"].contains(&status.as_str()) {
        return Err(bad("status: open, accepted, rejected or all"));
    }
    let lib = s.lib.clone();
    let limit = q.limit.unwrap_or(200).min(1000);
    let v = blocking(move || lib.suggestions(&status, limit)).await?;
    let open = { s.lib.suggestions_open() };
    Ok(Json(json!({ "suggestions": v, "open": open })))
}

#[derive(Deserialize)]
pub struct NewSuggestion {
    pub kind: String,
    pub target: Value,
    pub changes: Value,
    #[serde(default)]
    pub reason: String,
}

/// File a suggestion for `who` (`source` names them, e.g. "Ann via Claude"). Shared by the API
/// and the plugin host function.
pub fn file(lib: &crate::library::Library, events: &crate::events::EventTx, who: &Who, source: &str, n: &NewSuggestion) -> Result<Suggestion, String> {
    let (target, changes) = validate(&n.kind, &n.target, &n.changes).map_err(|e| e.to_string())?;
    let before = if n.kind == "metadata" { lib.suggestion_before(&target, &changes) } else { Value::Null };
    let by = match who {
        Who::User { user, .. } => Some(user.id),
        _ => None,
    };
    let s = lib.suggestion_add(&n.kind, &target, &changes, &before, &n.reason, source, by).map_err(|e| e.to_string())?;
    let _ = events.send(Event::SuggestionsChanged { count: lib.suggestions_open() });
    Ok(s)
}

async fn create(State(s): State<AppState>, axum::Extension(who): axum::Extension<Who>, Json(n): Json<NewSuggestion>) -> ApiResult<Value> {
    if matches!(who, Who::Nobody | Who::Guest) {
        return Err(ApiError(StatusCode::FORBIDDEN, "log in to make suggestions".into()));
    }
    let (lib, events) = (s.lib.clone(), s.events.clone());
    let source = crate::activity::name_of(&who);
    let sug = blocking(move || file(&lib, &events, &who, &source, &n).map_err(|e| anyhow::anyhow!(e))).await.map_err(|e| bad(e.1))?;
    Ok(Json(json!(sug)))
}

async fn accept(State(s): State<AppState>, axum::Extension(who): axum::Extension<Who>, Path(id): Path<i64>) -> ApiResult<Value> {
    may_review(&s, &who)?;
    let lib = s.lib.clone();
    let sug = blocking(move || lib.suggestion(id)).await?.ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "no such suggestion".into()))?;
    if sug.status != "open" {
        return Err(ApiError(StatusCode::CONFLICT, format!("already {}", sug.status)));
    }
    let (method, uri, body) = match sug.kind.as_str() {
        "metadata" => {
            let set = sug.changes["set"].clone();
            let ids: Vec<i64> = sug.target["ids"].as_array().map(|a| a.iter().filter_map(Value::as_i64).collect()).unwrap_or_default();
            if sug.target["kind"] == "album" {
                // one album at a time (the album editor's route)
                let mut last = (StatusCode::OK, Value::Null);
                for a in &ids {
                    last = crate::changelog::call_logged(&who, Method::PATCH, &format!("/api/albums/{a}/meta"), Some(&json!({ "set": set }))).await;
                    if !last.0.is_success() {
                        break;
                    }
                }
                return finish(&s, &who, id, last).await;
            }
            let changes: Vec<Value> = ids.iter().map(|t| json!({ "id": t, "set": set })).collect();
            (Method::PATCH, "/api/tracks/meta".to_string(), json!({ "changes": changes }))
        }
        "correction" => {
            let out = sug.target["output"].as_str().unwrap_or_default();
            (Method::PUT, format!("/api/outputs/{out}/correction"), sug.changes.clone())
        }
        k => return Err(bad(format!("unknown kind {k}"))),
    };
    let r = crate::changelog::call_logged(&who, method, &uri, Some(&body)).await;
    finish(&s, &who, id, r).await
}

async fn finish(s: &AppState, who: &Who, id: i64, (status, body): (StatusCode, Value)) -> ApiResult<Value> {
    let by = crate::activity::name_of(who);
    let lib = s.lib.clone();
    if status.is_success() {
        blocking(move || lib.suggestion_decide(id, "accepted", &by, None)).await?;
        let _ = s.events.send(Event::SuggestionsChanged { count: s.lib.suggestions_open() });
        Ok(Json(json!({ "accepted": true })))
    } else {
        // stays open: the edit was refused (permissions, the item is gone)
        let why = body["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("the edit was refused ({status})"));
        Err(ApiError(if status == StatusCode::FORBIDDEN { StatusCode::FORBIDDEN } else { StatusCode::BAD_REQUEST }, why))
    }
}

async fn reject(State(s): State<AppState>, axum::Extension(who): axum::Extension<Who>, Path(id): Path<i64>) -> ApiResult<Value> {
    may_review(&s, &who)?;
    let lib = s.lib.clone();
    let by = crate::activity::name_of(&who);
    let found = blocking(move || {
        let Some(sug) = lib.suggestion(id)? else { return Ok(false) };
        if sug.status == "open" {
            lib.suggestion_decide(id, "rejected", &by, None)?;
        }
        Ok(true)
    })
    .await?;
    if !found {
        return Err(ApiError(StatusCode::NOT_FOUND, "no such suggestion".into()));
    }
    let _ = s.events.send(Event::SuggestionsChanged { count: s.lib.suggestions_open() });
    Ok(Json(json!({ "rejected": true })))
}
