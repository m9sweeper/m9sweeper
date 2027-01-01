//! Cluster group & cluster CRUD, ServiceAccount verification, admission enforcement toggles,
//! and cluster event endpoints.
//!
//! Cluster kubeconfig credentials are encrypted at rest with XChaCha20-Poly1305
//! and never returned in API responses.

use crate::db::Row;
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    routing::{get, post, put},
};
use m9_shared::auth::Authority;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    auth::{AuthUser, record_audit},
    error::{AppError, AppResult},
    k8s::K8sClient,
    state::AppState,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClusterGroupReq {
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClusterCreateReq {
    name: String,
    group_id: i64,
    #[serde(default)]
    ip_address: String,
    #[serde(default)]
    port: String,
    #[serde(default)]
    context: String,
    kube_config: Option<String>,
    #[serde(default)]
    grace_period_days: i32,
}

#[derive(Deserialize)]
struct ToggleReq {
    value: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TestSaReq {
    server: String,
    token: String,
    ca_data: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClusterEventReq {
    #[serde(default = "default_info")]
    level: String,
    #[serde(default = "default_general")]
    event_type: String,
    description: String,
}

fn default_info() -> String {
    "info".into()
}
fn default_general() -> String {
    "general".into()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GroupSearchQuery {
    search: Option<String>,
}

/// Maps a `clusters` SQL row to its public JSON representation (kubeconfig intentionally excluded).
fn map_cluster_row(r: &crate::db::postgres::PgRow) -> AppResult<Value> {
    Ok(json!({
        "id": r.try_get::<i64, _>("id")?,
        "name": r.try_get::<String, _>("name")?,
        "groupId": r.try_get::<i64, _>("group_id")?,
        "ipAddress": r.try_get::<String, _>("ip_address")?,
        "port": r.try_get::<String, _>("port")?,
        "context": r.try_get::<String, _>("context")?,
        "tags": r.try_get::<Value, _>("tags")?,
        "gracePeriodDays": r.try_get::<i32, _>("grace_period_days")?,
        "isEnforcementEnabled": r.try_get::<bool, _>("is_enforcement_enabled")?,
        "isImageScanningEnforcementEnabled": r.try_get::<bool, _>("is_image_scanning_enforcement_enabled")?,
        "lastScannedAt": r.try_get::<Option<chrono::DateTime<chrono::Utc>>, _>("last_scanned_at")?,
    }))
}

/// Lists all active cluster groups.
async fn list_cluster_groups(
    State(state): State<AppState>,
    _user: AuthUser,
) -> AppResult<Json<Vec<Value>>> {
    let rows = crate::db::query(
        "SELECT id, name, created_at FROM cluster_group WHERE deleted_at IS NULL ORDER BY id",
    )
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "name": r.try_get::<String, _>("name")?,
        }));
    }
    Ok(Json(out))
}

/// Returns a single cluster group by ID.
async fn get_cluster_group(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(group_id): Path<i64>,
) -> AppResult<Json<Value>> {
    let r =
        crate::db::query("SELECT id, name FROM cluster_group WHERE id = $1 AND deleted_at IS NULL")
            .bind(group_id)
            .fetch_optional(&state.db)
            .await?
            .ok_or_else(|| AppError::NotFound("cluster group not found".into()))?;
    Ok(Json(json!({
        "id": r.try_get::<i64, _>("id")?,
        "name": r.try_get::<String, _>("name")?,
    })))
}

/// Creates a cluster group (`ADMIN` / `SUPER_ADMIN` only).
async fn create_cluster_group(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<ClusterGroupReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let id: i64 = crate::db::query_scalar(
        "INSERT INTO cluster_group (name, user_id) VALUES ($1, $2) RETURNING id",
    )
    .bind(body.name.trim())
    .bind(user.id)
    .fetch_one(&state.db)
    .await?;
    record_audit(
        &state.db,
        "cluster_group",
        Some(id),
        "create",
        Some(user.id),
        json!({ "name": body.name }),
    )
    .await;
    Ok(Json(json!({ "id": id, "name": body.name })))
}

