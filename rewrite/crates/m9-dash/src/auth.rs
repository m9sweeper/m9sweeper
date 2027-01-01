//! Axum `AuthUser` request extractor, RBAC authority guards, and immutable `audit_logs` writer.
//!
//! Supported authentication credentials (evaluated in strict precedence order):
//! 1. `X-API-Key: m9s_<prefix>.<secret>` header
//! 2. `Authorization: Bearer <api_key_or_session_token>` header
//! 3. `?key=` query string strictly restricted to `POST` legacy webhook ingestion paths
//! 4. `m9_session` HttpOnly browser session cookie

use crate::db::{PgPool, Row};
use axum::{
    extract::{FromRequestParts, Query},
    http::{HeaderMap, Method, header, request::Parts},
};
use m9_shared::auth::Authority;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    crypto::{constant_time_eq_hex, sha256_hex},
    error::{AppError, AppResult},
    state::AppState,
};

pub const SESSION_COOKIE_NAME: &str = "m9_session";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthUser {
    pub id: i64,
    pub email: String,
    pub first_name: String,
    pub last_name: String,
    pub authorities: Vec<Authority>,
}

impl AuthUser {
    pub fn has_any(&self, allowed: &[Authority]) -> bool {
        self.authorities.iter().any(|a| allowed.contains(a))
    }

    pub fn require_any(&self, allowed: &[Authority]) -> AppResult<()> {
        if self.has_any(allowed) {
            Ok(())
        } else {
            Err(AppError::Forbidden(
                "insufficient authority for this action".to_string(),
            ))
        }
    }

    pub fn is_super_admin(&self) -> bool {
        self.authorities.contains(&Authority::SuperAdmin)
    }

    pub fn is_admin_or_above(&self) -> bool {
        self.authorities.iter().any(|a| a.is_admin_or_above())
    }

    pub fn is_human(&self) -> bool {
        self.has_any(&[Authority::SuperAdmin, Authority::Admin, Authority::ReadOnly])
    }

    /// Requires a human UI/API role (`SUPER_ADMIN`, `ADMIN`, or `READ_ONLY`), blocking machine-only
    /// service accounts (`TRAWLER`, `FALCO`, `KUBE_BENCH`, `KUBE_HUNTER`) from reading or mutating
    /// human control-plane resources.
    pub fn require_human(&self) -> AppResult<()> {
        self.require_any(&[Authority::SuperAdmin, Authority::Admin, Authority::ReadOnly])
    }
}

fn parse_authority(raw: &str) -> Option<Authority> {
    match raw {
        "SUPER_ADMIN" => Some(Authority::SuperAdmin),
        "ADMIN" => Some(Authority::Admin),
        "READ_ONLY" => Some(Authority::ReadOnly),
        "TRAWLER" => Some(Authority::Trawler),
        "FALCO" => Some(Authority::Falco),
        "KUBE_BENCH" => Some(Authority::KubeBench),
        "KUBE_HUNTER" => Some(Authority::KubeHunter),
        _ => None,
    }
}

pub fn extract_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    for pair in raw.split(';') {
        let trimmed = pair.trim();
        if let Some((k, v)) = trimmed.split_once('=')
            && k.trim() == name
            && !v.trim().is_empty()
        {
            return Some(v.trim().to_string());
        }
    }
    None
}

#[derive(Deserialize)]
struct KeyQuery {
    key: Option<String>,
}

