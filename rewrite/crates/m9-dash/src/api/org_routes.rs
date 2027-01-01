use axum::{
    Json, Router,
    extract::{Multipart, Path, Query, State},
    http::{StatusCode, header},
    response::IntoResponse,
    routing::{get, post},
};
use m9_shared::auth::Authority;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::Row;
use uuid::Uuid;

use crate::{
    auth::{AuthUser, record_audit},
    crypto::{generate_api_key, generate_opaque_token, hash_password, sha256_hex},
    error::{AppError, AppResult},
    state::AppState,
};

const MAX_UPLOAD_BYTES: usize = 10 * 1024 * 1024; // 10 MB

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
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
#[serde(rename_all = "camelCase")]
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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProfileUpdateReq {
    first_name: String,
    last_name: String,
    #[serde(default)]
    phone: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiKeyCreateReq {
    name: String,
    user_id: Option<i64>,
    #[serde(default = "default_true")]
    is_active: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuditFilterQuery {
    entity_type: Option<String>,
    entity_id: Option<i64>,
    user_id: Option<i64>,
    #[serde(default = "default_limit")]
    limit: i64,
}

const fn default_limit() -> i64 {
    200
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SiteSettingItem {
    name: String,
    value: String,
}

const fn default_true() -> bool {
    true
}

async fn list_users(State(state): State<AppState>, user: AuthUser) -> AppResult<Json<Vec<Value>>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let rows = sqlx::query(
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

async fn load_all_active_users(
    State(state): State<AppState>,
    user: AuthUser,
) -> AppResult<Json<Vec<Value>>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let rows = sqlx::query(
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

async fn get_user_by_id(
    State(state): State<AppState>,
    user: AuthUser,
    Path(user_id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let r = sqlx::query(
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

async fn create_user(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<UserCreateReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    if !user.is_super_admin() && body.authorities.contains(&Authority::SuperAdmin.id()) {
        return Err(AppError::Forbidden(
            "only SuperAdmin can assign SuperAdmin role".into(),
        ));
    }
    let pw_hash = match &body.password {
        Some(p) if !p.is_empty() => Some(hash_password(p)?),
        _ => None,
    };
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO users (first_name, last_name, email, phone, password_hash, is_active, source_system)
         VALUES ($1, $2, $3, $4, $5, TRUE, 'local') RETURNING id",
    )
    .bind(&body.first_name)
    .bind(&body.last_name)
    .bind(body.email.trim())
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
        let _ = sqlx::query(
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
        let _ = sqlx::query(
            "INSERT INTO reset_password (user_id, token_hash, token_type, expires_at) VALUES ($1, $2, 'activate', $3)",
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
                body.email.trim(),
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

async fn update_user(
    State(state): State<AppState>,
    user: AuthUser,
    Path(target_id): Path<i64>,
    Json(body): Json<UserUpdateReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    if !user.is_super_admin() {
        let target_is_sa: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM user_authorities WHERE user_id = $1 AND authority_id = $2 AND active = TRUE)",
        )
        .bind(target_id)
        .bind(Authority::SuperAdmin.id())
        .fetch_one(&state.db)
        .await?;
        if target_is_sa || body.authorities.contains(&Authority::SuperAdmin.id()) {
            return Err(AppError::Forbidden(
                "only SuperAdmin can modify or assign SuperAdmin accounts".into(),
            ));
        }
    }

    sqlx::query(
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
        sqlx::query("UPDATE user_authorities SET active = FALSE WHERE user_id = $1")
            .bind(target_id)
            .execute(&state.db)
            .await?;
        for role_id in &body.authorities {
            sqlx::query(
                "INSERT INTO user_authorities (user_id, authority_id, active) VALUES ($1, $2, TRUE)
                 ON CONFLICT (user_id, authority_id) DO UPDATE SET active = TRUE",
            )
            .bind(target_id)
            .bind(role_id)
            .execute(&state.db)
            .await?;
        }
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

async fn get_own_profile(user: AuthUser) -> Json<AuthUser> {
    Json(user)
}

async fn update_own_profile(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<ProfileUpdateReq>,
) -> AppResult<Json<Value>> {
    sqlx::query(
        "UPDATE users SET first_name = $1, last_name = $2, phone = $3, updated_at = NOW() WHERE id = $4",
    )
    .bind(&body.first_name)
    .bind(&body.last_name)
    .bind(&body.phone)
    .bind(user.id)
    .execute(&state.db)
    .await?;
    Ok(Json(json!({ "updated": true })))
}

async fn list_api_keys(
    State(state): State<AppState>,
    user: AuthUser,
) -> AppResult<Json<Vec<Value>>> {
    user.require_any(&[Authority::SuperAdmin])?;
    let rows = sqlx::query(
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

async fn get_api_key(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin])?;
    let r = sqlx::query(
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

async fn create_api_key(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<ApiKeyCreateReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin])?;
    let (prefix, full_secret, hash) = generate_api_key();
    let owner_id = body.user_id.unwrap_or(user.id);
    let id: i64 = sqlx::query_scalar(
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
        json!({ "name": body.name, "keyPrefix": prefix }),
    )
    .await;

    Ok(Json(json!({
        "id": id,
        "name": body.name,
        "keyPrefix": prefix,
        "apiKey": full_secret
    })))
}

async fn update_api_key(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
    Json(body): Json<ApiKeyCreateReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin])?;
    sqlx::query(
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

async fn delete_api_key(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin])?;
    sqlx::query("UPDATE api_keys SET deleted_at = NOW(), is_active = FALSE WHERE id = $1")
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

async fn list_audit_logs(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<AuditFilterQuery>,
) -> AppResult<Json<Vec<Value>>> {
    user.require_any(&[Authority::SuperAdmin])?;
    let limit = q.limit.clamp(1, 200);
    let rows = sqlx::query(
        "SELECT id, entity_type, entity_id, event_type, data, user_id, created_at
         FROM audit_logs
         WHERE ($1::TEXT IS NULL OR entity_type = $1)
           AND ($2::BIGINT IS NULL OR entity_id = $2)
           AND ($3::BIGINT IS NULL OR user_id = $3)
         ORDER BY created_at DESC LIMIT $4",
    )
    .bind(&q.entity_type)
    .bind(q.entity_id)
    .bind(q.user_id)
    .bind(limit)
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "entityType": r.try_get::<String, _>("entity_type")?,
            "entityId": r.try_get::<Option<i64>, _>("entity_id")?,
            "eventType": r.try_get::<String, _>("event_type")?,
            "data": r.try_get::<Value, _>("data")?,
            "userId": r.try_get::<Option<i64>, _>("user_id")?,
            "createdAt": r.try_get::<chrono::DateTime<chrono::Utc>, _>("created_at")?,
        }));
    }
    Ok(Json(out))
}

async fn list_audit_entity_types(
    State(state): State<AppState>,
    user: AuthUser,
) -> AppResult<Json<Vec<String>>> {
    user.require_any(&[Authority::SuperAdmin])?;
    let rows: Vec<String> =
        sqlx::query_scalar("SELECT DISTINCT entity_type FROM audit_logs ORDER BY entity_type")
            .fetch_all(&state.db)
            .await?;
    Ok(Json(rows))
}

async fn download_audit_logs_csv(
    State(state): State<AppState>,
    user: AuthUser,
) -> AppResult<impl IntoResponse> {
    user.require_any(&[Authority::SuperAdmin])?;
    let rows = sqlx::query(
        "SELECT id, entity_type, entity_id, event_type, user_id, created_at
         FROM audit_logs ORDER BY created_at DESC LIMIT 10000",
    )
    .fetch_all(&state.db)
    .await?;
    let mut csv = String::from("id,entity_type,entity_id,event_type,user_id,created_at\n");
    for r in rows {
        let id: i64 = r.try_get("id")?;
        let et: String = r.try_get("entity_type")?;
        let eid: Option<i64> = r.try_get("entity_id")?;
        let ev: String = r.try_get("event_type")?;
        let uid: Option<i64> = r.try_get("user_id")?;
        let ts: chrono::DateTime<chrono::Utc> = r.try_get("created_at")?;
        csv.push_str(&format!(
            "{id},{},{},{},{},{ts}\n",
            crate::api::csv::escape_csv_field(&et),
            eid.map_or(String::new(), |v| v.to_string()),
            crate::api::csv::escape_csv_field(&ev),
            uid.map_or(String::new(), |v| v.to_string())
        ));
    }
    Ok(crate::api::csv::csv_download_response(
        "audit-logs.csv",
        csv,
    ))
}

async fn get_site_title(State(state): State<AppState>) -> Json<Value> {
    let title =
        sqlx::query_scalar::<_, String>("SELECT value FROM app_settings WHERE name = 'SITE_TITLE'")
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "m9sweeper".to_string());
    Json(json!({ "title": title }))
}

async fn get_site_logo() -> impl IntoResponse {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" width="64" height="64"><rect width="64" height="64" rx="14" fill="#1e293b"/><path d="M32 10l18 8v14c0 12-7.8 20.6-18 24-10.2-3.4-18-12-18-24V18l18-8z" fill="#38bdf8"/><path d="M25 32l5 5 10-11" fill="none" stroke="#0f172a" stroke-width="4" stroke-linecap="round" stroke-linejoin="round"/></svg>"##;
    (
        [
            (header::CONTENT_TYPE, "image/svg+xml"),
            (
                header::HeaderName::from_static("x-content-type-options"),
                "nosniff",
            ),
        ],
        svg,
    )
}

async fn get_site_settings(
    State(state): State<AppState>,
    user: AuthUser,
) -> AppResult<Json<Vec<Value>>> {
    user.require_any(&[Authority::SuperAdmin])?;
    let rows = sqlx::query("SELECT id, name, value FROM app_settings ORDER BY name")
        .fetch_all(&state.db)
        .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "name": r.try_get::<String, _>("name")?,
            "value": r.try_get::<String, _>("value")?,
        }));
    }
    Ok(Json(out))
}