/// Renames an existing cluster group.
async fn update_cluster_group(
    State(state): State<AppState>,
    user: AuthUser,
    Path(group_id): Path<i64>,
    Json(body): Json<ClusterGroupReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    crate::db::query(
        "UPDATE cluster_group SET name = $1, updated_at = NOW() WHERE id = $2 AND deleted_at IS NULL",
    )
    .bind(body.name.trim())
    .bind(group_id)
    .execute(&state.db)
    .await?;
    record_audit(
        &state.db,
        "cluster_group",
        Some(group_id),
        "update",
        Some(user.id),
        json!({ "name": body.name }),
    )
    .await;
    Ok(Json(json!({ "id": group_id, "name": body.name })))
}

/// Soft-deletes a cluster group after verifying it contains no active clusters.
async fn delete_cluster_group(
    State(state): State<AppState>,
    user: AuthUser,
    Path(group_id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let active_clusters: i64 = crate::db::query_scalar(
        "SELECT COUNT(*) FROM clusters WHERE group_id = $1 AND deleted_at IS NULL",
    )
    .bind(group_id)
    .fetch_one(&state.db)
    .await?;
    if active_clusters > 0 {
        return Err(AppError::Conflict(
            "cannot delete non-empty cluster group".into(),
        ));
    }
    crate::db::query("UPDATE cluster_group SET deleted_at = NOW() WHERE id = $1")
        .bind(group_id)
        .execute(&state.db)
        .await?;
    record_audit(
        &state.db,
        "cluster_group",
        Some(group_id),
        "delete",
        Some(user.id),
        json!({}),
    )
    .await;
    Ok(Json(json!({ "deleted": true })))
}

/// Lists all active clusters across all groups.
async fn list_clusters(
    State(state): State<AppState>,
    _user: AuthUser,
) -> AppResult<Json<Vec<Value>>> {
    let rows = crate::db::query(
        "SELECT id, name, group_id, ip_address, port, context, tags, grace_period_days,
                is_enforcement_enabled, is_image_scanning_enforcement_enabled, last_scanned_at
         FROM clusters WHERE deleted_at IS NULL ORDER BY id",
    )
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in &rows {
        out.push(map_cluster_row(r)?);
    }
    Ok(Json(out))
}

/// Fetches a single cluster by ID.
async fn get_cluster(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(cluster_id): Path<i64>,
) -> AppResult<Json<Value>> {
    let r = crate::db::query(
        "SELECT id, name, group_id, ip_address, port, context, tags, grace_period_days,
                is_enforcement_enabled, is_image_scanning_enforcement_enabled, last_scanned_at
         FROM clusters WHERE id = $1 AND deleted_at IS NULL",
    )
    .bind(cluster_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("cluster not found".into()))?;
    Ok(Json(map_cluster_row(&r)?))
}

/// Case-insensitive cluster lookup by name (used by `m9-trawler` CLI and admins).
async fn get_cluster_by_name(
    State(state): State<AppState>,
    user: AuthUser,
    Path(cluster_name): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin, Authority::Trawler])?;
    let r = crate::db::query(
        "SELECT id, name, group_id, ip_address, port, context, tags, grace_period_days,
                is_enforcement_enabled, is_image_scanning_enforcement_enabled, last_scanned_at
         FROM clusters WHERE LOWER(name) = LOWER($1) AND deleted_at IS NULL",
    )
    .bind(cluster_name.trim())
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("cluster not found".into()))?;
    Ok(Json(map_cluster_row(&r)?))
}

/// Lists clusters in a group with optional case-insensitive substring search.
async fn list_clusters_by_group(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(group_id): Path<i64>,
    Query(q): Query<GroupSearchQuery>,
) -> AppResult<Json<Vec<Value>>> {
    let search_like = q.search.map(|s| format!("%{}%", s.trim()));
    let rows = crate::db::query(
        "SELECT id, name, group_id, ip_address, port, context, tags, grace_period_days,
                is_enforcement_enabled, is_image_scanning_enforcement_enabled, last_scanned_at
         FROM clusters
         WHERE group_id = $1 AND deleted_at IS NULL
           AND ($2::TEXT IS NULL OR name ILIKE $2)
         ORDER BY id",
    )
    .bind(group_id)
    .bind(&search_like)
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in &rows {
        out.push(map_cluster_row(r)?);
    }
    Ok(Json(out))
}

