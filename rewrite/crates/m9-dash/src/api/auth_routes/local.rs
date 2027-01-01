//! Local email/password authentication, session validation/logout,
//! authority listing, and single-use password reset & account activation flows.
//!
//! Security invariants:
//! - Failed logins are throttled via `state.login_limiter` (10 failures / 15m window).
//! - Uniform `401` messages prevent account enumeration across local vs SSO accounts.
//! - Password reset & activation tokens are claimed atomically via `UPDATE ... RETURNING`
//!   to eliminate TOCTOU replay races, and password reset never reactivates admin-disabled accounts.

use crate::db::Row;
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::IntoResponse,
    routing::{get, post},
};
use chrono::{Duration, Utc};
use m9_shared::auth::Authority;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{build_auth_cookie, create_session_cookie};
use crate::{
    auth::{AuthUser, SESSION_COOKIE_NAME, extract_cookie, load_user_by_id},
    crypto::{generate_opaque_token, hash_password, sha256_hex, verify_password},
    error::{AppError, AppResult},
    state::AppState,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LocalLoginRequest {
    email: String,
    password: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChangePasswordRequest {
    current_password: String,
    new_password: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResetPasswordEmailRequest {
    email: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TokenPasswordRequest {
    token: String,
    password: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CheckStatusResponse {
    logged_in: bool,
    user: Option<AuthUser>,
}

/// Confirms the caller's active session or API key and echoes the resolved [`AuthUser`].
async fn validate_session(user: AuthUser) -> Json<Value> {
    Json(json!({ "valid": true, "user": user }))
}

/// Unauthenticated-safe bootstrap check used by the SPA on initial page load.
async fn check_status(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Json<CheckStatusResponse> {
    if let Some(token) = extract_cookie(&headers, SESSION_COOKIE_NAME) {
        let hash = sha256_hex(&token);
        if let Ok(Some(uid)) = crate::db::query_scalar::<_, i64>(
            "SELECT user_id FROM sessions WHERE token_hash = $1 AND revoked_at IS NULL AND expires_at > NOW()",
        )
        .bind(hash)
        .fetch_optional(&state.db)
        .await
            && let Ok(user) = load_user_by_id(&state.db, uid).await
        {
            return Json(CheckStatusResponse {
                logged_in: true,
                user: Some(user),
            });
        }
    }
    Json(CheckStatusResponse {
        logged_in: false,
        user: None,
    })
}

/// Lists active login methods shown on the public login page (Local + active SSO/LDAP providers).
async fn available_providers(State(state): State<AppState>) -> AppResult<Json<Vec<Value>>> {
    let rows = crate::db::query(
        "SELECT id, auth_name, auth_type, provider_type, is_redirectable
         FROM external_auth_config WHERE is_active = TRUE AND deleted_at IS NULL ORDER BY id",
    )
    .fetch_all(&state.db)
    .await?;

    let mut out = vec![json!({
        "id": 0,
        "authName": "Local",
        "authType": "LOCAL",
        "providerType": "LOCAL",
        "isRedirectable": false
    })];
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "authName": r.try_get::<String, _>("auth_name")?,
            "authType": r.try_get::<String, _>("auth_type")?,
            "providerType": r.try_get::<String, _>("provider_type")?,
            "isRedirectable": r.try_get::<bool, _>("is_redirectable")?,
        }));
    }
    Ok(Json(out))
}

/// Lists authorities assignable by the caller (`ADMIN` only sees `ADMIN` and `READ_ONLY`).
async fn list_authorities(
    State(state): State<AppState>,
    user: AuthUser,
) -> AppResult<Json<Vec<Value>>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let rows = crate::db::query("SELECT id, type FROM authority_levels ORDER BY id")
        .fetch_all(&state.db)
        .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let id: i16 = r.try_get("id")?;
        if !user.is_super_admin() && id != Authority::Admin.id() && id != Authority::ReadOnly.id() {
            continue;
        }
        out.push(json!({
            "id": id,
            "type": r.try_get::<String, _>("type")?
        }));
    }
    Ok(Json(out))
}