pub async fn load_user_by_id(pool: &PgPool, user_id: i64) -> AppResult<AuthUser> {
    let row = crate::db::query(
        "SELECT id, email, first_name, last_name FROM users WHERE id = $1 AND is_active = TRUE AND deleted_at IS NULL",
    )
    .bind(user_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::Unauthorized("user account inactive or not found".into()))?;

    let role_rows = crate::db::query(
        "SELECT al.type FROM user_authorities ua
         JOIN authority_levels al ON al.id = ua.authority_id
         WHERE ua.user_id = $1 AND ua.active = TRUE",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;

    let authorities: Vec<Authority> = role_rows
        .into_iter()
        .filter_map(|r| r.try_get::<String, _>("type").ok())
        .filter_map(|s| parse_authority(&s))
        .collect();

    Ok(AuthUser {
        id: row.try_get("id")?,
        email: row.try_get("email")?,
        first_name: row.try_get("first_name")?,
        last_name: row.try_get("last_name")?,
        authorities,
    })
}

async fn authenticate_api_key(pool: &PgPool, raw_key: &str) -> AppResult<AuthUser> {
    let Some((prefix, _)) = raw_key.split_once('.') else {
        return Err(AppError::Unauthorized("invalid api key format".into()));
    };
    let row = crate::db::query(
        "SELECT id, user_id, key_hash FROM api_keys WHERE key_prefix = $1 AND is_active = TRUE AND deleted_at IS NULL",
    )
    .bind(prefix)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::Unauthorized("invalid api key".into()))?;

    let stored_hash: String = row.try_get("key_hash")?;
    let provided_hash = sha256_hex(raw_key);
    if !constant_time_eq_hex(&provided_hash, &stored_hash) {
        return Err(AppError::Unauthorized("invalid api key".into()));
    }

    let key_id: i64 = row.try_get("id")?;
    let user_id: i64 = row.try_get("user_id")?;
    let _ = crate::db::query("UPDATE api_keys SET last_used_at = NOW() WHERE id = $1")
        .bind(key_id)
        .execute(pool)
        .await;

    load_user_by_id(pool, user_id).await
}

async fn authenticate_session(pool: &PgPool, raw_token: &str) -> AppResult<AuthUser> {
    let hash = sha256_hex(raw_token);
    let row = crate::db::query(
        "SELECT user_id FROM sessions WHERE token_hash = $1 AND revoked_at IS NULL AND expires_at > NOW()",
    )
    .bind(hash)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::Unauthorized("session expired or invalid".into()))?;

    let user_id: i64 = row.try_get("user_id")?;
    load_user_by_id(pool, user_id).await
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        // 1. X-API-Key header
        if let Some(key) = parts
            .headers
            .get("x-api-key")
            .and_then(|v| v.to_str().ok())
            .filter(|v| !v.is_empty())
        {
            return authenticate_api_key(&state.db, key).await;
        }

        // 2. Authorization: Bearer <api_key_or_session>
        if let Some(auth_hdr) = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            && let Some(token) = auth_hdr.strip_prefix("Bearer ")
        {
            if token.starts_with("m9s_") {
                return authenticate_api_key(&state.db, token).await;
            }
            return authenticate_session(&state.db, token).await;
        }

        // 3. Query `?key=` ONLY for POST webhook ingestion paths (Falco/kube-bench/kube-hunter/pentest)
        // to prevent API key leakage via URLs on human control-plane endpoints.
        let full_path = parts.uri.path();
        let allow_query_key = parts.method == Method::POST
            && ((full_path.starts_with("/api/falco/") && full_path.ends_with("/create"))
                || full_path.starts_with("/api/kube-bench/")
                || full_path.starts_with("/api/kubehunter/")
                || full_path.starts_with("/api/cluster-pentest/"));
        if allow_query_key
            && let Ok(Query(q)) = Query::<KeyQuery>::from_request_parts(parts, state).await
            && let Some(key) = q.key.filter(|k| !k.is_empty())
        {
            return authenticate_api_key(&state.db, &key).await;
        }

        // 4. HttpOnly browser session cookie
        if let Some(cookie_token) = extract_cookie(&parts.headers, SESSION_COOKIE_NAME) {
            return authenticate_session(&state.db, &cookie_token).await;
        }

        Err(AppError::Unauthorized("authentication required".into()))
    }
}

/// Records an immutable audit trail entry for mutating operations.
pub async fn record_audit(
    pool: &PgPool,
    entity_type: &str,
    entity_id: Option<i64>,
    event_type: &str,
    user_id: Option<i64>,
    data: Value,
) {
    if let Err(err) = crate::db::query(
        "INSERT INTO audit_logs (entity_type, entity_id, event_type, data, user_id)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(entity_type)
    .bind(entity_id)
    .bind(event_type)
    .bind(data)
    .bind(user_id)
    .execute(pool)
    .await
    {
        tracing::warn!(error = %err, entity_type, event_type, "failed to write audit log");
    }
}