async fn upsert_site_settings(
    State(state): State<AppState>,
    user: AuthUser,
    Json(items): Json<Vec<SiteSettingItem>>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin])?;
    for item in &items {
        sqlx::query(
            "INSERT INTO app_settings (name, value, updated_at) VALUES ($1, $2, NOW())
             ON CONFLICT (name) DO UPDATE SET value = EXCLUDED.value, updated_at = NOW()",
        )
        .bind(&item.name)
        .bind(&item.value)
        .execute(&state.db)
        .await?;
    }
    record_audit(
        &state.db,
        "app_settings",
        None,
        "update",
        Some(user.id),
        json!({ "count": items.len() }),
    )
    .await;
    Ok(Json(json!({ "updated": items.len() })))
}

async fn get_common_config(State(state): State<AppState>, _user: AuthUser) -> Json<Value> {
    Json(json!({
        "baseUrl": state.config.base_url,
        "version": m9_shared::APP_VERSION,
        "features": {
            "ldap": true,
            "smtp": state.mailer.is_configured(),
            "s3": false
        }
    }))
}

async fn upload_file(
    State(state): State<AppState>,
    user: AuthUser,
    mut multipart: Multipart,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin, Authority::ReadOnly])?;
    let mut saved: Option<(String, String, usize)> = None;

    if let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| AppError::BadRequest(format!("invalid multipart upload: {e}")))?
    {
        let content_type = field
            .content_type()
            .unwrap_or("application/octet-stream")
            .to_string();
        let allowed = matches!(
            content_type.as_str(),
            "image/png"
                | "image/jpeg"
                | "image/webp"
                | "text/yaml"
                | "application/x-yaml"
                | "text/plain"
        );
        if !allowed {
            return Err(AppError::BadRequest(format!(
                "unsupported MIME type: {content_type}"
            )));
        }
        let bytes = field
            .bytes()
            .await
            .map_err(|e| AppError::BadRequest(format!("upload read failed: {e}")))?;
        if bytes.len() > MAX_UPLOAD_BYTES {
            return Err(AppError::BadRequest("file exceeds 10 MB limit".into()));
        }
        let file_id = Uuid::now_v7().to_string();
        tokio::fs::create_dir_all(&state.config.file_storage_dir)
            .await
            .map_err(|e| AppError::Internal(format!("storage dir error: {e}")))?;
        let dest = std::path::Path::new(&state.config.file_storage_dir).join(&file_id);
        tokio::fs::write(&dest, &bytes)
            .await
            .map_err(|e| AppError::Internal(format!("file write error: {e}")))?;
        saved = Some((file_id, content_type, bytes.len()));
    }

    let Some((file_id, content_type, size)) = saved else {
        return Err(AppError::BadRequest("no file field provided".into()));
    };
    Ok(Json(json!({
        "fileId": file_id,
        "contentType": content_type,
        "size": size
    })))
}