/// Authenticates a `source_system = 'local'` user with Argon2id verification and brute-force throttling.
async fn local_login(
    State(state): State<AppState>,
    Json(body): Json<LocalLoginRequest>,
) -> AppResult<impl IntoResponse> {
    let email = body.email.trim();
    if email.is_empty() || body.password.is_empty() {
        return Err(AppError::Unauthorized("invalid email or password".into()));
    }
    if !state.login_limiter.check_allowed(email) {
        return Err(AppError::TooManyRequests(
            "too many failed login attempts; please try again later".into(),
        ));
    }

    let row = crate::db::query(
        "SELECT id, password_hash FROM users
         WHERE LOWER(email) = LOWER($1) AND source_system = 'local' AND is_active = TRUE AND deleted_at IS NULL",
    )
    .bind(email)
    .fetch_optional(&state.db)
    .await?;

    let Some(row) = row else {
        state.login_limiter.record_failure(email);
        return Err(AppError::Unauthorized("invalid email or password".into()));
    };

    let user_id: i64 = row.try_get("id")?;
    let pw_hash: Option<String> = row.try_get("password_hash")?;
    let Some(hash) = pw_hash else {
        // Uniform error prevents enumerating SSO or unactivated accounts
        state.login_limiter.record_failure(email);
        return Err(AppError::Unauthorized("invalid email or password".into()));
    };
    if !verify_password(&body.password, &hash) {
        state.login_limiter.record_failure(email);
        return Err(AppError::Unauthorized("invalid email or password".into()));
    }

    let (headers, user) = create_session_cookie(&state, user_id).await?;
    state.login_limiter.clear(email);
    Ok((StatusCode::OK, headers, Json(json!({ "user": user }))))
}

/// Revokes the active session token in PostgreSQL and clears the `m9_session` cookie.
async fn logout(State(state): State<AppState>, headers: HeaderMap) -> AppResult<impl IntoResponse> {
    if let Some(token) = extract_cookie(&headers, SESSION_COOKIE_NAME) {
        let hash = sha256_hex(&token);
        let _ = crate::db::query("UPDATE sessions SET revoked_at = NOW() WHERE token_hash = $1")
            .bind(hash)
            .execute(&state.db)
            .await;
    }
    let mut resp_headers = HeaderMap::new();
    if let Ok(hv) = HeaderValue::from_str(&build_auth_cookie(&state, SESSION_COOKIE_NAME, "", 0)) {
        resp_headers.insert(header::SET_COOKIE, hv);
    }
    Ok((
        StatusCode::OK,
        resp_headers,
        Json(json!({ "loggedOut": true })),
    ))
}