/// Creates a cluster record, encrypting any supplied kubeconfig YAML at rest.
async fn create_cluster(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<ClusterCreateReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let enc_kubeconfig = match &body.kube_config {
        Some(kc) if !kc.trim().is_empty() => Some(state.crypto.encrypt(kc)?),
        _ => None,
    };
    let id: i64 = crate::db::query_scalar(
        "INSERT INTO clusters (name, group_id, ip_address, port, context, kube_config_encrypted, grace_period_days)
         VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id",
    )
    .bind(body.name.trim())
    .bind(body.group_id)
    .bind(&body.ip_address)
    .bind(&body.port)
    .bind(&body.context)
    .bind(&enc_kubeconfig)
    .bind(body.grace_period_days)
    .fetch_one(&state.db)
    .await?;

    record_audit(
        &state.db,
        "clusters",
        Some(id),
        "create",
        Some(user.id),
        json!({ "name": body.name }),
    )
    .await;
    Ok(Json(json!({ "id": id, "name": body.name })))
}

/// Updates cluster metadata and optionally rotates its encrypted kubeconfig.
async fn update_cluster(
    State(state): State<AppState>,
    user: AuthUser,
    Path(cluster_id): Path<i64>,
    Json(body): Json<ClusterCreateReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let enc_kubeconfig = match &body.kube_config {
        Some(kc) if !kc.trim().is_empty() => Some(state.crypto.encrypt(kc)?),
        _ => None,
    };
    crate::db::query(
        "UPDATE clusters
         SET name = $1, group_id = $2, ip_address = $3, port = $4, context = $5,
             kube_config_encrypted = COALESCE($6, kube_config_encrypted),
             grace_period_days = $7, updated_at = NOW()
         WHERE id = $8 AND deleted_at IS NULL",
    )
    .bind(body.name.trim())
    .bind(body.group_id)
    .bind(&body.ip_address)
    .bind(&body.port)
    .bind(&body.context)
    .bind(&enc_kubeconfig)
    .bind(body.grace_period_days)
    .bind(cluster_id)
    .execute(&state.db)
    .await?;
    record_audit(
        &state.db,
        "clusters",
        Some(cluster_id),
        "update",
        Some(user.id),
        json!({ "name": body.name }),
    )
    .await;
    Ok(Json(json!({ "id": cluster_id, "updated": true })))
}

