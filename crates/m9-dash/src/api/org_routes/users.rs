//! User management, strict RBAC role-assignment guards, invitation emails, and self-service profile routes.
//!
//! Security invariants:
//! - Every DTO uses `#[serde(deny_unknown_fields)]` to block mass-assignment attacks.
//! - [`validate_role_assignment`] prevents `ADMIN` from granting `SUPER_ADMIN` or machine service roles
//!   (`TRAWLER`, `FALCO`, `KUBE_BENCH`, `KUBE_HUNTER`), prevents modifying SuperAdmin/service accounts,
//!   and blocks any user from deactivating themselves or altering their own roles.
//! - Deactivating a user or modifying another user's roles immediately revokes all active browser sessions.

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
    crypto::{generate_opaque_token, hash_password, sha256_hex},
    error::{AppError, AppResult},
    state::AppState,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UserCreateReq {
    first_name: String,
    last_name: String,
    email: String,
    #[serde(default)]
    phone: String,
    password: Option<String>,
    #[serde(default)]
    authorities: Vec<i16>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UserUpdateReq {
    first_name: String,
    last_name: String,
    #[serde(default)]
    phone: String,
    #[serde(default = "default_true")]
    is_active: bool,
    #[serde(default)]
    authorities: Vec<i16>,
}

/// Strictly bounded self-service profile DTO (`deny_unknown_fields` blocks `authorities`/`isActive`/`email`).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ProfileUpdateReq {
    first_name: String,
    last_name: String,
    #[serde(default)]
    phone: String,
}

const fn default_true() -> bool {
    true
}

/// Validates user role assignment & privilege boundaries for `create_user` and `update_user`.
///
/// Enforced rules:
/// - Every authority ID must be a known role (`1..=7`).
/// - Non-SuperAdmin `ADMIN` users may ONLY assign `ADMIN` (2) and `READ_ONLY` (3), and may NOT
///   modify accounts holding `SUPER_ADMIN` (1) or machine service roles (`4..=7`).
/// - No user may self-modify their own roles or deactivate themselves via `PUT /api/users/{id}`.
pub fn validate_role_assignment(
    actor: &AuthUser,
    target_id: Option<i64>,
    target_existing_roles: &[i16],
    requested_roles: &[i16],
    requested_is_active: Option<bool>,
) -> AppResult<()> {
    for &rid in requested_roles {
        if !(1..=7).contains(&rid) {
            return Err(AppError::BadRequest(format!("invalid authority id: {rid}")));
        }
    }

    if let Some(tid) = target_id
        && tid == actor.id
    {
        if requested_is_active == Some(false) {
            return Err(AppError::Forbidden(
                "cannot deactivate your own account".into(),
            ));
        }
        if !requested_roles.is_empty() {
            let mut cur = target_existing_roles.to_vec();
            cur.sort_unstable();
            cur.dedup();
            let mut req = requested_roles.to_vec();
            req.sort_unstable();
            req.dedup();
            if cur != req {
                return Err(AppError::Forbidden(
                    "cannot modify your own authorities".into(),
                ));
            }
        }
    }

    if !actor.is_super_admin() {
        let is_privileged_or_service =
            |rid: i16| rid == Authority::SuperAdmin.id() || (4..=7).contains(&rid);
        if target_existing_roles
            .iter()
            .copied()
            .any(is_privileged_or_service)
        {
            return Err(AppError::Forbidden(
                "only SuperAdmin can modify SuperAdmin or service-role accounts".into(),
            ));
        }
        if requested_roles
            .iter()
            .copied()
            .any(is_privileged_or_service)
        {
            return Err(AppError::Forbidden(
                "only SuperAdmin can assign SuperAdmin or service roles".into(),
            ));
        }
    }

    Ok(())
}