/// Changes a local user's password (min 12 chars) and revokes all active sessions.
async fn change_password(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<ChangePasswordRequest>,
) -> AppResult<Json<Value>> {
    if body.new_password.len() < 12 {
        return Err(AppError::BadRequest(
            "new password must be at least 12 characters".into(),
        ));
    }
    let stored: Option<String> =
        crate::db::query_scalar("SELECT password_hash FROM users WHERE id = $1")
            .bind(user.id)
            .fetch_one(&state.db)
            .await?;
    let Some(hash) = stored else {
        return Err(AppError::BadRequest(
            "password change unavailable for SSO users".into(),
        ));
    };
    if !verify_password(&body.current_password, &hash) {
        return Err(AppError::Unauthorized(
            "current password is incorrect".into(),
        ));
    }
    let new_hash = hash_password(&body.new_password)?;
    crate::db::query("UPDATE users SET password_hash = $1, updated_at = NOW() WHERE id = $2")
        .bind(new_hash)
        .bind(user.id)
        .execute(&state.db)
        .await?;
    crate::db::query(
        "UPDATE sessions SET revoked_at = NOW() WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(user.id)
    .execute(&state.db)
    .await?;
    Ok(Json(json!({ "changed": true })))
}

/// Sends a 1-hour password reset email for active local accounts (always returns `{ sent: true }` to avoid enumeration).
async fn request_password_reset(
    State(state): State<AppState>,
    Json(body): Json<ResetPasswordEmailRequest>,
) -> Json<Value> {
    if let Ok(Some(uid)) = crate::db::query_scalar::<_, i64>(
        "SELECT id FROM users WHERE LOWER(email) = LOWER($1) AND source_system = 'local' AND is_active = TRUE AND deleted_at IS NULL",
    )
    .bind(body.email.trim())
    .fetch_optional(&state.db)
    .await
    {
        let raw_token = generate_opaque_token();
        let token_hash = sha256_hex(&raw_token);
        let expires = Utc::now() + Duration::hours(1);
        let _ = crate::db::query(
            "INSERT INTO password_resets (user_id, token_hash, purpose, expires_at) VALUES ($1, $2, 'reset', $3)",
        )
        .bind(uid)
        .bind(token_hash)
        .bind(expires)
        .execute(&state.db)
        .await;
        let reset_url = format!(
            "{}/public/reset-password/{raw_token}",
            state.config.base_url.trim_end_matches('/')
        );
        let _ = state
            .mailer
            .send_html(
                body.email.trim(),
                "m9sweeper Password Reset",
                &format!("<p>Reset your m9sweeper password:</p><p><a href=\"{reset_url}\">{reset_url}</a></p>"),
            )
            .await;
    }
    Json(json!({ "sent": true }))
}

/// Atomically consumes a single-use reset or activation token inside a transaction,
/// sets the new Argon2id hash, and revokes all existing sessions.
async fn apply_token_password(
    state: &AppState,
    token: &str,
    new_password: &str,
    expected_type: &str,
) -> AppResult<Json<Value>> {
    if new_password.len() < 12 {
        return Err(AppError::BadRequest(
            "password must be at least 12 characters".into(),
        ));
    }
    let token_hash = sha256_hex(token);
    let mut tx = state.db.begin().await?;

    // Atomically claim the single-use token (eliminates TOCTOU replay window)
    let user_id: i64 = crate::db::query_scalar(
        "UPDATE password_resets
         SET used_at = NOW()
         WHERE token_hash = $1 AND purpose = $2 AND used_at IS NULL AND expires_at > NOW()
         RETURNING user_id",
    )
    .bind(&token_hash)
    .bind(expected_type)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::BadRequest("invalid or expired token".into()))?;

    let pw_hash = hash_password(new_password)?;
    let updated = if expected_type == "activate" {
        crate::db::query(
            "UPDATE users SET password_hash = $1, is_active = TRUE, updated_at = NOW()
             WHERE id = $2 AND source_system = 'local' AND deleted_at IS NULL",
        )
        .bind(&pw_hash)
        .bind(user_id)
        .execute(&mut *tx)
        .await?
    } else {
        // Password reset must NOT reactivate an admin-deactivated account
        crate::db::query(
            "UPDATE users SET password_hash = $1, updated_at = NOW()
             WHERE id = $2 AND source_system = 'local' AND is_active = TRUE AND deleted_at IS NULL",
        )
        .bind(&pw_hash)
        .bind(user_id)
        .execute(&mut *tx)
        .await?
    };

    if updated.rows_affected() == 0 {
        return Err(AppError::Forbidden(
            "account is not eligible for password reset".into(),
        ));
    }

    crate::db::query(
        "UPDATE sessions SET revoked_at = NOW() WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(user_id)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(Json(json!({ "updated": true })))
}

async fn complete_password_reset(
    State(state): State<AppState>,
    Json(body): Json<TokenPasswordRequest>,
) -> AppResult<Json<Value>> {
    apply_token_password(&state, &body.token, &body.password, "reset").await
}

async fn activate_user(
    State(state): State<AppState>,
    Json(body): Json<TokenPasswordRequest>,
) -> AppResult<Json<Value>> {
    apply_token_password(&state, &body.token, &body.password, "activate").await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/validate", get(validate_session))
        .route("/check-status", get(check_status))
        .route("/available-providers", get(available_providers))
        .route("/authorities", get(list_authorities))
        .route("/logout", post(logout))
        .route("/non-redirectable-login/local", post(local_login))
        .route("/account/change-password", post(change_password))
        .route("/account/reset-password", post(request_password_reset))
        .route(
            "/account/reset-password/post",
            post(complete_password_reset),
        )
        .route("/account/activate-user", post(activate_user))
}
