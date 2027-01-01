//! Immutable audit log queries/CSV export, site branding & configuration, and safe file upload/download.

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
    api::csv::{csv_download_response, escape_csv_field},
    auth::{AuthUser, record_audit},
    error::{AppError, AppResult},
    state::AppState,
};

const MAX_UPLOAD_BYTES: usize = 10 * 1024 * 1024; // 10 MB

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

/// Lists immutable audit log entries with optional entity/user filters (`SUPER_ADMIN` only).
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

/// Returns distinct audited entity types for filter dropdowns (`SUPER_ADMIN` only).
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

/// Exports up to 10,000 recent audit log rows as formula-injection-safe CSV (`SUPER_ADMIN` only).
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
            escape_csv_field(&et),
            eid.map_or(String::new(), |v| v.to_string()),
            escape_csv_field(&ev),
            uid.map_or(String::new(), |v| v.to_string())
        ));
    }
    Ok(csv_download_response("audit-logs.csv", csv))
}

/// Publicly readable site title shown on login and sidebar headers.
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

/// Serves the default built-in SVG brand mark with `X-Content-Type-Options: nosniff`.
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

/// Lists all site configuration key/value pairs (`SUPER_ADMIN` only).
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

/// Upserts one or more site settings (`SUPER_ADMIN` only).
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

/// Returns non-secret runtime feature flags for human UI clients.
async fn get_common_config(
    State(state): State<AppState>,
    user: AuthUser,
) -> AppResult<Json<Value>> {
    user.require_human()?;
    Ok(Json(json!({
        "baseUrl": state.config.base_url,
        "version": m9_shared::APP_VERSION,
        "features": {
            "ldap": true,
            "smtp": state.mailer.is_configured(),
            "s3": false
        }
    })))
}

/// Accepts an allowlisted image/YAML multipart upload (max 10 MB) saved under a random UUIDv7 filename.
async fn upload_file(
    State(state): State<AppState>,
    user: AuthUser,
    mut multipart: Multipart,
) -> AppResult<Json<Value>> {
    user.require_human()?;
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

/// Serves an uploaded file by UUIDv7 identifier (strictly alphanumeric + hyphen to prevent path traversal).
async fn download_file(
    State(state): State<AppState>,
    user: AuthUser,
    Path(file_id): Path<String>,
) -> AppResult<impl IntoResponse> {
    user.require_human()?;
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