/// Lists all non-deleted users with their aggregated active authority IDs.
async fn list_users(State(state): State<AppState>, user: AuthUser) -> AppResult<Json<Vec<Value>>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let rows = crate::db::query(
        "SELECT u.id, u.first_name, u.last_name, u.email, u.phone, u.is_active, u.source_system,
                COALESCE(ARRAY_AGG(ua.authority_id) FILTER (WHERE ua.active = TRUE), ARRAY[]::SMALLINT[]) AS roles
         FROM users u
         LEFT JOIN user_authorities ua ON ua.user_id = u.id
         WHERE u.deleted_at IS NULL
         GROUP BY u.id
         ORDER BY u.id",
    )
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "firstName": r.try_get::<String, _>("first_name")?,
            "lastName": r.try_get::<String, _>("last_name")?,
            "email": r.try_get::<String, _>("email")?,
            "phone": r.try_get::<String, _>("phone")?,
            "isActive": r.try_get::<bool, _>("is_active")?,
            "sourceSystem": r.try_get::<String, _>("source_system")?,
            "authorities": r.try_get::<Vec<i16>, _>("roles")?,
        }));
    }
    Ok(Json(out))
}

/// Lightweight directory listing of active users for owner/assignee dropdowns.
async fn load_all_active_users(
    State(state): State<AppState>,
    user: AuthUser,
) -> AppResult<Json<Vec<Value>>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let rows = crate::db::query(
        "SELECT id, first_name, last_name, email FROM users WHERE is_active = TRUE AND deleted_at IS NULL ORDER BY email",
    )
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "firstName": r.try_get::<String, _>("first_name")?,
            "lastName": r.try_get::<String, _>("last_name")?,
            "email": r.try_get::<String, _>("email")?,
        }));
    }
    Ok(Json(out))
}