async fn download_file(
    State(state): State<AppState>,
    user: AuthUser,
    Path(file_id): Path<String>,
) -> AppResult<impl IntoResponse> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin, Authority::ReadOnly])?;
    if !file_id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Err(AppError::BadRequest("invalid fileId".into()));
    }
    let path = std::path::Path::new(&state.config.file_storage_dir).join(&file_id);
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|_| AppError::NotFound("file not found".into()))?;
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/octet-stream"),
            (
                header::HeaderName::from_static("x-content-type-options"),
                "nosniff",
            ),
        ],
        bytes,
    ))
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
        .route("/api/api-key", get(list_api_keys).post(create_api_key))
        .route(
            "/api/api-key/{id}",
            get(get_api_key).put(update_api_key).delete(delete_api_key),
        )
        .route("/api/audit-logs", get(list_audit_logs))
        .route(
            "/api/audit-logs/get-entity-types",
            get(list_audit_entity_types),
        )
        .route("/api/audit-logs/filter-audit-logs", get(list_audit_logs))
        .route("/api/audit-logs/download", get(download_audit_logs_csv))
        .route("/api/settings/site/title", get(get_site_title))
        .route("/api/settings/site/logo", get(get_site_logo))
        .route(
            "/api/settings/site",
            get(get_site_settings)
                .post(upsert_site_settings)
                .put(upsert_site_settings),
        )
        .route("/common/get-config", get(get_common_config))
        .route("/common/file-management/upload", post(upload_file))
        .route("/common/file-management/{fileId}", get(download_file))
}
