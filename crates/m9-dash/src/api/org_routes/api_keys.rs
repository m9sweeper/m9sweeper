//! SuperAdmin API key management (`m9s_<prefix>.<secret>`).
//!
//! Only the SHA-256 hash and public prefix are persisted in PostgreSQL; the full
//! secret is revealed strictly once on creation.

use crate::db::Row;
use axum::{
    Json, Router,
    extract::{Path, State},
    routing::get,
};
use m9_shared::auth::Authority;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    auth::{AuthUser, record_audit},
    crypto::generate_api_key,
    error::{AppError, AppResult},
    state::AppState,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ApiKeyCreateReq {
    name: String,
    user_id: Option<i64>,
    #[serde(default = "default_true")]
    is_active: bool,
}

const fn default_true() -> bool {
    true
}

/// Lists all active/revoked API key metadata records (`SUPER_ADMIN` only; hashes excluded).
async fn list_api_keys(
    State(state): State<AppState>,
    user: AuthUser,
) -> AppResult<Json<Vec<Value>>> {
    user.require_any(&[Authority::SuperAdmin])?;
    let rows = crate::db::query(
        "SELECT id, name, key_prefix, user_id, is_active, last_used_at, created_at
         FROM api_keys WHERE deleted_at IS NULL ORDER BY id DESC",
    )
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "name": r.try_get::<String, _>("name")?,
            "keyPrefix": r.try_get::<String, _>("key_prefix")?,
            "userId": r.try_get::<i64, _>("user_id")?,
            "isActive": r.try_get::<bool, _>("is_active")?,
            "lastUsedAt": r.try_get::<Option<chrono::DateTime<chrono::Utc>>, _>("last_used_at")?,
            "createdAt": r.try_get::<chrono::DateTime<chrono::Utc>, _>("created_at")?,
        }));
    }
    Ok(Json(out))
}

/// Fetches metadata for a single API key (`SUPER_ADMIN` only).
async fn get_api_key(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin])?;
    let r = crate::db::query(
        "SELECT id, name, key_prefix, user_id, is_active, last_used_at, created_at
         FROM api_keys WHERE id = $1 AND deleted_at IS NULL",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("API key not found".into()))?;
    Ok(Json(json!({
        "id": r.try_get::<i64, _>("id")?,
        "name": r.try_get::<String, _>("name")?,
        "keyPrefix": r.try_get::<String, _>("key_prefix")?,
        "userId": r.try_get::<i64, _>("user_id")?,
        "isActive": r.try_get::<bool, _>("is_active")?,
        "lastUsedAt": r.try_get::<Option<chrono::DateTime<chrono::Utc>>, _>("last_used_at")?,
        "createdAt": r.try_get::<chrono::DateTime<chrono::Utc>, _>("created_at")?,
    })))
}

/// Creates a new API key bound to an active owner user and returns the one-time secret.
async fn create_api_key(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<ApiKeyCreateReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin])?;
    let owner_id = body.user_id.unwrap_or(user.id);
    let owner_exists: bool = crate::db::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM users WHERE id = $1 AND is_active = TRUE AND deleted_at IS NULL)",
    )
    .bind(owner_id)
    .fetch_one(&state.db)
    .await?;
    if !owner_exists {
        return Err(AppError::BadRequest(
            "target API key owner user does not exist or is inactive".into(),
        ));
    }
    let (prefix, full_secret, hash) = generate_api_key();
    let id: i64 = crate::db::query_scalar(
        "INSERT INTO api_keys (name, key_prefix, key_hash, user_id, is_active)
         VALUES ($1, $2, $3, $4, $5) RETURNING id",
    )
    .bind(&body.name)
    .bind(&prefix)
    .bind(&hash)
    .bind(owner_id)
    .bind(body.is_active)
    .fetch_one(&state.db)
    .await?;

    record_audit(
        &state.db,
        "api_keys",
        Some(id),
        "create",
        Some(user.id),
        json!({ "name": body.name, "keyPrefix": prefix, "ownerUserId": owner_id }),
    )
    .await;

    Ok(Json(json!({
        "id": id,
        "name": body.name,
        "keyPrefix": prefix,
        "apiKey": full_secret
    })))
}

/// Updates an API key's name, active toggle, or owner user (`SUPER_ADMIN` only).
async fn update_api_key(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
    Json(body): Json<ApiKeyCreateReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin])?;
    crate::db::query(
        "UPDATE api_keys SET name = $1, is_active = $2, user_id = COALESCE($3, user_id), updated_at = NOW()
         WHERE id = $4 AND deleted_at IS NULL",
    )
    .bind(&body.name)
    .bind(body.is_active)
    .bind(body.user_id)
    .bind(id)
    .execute(&state.db)
    .await?;
    record_audit(
        &state.db,
        "api_keys",
        Some(id),
        "update",
        Some(user.id),
        json!({ "name": body.name, "isActive": body.is_active }),
    )
    .await;
    Ok(Json(json!({ "id": id, "updated": true })))
}

/// Soft-deletes and deactivates an API key (`SUPER_ADMIN` only).
async fn delete_api_key(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin])?;
    crate::db::query("UPDATE api_keys SET deleted_at = NOW(), is_active = FALSE WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;
    record_audit(
        &state.db,
        "api_keys",
        Some(id),
        "delete",
        Some(user.id),
        json!({}),
    )
    .await;
    Ok(Json(json!({ "id": id, "deleted": true })))
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/api-key", get(list_api_keys).post(create_api_key))
        .route(
            "/api/api-key/{id}",
            get(get_api_key).put(update_api_key).delete(delete_api_key),
        )
}