/// Fetches a single user account and its active authority IDs.
async fn get_user_by_id(
    State(state): State<AppState>,
    user: AuthUser,
    Path(user_id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let r = crate::db::query(
        "SELECT u.id, u.first_name, u.last_name, u.email, u.phone, u.is_active, u.source_system,
                COALESCE(ARRAY_AGG(ua.authority_id) FILTER (WHERE ua.active = TRUE), ARRAY[]::SMALLINT[]) AS roles
         FROM users u
         LEFT JOIN user_authorities ua ON ua.user_id = u.id
         WHERE u.id = $1 AND u.deleted_at IS NULL
         GROUP BY u.id",
    )
    .bind(user_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("user not found".into()))?;

    Ok(Json(json!({
        "id": r.try_get::<i64, _>("id")?,
        "firstName": r.try_get::<String, _>("first_name")?,
        "lastName": r.try_get::<String, _>("last_name")?,
        "email": r.try_get::<String, _>("email")?,
        "phone": r.try_get::<String, _>("phone")?,
        "isActive": r.try_get::<bool, _>("is_active")?,
        "sourceSystem": r.try_get::<String, _>("source_system")?,
        "authorities": r.try_get::<Vec<i16>, _>("roles")?,
    })))
}

/// Creates a local user with either an Argon2id-hashed password (min 12 chars) or a 24h email activation link.
async fn create_user(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<UserCreateReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let email = body.email.trim();
    if email.is_empty() || !email.contains('@') || email.len() > 254 {
        return Err(AppError::BadRequest("valid email address required".into()));
    }
    validate_role_assignment(&user, None, &[], &body.authorities, Some(true))?;
    let pw_hash = match &body.password {
        Some(p) if !p.is_empty() => {
            if p.len() < 12 {
                return Err(AppError::BadRequest(
                    "password must be at least 12 characters".into(),
                ));
            }
            Some(hash_password(p)?)
        }
        _ => None,
    };
    let id: i64 = crate::db::query_scalar(
        "INSERT INTO users (first_name, last_name, email, phone, password_hash, is_active, source_system)
         VALUES ($1, $2, $3, $4, $5, TRUE, 'local') RETURNING id",
    )
    .bind(&body.first_name)
    .bind(&body.last_name)
    .bind(email)
    .bind(&body.phone)
    .bind(&pw_hash)
    .fetch_one(&state.db)
    .await?;

    let roles = if body.authorities.is_empty() {
        vec![Authority::ReadOnly.id()]
    } else {
        body.authorities
    };
    for role_id in roles {
        let _ = crate::db::query(
            "INSERT INTO user_authorities (user_id, authority_id, active) VALUES ($1, $2, TRUE) ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(role_id)
        .execute(&state.db)
        .await;
    }

    if pw_hash.is_none() {
        let raw_token = generate_opaque_token();
        let token_hash = sha256_hex(&raw_token);
        let expires = chrono::Utc::now() + chrono::Duration::hours(24);
        let _ = crate::db::query(
            "INSERT INTO password_resets (user_id, token_hash, purpose, expires_at) VALUES ($1, $2, 'activate', $3)",
        )
        .bind(id)
        .bind(token_hash)
        .bind(expires)
        .execute(&state.db)
        .await;
        let url = format!(
            "{}/public/account-activation/{raw_token}",
            state.config.base_url.trim_end_matches('/')
        );
        let _ = state
            .mailer
            .send_html(
                email,
                "Activate your m9sweeper account",
                &format!("<p>Activate your account:</p><p><a href=\"{url}\">{url}</a></p>"),
            )
            .await;
    }

    record_audit(
        &state.db,
        "users",
        Some(id),
        "create",
        Some(user.id),
        json!({ "email": body.email }),
    )
    .await;
    Ok(Json(json!({ "id": id })))
}

/// Updates user metadata, activation state, and authorities while enforcing [`validate_role_assignment`]
/// and revoking active sessions immediately on deactivation or role change.
async fn update_user(
    State(state): State<AppState>,
    user: AuthUser,
    Path(target_id): Path<i64>,
    Json(body): Json<UserUpdateReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let target_existing_roles: Vec<i16> = crate::db::query_scalar(
        "SELECT authority_id FROM user_authorities WHERE user_id = $1 AND active = TRUE",
    )
    .bind(target_id)
    .fetch_all(&state.db)
    .await?;

    validate_role_assignment(
        &user,
        Some(target_id),
        &target_existing_roles,
        &body.authorities,
        Some(body.is_active),
    )?;

    crate::db::query(
        "UPDATE users SET first_name = $1, last_name = $2, phone = $3, is_active = $4, updated_at = NOW()
         WHERE id = $5 AND deleted_at IS NULL",
    )
    .bind(&body.first_name)
    .bind(&body.last_name)
    .bind(&body.phone)
    .bind(body.is_active)
    .bind(target_id)
    .execute(&state.db)
    .await?;

    if !body.authorities.is_empty() {
        crate::db::query("UPDATE user_authorities SET active = FALSE WHERE user_id = $1")
            .bind(target_id)
            .execute(&state.db)
            .await?;
        for role_id in &body.authorities {
            crate::db::query(
                "INSERT INTO user_authorities (user_id, authority_id, active) VALUES ($1, $2, TRUE)
                 ON CONFLICT (user_id, authority_id) DO UPDATE SET active = TRUE",
            )
            .bind(target_id)
            .bind(role_id)
            .execute(&state.db)
            .await?;
        }
    }

    if !body.is_active || (!body.authorities.is_empty() && target_id != user.id) {
        let _ = crate::db::query(
            "UPDATE sessions SET revoked_at = NOW() WHERE user_id = $1 AND revoked_at IS NULL",
        )
        .bind(target_id)
        .execute(&state.db)
        .await;
    }

    record_audit(
        &state.db,
        "users",
        Some(target_id),
        "update",
        Some(user.id),
        json!({ "isActive": body.is_active, "authorities": body.authorities }),
    )
    .await;
    Ok(Json(json!({ "id": target_id, "updated": true })))
}

/// Returns the logged-in human user's own profile.
async fn get_own_profile(user: AuthUser) -> AppResult<Json<AuthUser>> {
    user.require_human()?;
    Ok(Json(user))
}

/// Updates only `first_name`, `last_name`, and `phone` for the logged-in human user.
async fn update_own_profile(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<ProfileUpdateReq>,
) -> AppResult<Json<Value>> {
    user.require_human()?;
    crate::db::query(
        "UPDATE users SET first_name = $1, last_name = $2, phone = $3, updated_at = NOW() WHERE id = $4",
    )
    .bind(body.first_name.trim())
    .bind(body.last_name.trim())
    .bind(body.phone.trim())
    .bind(user.id)
    .execute(&state.db)
    .await?;
    Ok(Json(json!({ "updated": true })))
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/users", get(list_users).post(create_user))
        .route(
            "/api/users/load-all-active-users",
            get(load_all_active_users),
        )
        .route(
            "/api/users/profile/setting",
            get(get_own_profile).put(update_own_profile),
        )
        .route("/api/users/{userId}", get(get_user_by_id).put(update_user))
}