/// Soft-deletes a cluster.
async fn delete_cluster(
    State(state): State<AppState>,
    user: AuthUser,
    Path(cluster_id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    crate::db::query("UPDATE clusters SET deleted_at = NOW() WHERE id = $1")
        .bind(cluster_id)
        .execute(&state.db)
        .await?;
    record_audit(
        &state.db,
        "clusters",
        Some(cluster_id),
        "delete",
        Some(user.id),
        json!({}),
    )
    .await;
    Ok(Json(json!({ "id": cluster_id, "deleted": true })))
}

/// Verifies Kubernetes API connectivity and server version using a bearer ServiceAccount token.
async fn test_service_account(
    user: AuthUser,
    Json(body): Json<TestSaReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let client = K8sClient::from_token(&body.server, &body.token, body.ca_data.as_deref())?;
    match client.server_version().await {
        Ok(ver) => Ok(Json(json!({
            "valid": true,
            "k8sVersion": ver.git_version,
            "missingPermissions": []
        }))),
        Err(err) => Ok(Json(json!({
            "valid": false,
            "error": err.to_string(),
            "missingPermissions": ["cluster-connection"]
        }))),
    }
}

/// Toggles Validating Admission Webhook enforcement (`is_enforcement_enabled`).
async fn activate_webhook(
    State(state): State<AppState>,
    user: AuthUser,
    Path(cluster_id): Path<i64>,
    Json(body): Json<ToggleReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    crate::db::query(
        "UPDATE clusters SET is_enforcement_enabled = $1, updated_at = NOW() WHERE id = $2",
    )
    .bind(body.value)
    .bind(cluster_id)
    .execute(&state.db)
    .await?;
    record_audit(
        &state.db,
        "clusters",
        Some(cluster_id),
        "update",
        Some(user.id),
        json!({ "isEnforcementEnabled": body.value }),
    )
    .await;
    Ok(Json(
        json!({ "clusterId": cluster_id, "isEnforcementEnabled": body.value }),
    ))
}

/// Toggles cluster-level image scanning compliance enforcement.
async fn activate_image_scanning_enforcement(
    State(state): State<AppState>,
    user: AuthUser,
    Path(cluster_id): Path<i64>,
    Json(body): Json<ToggleReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    crate::db::query(
        "UPDATE clusters SET is_image_scanning_enforcement_enabled = $1, updated_at = NOW() WHERE id = $2",
    )
    .bind(body.value)
    .bind(cluster_id)
    .execute(&state.db)
    .await?;
    record_audit(
        &state.db,
        "clusters",
        Some(cluster_id),
        "update",
        Some(user.id),
        json!({ "isImageScanningEnforcementEnabled": body.value }),
    )
    .await;
    Ok(Json(
        json!({ "clusterId": cluster_id, "isImageScanningEnforcementEnabled": body.value }),
    ))
}

/// Lists the 200 most recent events recorded for a cluster (including `admission_deny` blocks).
async fn list_cluster_events(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(cluster_id): Path<i64>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = crate::db::query(
        "SELECT id, cluster_id, level, type, description, created_at
         FROM cluster_events WHERE cluster_id = $1 ORDER BY created_at DESC LIMIT 200",
    )
    .bind(cluster_id)
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "clusterId": r.try_get::<i64, _>("cluster_id")?,
            "level": r.try_get::<String, _>("level")?,
            "type": r.try_get::<String, _>("type")?,
            "description": r.try_get::<String, _>("description")?,
            "createdAt": r.try_get::<chrono::DateTime<chrono::Utc>, _>("created_at")?,
        }));
    }
    Ok(Json(out))
}

/// Records an administrative event on a cluster.
async fn create_cluster_event(
    State(state): State<AppState>,
    user: AuthUser,
    Path(cluster_id): Path<i64>,
    Json(body): Json<ClusterEventReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let id: i64 = crate::db::query_scalar(
        "INSERT INTO cluster_events (cluster_id, entity_type, level, type, description) VALUES ($1, 'cluster', $2, $3, $4) RETURNING id",
    )
    .bind(cluster_id)
    .bind(&body.level)
    .bind(&body.event_type)
    .bind(&body.description)
    .fetch_one(&state.db)
    .await?;
    Ok(Json(json!({ "id": id })))
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/cluster-groups",
            get(list_cluster_groups).post(create_cluster_group),
        )
        .route(
            "/api/cluster-groups/{groupId}",
            get(get_cluster_group)
                .put(update_cluster_group)
                .delete(delete_cluster_group),
        )
        .route("/api/clusters", get(list_clusters).post(create_cluster))
        .route(
            "/api/clusters/test-service-account",
            post(test_service_account),
        )
        .route(
            "/api/clusters/by-name/{clusterName}",
            get(get_cluster_by_name),
        )
        .route(
            "/api/clusters/group-by/{groupId}",
            get(list_clusters_by_group),
        )
        .route(
            "/api/clusters/search-by-group/{groupId}",
            get(list_clusters_by_group),
        )
        .route(
            "/api/clusters/{clusterId}",
            get(get_cluster).put(update_cluster).delete(delete_cluster),
        )
        .route(
            "/api/clusters/{clusterId}/activate-webhook",
            put(activate_webhook),
        )
        .route(
            "/api/clusters/{clusterId}/activate-image-scanning-enforcement",
            put(activate_image_scanning_enforcement),
        )
        .route(
            "/api/clusters/{clusterId}/events",
            get(list_cluster_events).post(create_cluster_event),
        )
}
