//! SuperAdmin CRUD for external authentication providers (OAuth2/OIDC and LDAP/AD).
//!
//! Provider configurations are encrypted at rest with XChaCha20-Poly1305.
//! Secret keys (`clientSecret`, `adminPassword`) are redacted to `"********"` on read
//! and preserved automatically on update when the placeholder is echoed back.

use crate::db::Row;
use axum::{
    Json, Router,
    extract::{Path, State},
    routing::{get, put},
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
struct ProviderUpsertRequest {
    auth_name: String,
    auth_type: String,
    provider_type: String,
    auth_config: Value,
    #[serde(default = "default_true")]
    is_active: bool,
    #[serde(default = "default_true")]
    is_redirectable: bool,
}

const fn default_true() -> bool {
    true
}

/// Replaces sensitive provider credentials with `"********"` before serializing API responses.
pub(super) fn redact_provider_config(mut cfg: Value) -> Value {
    if let Some(map) = cfg.as_object_mut() {
        for secret_key in [
            "clientSecret",
            "adminPassword",
            "client_secret",
            "admin_password",
        ] {
            if let Some(val) = map.get_mut(secret_key)
                && val.as_str().is_some_and(|s| !s.is_empty())
            {
                *val = Value::String("********".into());
            }
        }
    }
    cfg
}

/// Restores existing decrypted secrets when an update payload sends the `"********"` placeholder.
pub(super) fn merge_preserved_secrets(mut incoming: Value, existing: &Value) -> Value {
    if let (Some(inc), Some(ext)) = (incoming.as_object_mut(), existing.as_object()) {
        for secret_key in [
            "clientSecret",
            "adminPassword",
            "client_secret",
            "admin_password",
        ] {
            if inc.get(secret_key).and_then(Value::as_str) == Some("********")
                && let Some(old_val) = ext.get(secret_key)
            {
                inc.insert(secret_key.to_string(), old_val.clone());
            }
        }
    }
    incoming
}

/// Lists all external auth providers with secrets redacted (`SUPER_ADMIN` only).
async fn list_providers(
    State(state): State<AppState>,
    user: AuthUser,
) -> AppResult<Json<Vec<Value>>> {
    user.require_any(&[Authority::SuperAdmin])?;
    let rows = crate::db::query(
        "SELECT id, auth_name, auth_type, provider_type, auth_config_encrypted, is_active, is_redirectable
         FROM external_auth_config WHERE deleted_at IS NULL ORDER BY id",
    )
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let enc: String = r.try_get("auth_config_encrypted")?;
        let cfg = state
            .crypto
            .decrypt(&enc)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .map(redact_provider_config)
            .unwrap_or_else(|| json!({}));
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "authName": r.try_get::<String, _>("auth_name")?,
            "authType": r.try_get::<String, _>("auth_type")?,
            "providerType": r.try_get::<String, _>("provider_type")?,
            "authConfig": cfg,
            "isActive": r.try_get::<bool, _>("is_active")?,
            "isRedirectable": r.try_get::<bool, _>("is_redirectable")?,
        }));
    }
    Ok(Json(out))
}

/// Encrypts and persists a new external auth provider (`SUPER_ADMIN` only).
async fn create_provider(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<ProviderUpsertRequest>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin])?;
    let cfg_json = serde_json::to_string(&body.auth_config)
        .map_err(|_| AppError::BadRequest("invalid authConfig JSON".into()))?;
    let encrypted = state.crypto.encrypt(&cfg_json)?;
    let id: i64 = crate::db::query_scalar(
        "INSERT INTO external_auth_config (auth_name, auth_type, provider_type, auth_config_encrypted, is_active, is_redirectable)
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
    )
    .bind(&body.auth_name)
    .bind(&body.auth_type)
    .bind(&body.provider_type)
    .bind(&encrypted)
    .bind(body.is_active)
    .bind(body.is_redirectable)
    .fetch_one(&state.db)
    .await?;
    record_audit(
        &state.db,
        "external_auth_config",
        Some(id),
        "create",
        Some(user.id),
        json!({ "authName": body.auth_name, "authType": body.auth_type }),
    )
    .await;
    Ok(Json(json!({ "id": id })))
}

/// Updates an existing auth provider while preserving redacted secrets (`SUPER_ADMIN` only).
async fn update_provider(
    State(state): State<AppState>,
    user: AuthUser,
    Path(auth_id): Path<i64>,
    Json(body): Json<ProviderUpsertRequest>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin])?;
    let existing_cfg = crate::db::query_scalar::<_, String>(
        "SELECT auth_config_encrypted FROM external_auth_config WHERE id = $1 AND deleted_at IS NULL",
    )
    .bind(auth_id)
    .fetch_optional(&state.db)
    .await?
    .and_then(|enc| state.crypto.decrypt(&enc).ok())
    .and_then(|s| serde_json::from_str::<Value>(&s).ok())
    .unwrap_or_else(|| json!({}));

    let merged = merge_preserved_secrets(body.auth_config, &existing_cfg);
    let cfg_json = serde_json::to_string(&merged)
        .map_err(|_| AppError::BadRequest("invalid authConfig JSON".into()))?;
    let encrypted = state.crypto.encrypt(&cfg_json)?;
    crate::db::query(
        "UPDATE external_auth_config
         SET auth_name = $1, auth_type = $2, provider_type = $3, auth_config_encrypted = $4,
             is_active = $5, is_redirectable = $6, updated_at = NOW()
         WHERE id = $7 AND deleted_at IS NULL",
    )
    .bind(&body.auth_name)
    .bind(&body.auth_type)
    .bind(&body.provider_type)
    .bind(&encrypted)
    .bind(body.is_active)
    .bind(body.is_redirectable)
    .bind(auth_id)
    .execute(&state.db)
    .await?;
    record_audit(
        &state.db,
        "external_auth_config",
        Some(auth_id),
        "update",
        Some(user.id),
        json!({ "authName": body.auth_name }),
    )
    .await;
    Ok(Json(json!({ "updated": true })))
}

/// Soft-deletes and disables an external auth provider (`SUPER_ADMIN` only).
async fn delete_provider(
    State(state): State<AppState>,
    user: AuthUser,
    Path(auth_id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin])?;
    crate::db::query(
        "UPDATE external_auth_config SET deleted_at = NOW(), is_active = FALSE WHERE id = $1",
    )
    .bind(auth_id)
    .execute(&state.db)
    .await?;
    record_audit(
        &state.db,
        "external_auth_config",
        Some(auth_id),
        "delete",
        Some(user.id),
        json!({}),
    )
    .await;
    Ok(Json(json!({ "deleted": true })))
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/sign-on-method/providers",
            get(list_providers).post(create_provider),
        )
        .route(
            "/sign-on-method/providers/{authId}",
            put(update_provider).delete(delete_provider),
        )
}
