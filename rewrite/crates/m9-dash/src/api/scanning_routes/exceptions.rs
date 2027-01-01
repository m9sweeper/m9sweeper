//! Policy, severity-override (`altSeverity`), and Gatekeeper exception management
//! along with per-exception collaboration comments.
//!
//! Security invariant: `READ_ONLY` users may submit exception requests via
//! [`create_exception`], but the server strictly forces `status = "review"` so
//! non-admins can never self-approve active exceptions.

use crate::db::Row;
use axum::{
    Json, Router,
    extract::{Path, State},
    routing::{delete, get, post, put},
};
use m9_shared::auth::Authority;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    auth::{AuthUser, record_audit},
    error::{AppError, AppResult},
    state::AppState,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExceptionCreateReq {
    title: String,
    #[serde(default)]
    reason: String,
    #[serde(default = "default_policy_type")]
    exception_type: String,
    #[serde(default = "default_active")]
    status: String,
    #[serde(default)]
    issue_identifier: String,
    #[serde(default)]
    image_match: String,
    alt_severity: Option<String>,
    start_date: chrono::NaiveDate,
    end_date: Option<chrono::NaiveDate>,
}

fn default_policy_type() -> String {
    "policy".into()
}
fn default_active() -> String {
    "active".into()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommentReq {
    exception_id: i64,
    content: String,
}

/// Lists active and review-pending exceptions (most recent 200).
async fn list_exceptions(
    State(state): State<AppState>,
    _user: AuthUser,
) -> AppResult<Json<Vec<Value>>> {
    let rows = crate::db::query(
        "SELECT id, title, reason, exception_type, status, issue_identifier, image_match, alt_severity,
                is_temp_exception, start_date, end_date
         FROM exceptions WHERE deleted_at IS NULL ORDER BY id DESC LIMIT 200",
    )
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "title": r.try_get::<String, _>("title")?,
            "reason": r.try_get::<String, _>("reason")?,
            "type": r.try_get::<String, _>("exception_type")?,
            "status": r.try_get::<String, _>("status")?,
            "issueIdentifier": r.try_get::<String, _>("issue_identifier")?,
            "imageMatch": r.try_get::<String, _>("image_match")?,
            "altSeverity": r.try_get::<Option<String>, _>("alt_severity")?,
            "isTempException": r.try_get::<bool, _>("is_temp_exception")?,
            "startDate": r.try_get::<chrono::NaiveDate, _>("start_date")?,
            "endDate": r.try_get::<Option<chrono::NaiveDate>, _>("end_date")?,
        }));
    }
    Ok(Json(out))
}

/// Creates a new exception; non-admin human users are strictly forced to `status = "review"`.
async fn create_exception(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<ExceptionCreateReq>,
) -> AppResult<Json<Value>> {
    user.require_human()?;
    let effective_status = if user.is_admin_or_above() {
        body.status
    } else {
        "review".to_string()
    };
    let id: i64 = crate::db::query_scalar(
        "INSERT INTO exceptions (title, reason, exception_type, status, issue_identifier, image_match, alt_severity, start_date, end_date)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING id",
    )
    .bind(body.title.trim())
    .bind(&body.reason)
    .bind(&body.exception_type)
    .bind(&effective_status)
    .bind(&body.issue_identifier)
    .bind(&body.image_match)
    .bind(&body.alt_severity)
    .bind(body.start_date)
    .bind(body.end_date)
    .fetch_one(&state.db)
    .await?;
    record_audit(
        &state.db,
        "exceptions",
        Some(id),
        "create",
        Some(user.id),
        json!({ "title": body.title, "status": effective_status }),
    )
    .await;
    Ok(Json(json!({ "id": id, "status": effective_status })))
}

/// Updates or approves an exception (`ADMIN` / `SUPER_ADMIN` only).
async fn update_exception(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
    Json(body): Json<ExceptionCreateReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    crate::db::query(
        "UPDATE exceptions
         SET title = $1, reason = $2, exception_type = $3, status = $4, issue_identifier = $5,
             image_match = $6, alt_severity = $7, start_date = $8, end_date = $9, updated_at = NOW()
         WHERE id = $10 AND deleted_at IS NULL",
    )
    .bind(body.title.trim())
    .bind(&body.reason)
    .bind(&body.exception_type)
    .bind(&body.status)
    .bind(&body.issue_identifier)
    .bind(&body.image_match)
    .bind(&body.alt_severity)
    .bind(body.start_date)
    .bind(body.end_date)
    .bind(id)
    .execute(&state.db)
    .await?;
    record_audit(
        &state.db,
        "exceptions",
        Some(id),
        "update",
        Some(user.id),
        json!({ "status": body.status }),
    )
    .await;
    Ok(Json(json!({ "id": id, "updated": true })))
}

/// Soft-deletes an exception (`ADMIN` / `SUPER_ADMIN` only).
async fn delete_exception(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    crate::db::query("UPDATE exceptions SET deleted_at = NOW() WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;
    record_audit(
        &state.db,
        "exceptions",
        Some(id),
        "delete",
        Some(user.id),
        json!({}),
    )
    .await;
    Ok(Json(json!({ "deleted": true })))
}

/// Lists chronological audit comments for an exception.
async fn list_comments(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(exception_id): Path<i64>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = crate::db::query(
        "SELECT id, exception_id, user_id, content, created_at
         FROM comments WHERE exception_id = $1 AND deleted_at IS NULL ORDER BY created_at ASC",
    )
    .bind(exception_id)
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "exceptionId": r.try_get::<i64, _>("exception_id")?,
            "userId": r.try_get::<i64, _>("user_id")?,
            "content": r.try_get::<String, _>("content")?,
            "createdAt": r.try_get::<chrono::DateTime<chrono::Utc>, _>("created_at")?,
        }));
    }
    Ok(Json(out))
}

/// Posts a comment on an exception (human roles only).
async fn create_comment(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<CommentReq>,
) -> AppResult<Json<Value>> {
    user.require_human()?;
    let id: i64 = crate::db::query_scalar(
        "INSERT INTO comments (exception_id, user_id, content) VALUES ($1, $2, $3) RETURNING id",
    )
    .bind(body.exception_id)
    .bind(user.id)
    .bind(body.content.trim())
    .fetch_one(&state.db)
    .await?;
    Ok(Json(json!({ "id": id })))
}

/// Soft-deletes a comment; non-admins may only delete their own comments.
async fn delete_comment(
    State(state): State<AppState>,
    user: AuthUser,
    Path(comment_id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_human()?;
    let owner_id: i64 = crate::db::query_scalar(
        "SELECT user_id FROM comments WHERE id = $1 AND deleted_at IS NULL",
    )
    .bind(comment_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("comment not found".into()))?;
    if !user.is_admin_or_above() && owner_id != user.id {
        return Err(AppError::Forbidden(
            "cannot delete another user's comment".into(),
        ));
    }
    crate::db::query("UPDATE comments SET deleted_at = NOW() WHERE id = $1")
        .bind(comment_id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "deleted": true })))
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/exceptions", get(list_exceptions))
        .route("/api/exceptions/create", post(create_exception))
        .route(
            "/api/exceptions/{id}",
            put(update_exception).delete(delete_exception),
        )
        .route("/api/comments/exception/{exceptionId}", get(list_comments))
        .route("/api/comments", post(create_comment))
        .route("/api/comments/{id}", delete(delete_comment))
}
