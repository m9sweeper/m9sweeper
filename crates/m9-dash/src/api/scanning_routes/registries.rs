//! Cluster tag management and Docker container registry configuration endpoints.
//!
//! Registry passwords are encrypted at rest with XChaCha20-Poly1305 and never
//! returned on read. Sending `password: "********"` or `None` on update preserves
//! the existing encrypted credential.

use crate::db::Row;
use axum::{
    Json, Router,
    extract::{Path, State},
    routing::{delete, get, put},
};
use m9_shared::auth::Authority;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    auth::{AuthUser, record_audit},
    error::AppResult,
    state::AppState,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TagCreateReq {
    name: String,
    cluster_id: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RegistryCreateReq {
    name: String,
    hostname: String,
    #[serde(default)]
    login_required: bool,
    username: Option<String>,
    password: Option<String>,
    #[serde(default = "default_none")]
    auth_type: String,
    #[serde(default)]
    aliases: Vec<String>,
}

fn default_none() -> String {
    "NONE".into()
}

/// Lists all active cluster tags.
async fn list_tags(State(state): State<AppState>, _user: AuthUser) -> AppResult<Json<Vec<Value>>> {
    let rows = crate::db::query(
        "SELECT id, name, cluster_id FROM tags WHERE deleted_at IS NULL ORDER BY name",
    )
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "name": r.try_get::<String, _>("name")?,
            "clusterId": r.try_get::<i64, _>("cluster_id")?,
        }));
    }
    Ok(Json(out))
}

/// Creates a tag attached to a cluster (`ADMIN` / `SUPER_ADMIN` only).
async fn create_tag(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<TagCreateReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let id: i64 =
        crate::db::query_scalar("INSERT INTO tags (name, cluster_id) VALUES ($1, $2) RETURNING id")
            .bind(body.name.trim())
            .bind(body.cluster_id)
            .fetch_one(&state.db)
            .await?;
    Ok(Json(json!({ "id": id })))
}

/// Soft-deletes a cluster tag (`ADMIN` / `SUPER_ADMIN` only).
async fn delete_tag(
    State(state): State<AppState>,
    user: AuthUser,
    Path((tag_id, cluster_id)): Path<(i64, i64)>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    crate::db::query("UPDATE tags SET deleted_at = NOW() WHERE id = $1 AND cluster_id = $2")
        .bind(tag_id)
        .bind(cluster_id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "deleted": true })))
}

/// Lists configured Docker registries (passwords are intentionally omitted).
async fn list_registries(
    State(state): State<AppState>,
    _user: AuthUser,
) -> AppResult<Json<Vec<Value>>> {
    let rows = crate::db::query(
        "SELECT id, name, hostname, login_required, username, auth_type, aliases
         FROM docker_registries WHERE deleted_at IS NULL ORDER BY id",
    )
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "name": r.try_get::<String, _>("name")?,
            "hostname": r.try_get::<String, _>("hostname")?,
            "loginRequired": r.try_get::<bool, _>("login_required")?,
            "username": r.try_get::<Option<String>, _>("username")?,
            "authType": r.try_get::<String, _>("auth_type")?,
            "aliases": r.try_get::<Vec<String>, _>("aliases")?,
        }));
    }
    Ok(Json(out))
}

/// Creates a Docker registry entry, encrypting any password with XChaCha20-Poly1305.
async fn create_registry(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<RegistryCreateReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let pw_enc = match &body.password {
        Some(p) if !p.is_empty() => Some(state.crypto.encrypt(p)?),
        _ => None,
    };
    let id: i64 = crate::db::query_scalar(
        "INSERT INTO docker_registries (name, hostname, login_required, username, password_encrypted, auth_type, aliases)
         VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id",
    )
    .bind(body.name.trim())
    .bind(body.hostname.trim())
    .bind(body.login_required)
    .bind(&body.username)
    .bind(&pw_enc)
    .bind(&body.auth_type)
    .bind(&body.aliases)
    .fetch_one(&state.db)
    .await?;
    record_audit(
        &state.db,
        "docker_registries",
        Some(id),
        "create",
        Some(user.id),
        json!({ "hostname": body.hostname }),
    )
    .await;
    Ok(Json(json!({ "id": id })))
}

/// Updates a Docker registry; redacted placeholder `"********"` preserves existing encrypted password.
async fn update_registry(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
    Json(body): Json<RegistryCreateReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let pw_enc = match &body.password {
        Some(p) if !p.is_empty() && p != "********" => Some(state.crypto.encrypt(p)?),
        _ => None,
    };
    crate::db::query(
        "UPDATE docker_registries
         SET name = $1, hostname = $2, login_required = $3, username = $4,
             password_encrypted = COALESCE($5, password_encrypted),
             auth_type = $6, aliases = $7, updated_at = NOW()
         WHERE id = $8 AND deleted_at IS NULL",
    )
    .bind(body.name.trim())
    .bind(body.hostname.trim())
    .bind(body.login_required)
    .bind(&body.username)
    .bind(&pw_enc)
    .bind(&body.auth_type)
    .bind(&body.aliases)
    .bind(id)
    .execute(&state.db)
    .await?;
    record_audit(
        &state.db,
        "docker_registries",
        Some(id),
        "update",
        Some(user.id),
        json!({ "hostname": body.hostname }),
    )
    .await;
    Ok(Json(json!({ "id": id, "updated": true })))
}

/// Soft-deletes a Docker registry entry.
async fn delete_registry(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    crate::db::query("UPDATE docker_registries SET deleted_at = NOW() WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;
    record_audit(
        &state.db,
        "docker_registries",
        Some(id),
        "delete",
        Some(user.id),
        json!({}),
    )
    .await;
    Ok(Json(json!({ "deleted": true })))
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/tags", get(list_tags).post(create_tag))
        .route("/api/tags/{tagId}/{clusterId}", delete(delete_tag))
        .route(
            "/api/docker-registries",
            get(list_registries).post(create_registry),
        )
        .route(
            "/api/docker-registries/{id}",
            put(update_registry).delete(delete_registry),
        )
}
