use axum::{
    Json, Router,
    extract::{Path, Query, State},
    routing::{get, post, put},
};
use m9_shared::{auth::Authority, image_ref::ImageRef};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::Row;

use crate::{
    auth::{AuthUser, record_audit},
    config::AdmissionDefaultAction,
    error::{AppError, AppResult},
    k8s::{K8sClient, extract_pod_container_images},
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
struct ClusterQuery {
    cluster_id: Option<i64>,
    namespace: Option<String>,
    search: Option<String>,
    date: Option<String>,
}

async fn list_cluster_groups(
    State(state): State<AppState>,
    _user: AuthUser,
) -> AppResult<Json<Vec<Value>>> {
    let rows = sqlx::query(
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

async fn get_cluster_group(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(group_id): Path<i64>,
) -> AppResult<Json<Value>> {
    let r = sqlx::query("SELECT id, name FROM cluster_group WHERE id = $1 AND deleted_at IS NULL")
        .bind(group_id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::NotFound("cluster group not found".into()))?;
    Ok(Json(json!({
        "id": r.try_get::<i64, _>("id")?,
        "name": r.try_get::<String, _>("name")?,
    })))
}

async fn create_cluster_group(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<ClusterGroupReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let id: i64 = sqlx::query_scalar(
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

async fn update_cluster_group(
    State(state): State<AppState>,
    user: AuthUser,
    Path(group_id): Path<i64>,
    Json(body): Json<ClusterGroupReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    sqlx::query(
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

async fn delete_cluster_group(
    State(state): State<AppState>,
    user: AuthUser,
    Path(group_id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let active_clusters: i64 = sqlx::query_scalar(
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
    sqlx::query("UPDATE cluster_group SET deleted_at = NOW() WHERE id = $1")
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

fn map_cluster_row(r: &sqlx::postgres::PgRow) -> AppResult<Value> {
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

async fn list_clusters(
    State(state): State<AppState>,
    _user: AuthUser,
) -> AppResult<Json<Vec<Value>>> {
    let rows = sqlx::query(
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

async fn get_cluster(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(cluster_id): Path<i64>,
) -> AppResult<Json<Value>> {
    let r = sqlx::query(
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

async fn get_cluster_by_name(
    State(state): State<AppState>,
    user: AuthUser,
    Path(cluster_name): Path<String>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin, Authority::Trawler])?;
    let r = sqlx::query(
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

async fn list_clusters_by_group(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(group_id): Path<i64>,
    Query(q): Query<ClusterQuery>,
) -> AppResult<Json<Vec<Value>>> {
    let search_like = q.search.map(|s| format!("%{}%", s.trim()));
    let rows = sqlx::query(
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
    let id: i64 = sqlx::query_scalar(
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
    sqlx::query(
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

async fn delete_cluster(
    State(state): State<AppState>,
    user: AuthUser,
    Path(cluster_id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    sqlx::query("UPDATE clusters SET deleted_at = NOW() WHERE id = $1")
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

async fn activate_webhook(
    State(state): State<AppState>,
    user: AuthUser,
    Path(cluster_id): Path<i64>,
    Json(body): Json<ToggleReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    sqlx::query(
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

async fn activate_image_scanning_enforcement(
    State(state): State<AppState>,
    user: AuthUser,
    Path(cluster_id): Path<i64>,
    Json(body): Json<ToggleReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    sqlx::query(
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

async fn list_cluster_events(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(cluster_id): Path<i64>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = sqlx::query(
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

async fn create_cluster_event(
    State(state): State<AppState>,
    user: AuthUser,
    Path(cluster_id): Path<i64>,
    Json(body): Json<ClusterEventReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let id: i64 = sqlx::query_scalar(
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

/// Kubernetes `AdmissionReview` v1 Validating Webhook inspecting `containers`, `initContainers`, and `ephemeralContainers`.
async fn validate_admission_v1(
    State(state): State<AppState>,
    Path(cluster_id): Path<i64>,
    Json(review): Json<Value>,
) -> Json<Value> {
    let uid = review
        .pointer("/request/uid")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let namespace = review
        .pointer("/request/namespace")
        .and_then(Value::as_str)
        .unwrap_or("default");

    let enforced: Result<bool, _> = sqlx::query_scalar(
        "SELECT is_enforcement_enabled FROM clusters WHERE id = $1 AND deleted_at IS NULL",
    )
    .bind(cluster_id)
    .fetch_one(&state.db)
    .await;

    let is_enforced = match enforced {
        Ok(v) => v,
        Err(_) => {
            let allow = state.config.admission_default_action == AdmissionDefaultAction::Allow;
            return Json(admission_reply(
                &uid,
                allow,
                "Cluster lookup failed; applied default action",
            ));
        }
    };

    if !is_enforced {
        return Json(admission_reply(&uid, true, "Webhook enforcement disabled"));
    }

    let Some(pod) = review.pointer("/request/object") else {
        let allow = state.config.admission_default_action == AdmissionDefaultAction::Allow;
        return Json(admission_reply(
            &uid,
            allow,
            "Missing request.object in AdmissionReview",
        ));
    };

    let mut unscanned = Vec::new();
    let mut non_compliant = Vec::new();
    for (_cname, _ctype, raw_img) in extract_pod_container_images(pod) {
        let Ok(parsed) = ImageRef::parse(&raw_img) else {
            continue;
        };
        let row = sqlx::query(
            "SELECT id, last_scanned, critical_issues FROM images
             WHERE cluster_id = $1 AND LOWER(url) = LOWER($2) AND name = $3 AND tag = $4 AND deleted_at IS NULL",
        )
        .bind(cluster_id)
        .bind(&parsed.host)
        .bind(&parsed.name)
        .bind(&parsed.tag)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten();

        let is_scanned = row
            .as_ref()
            .and_then(|r| {
                r.try_get::<Option<chrono::DateTime<chrono::Utc>>, _>("last_scanned")
                    .ok()
            })
            .flatten()
            .is_some();

        if !is_scanned {
            if let Ok(img_id) = sqlx::query_scalar::<_, i64>(
                "INSERT INTO images (cluster_id, url, name, tag, scan_queued)
                 VALUES ($1, $2, $3, $4, TRUE)
                 ON CONFLICT (cluster_id, LOWER(url), name, tag) WHERE deleted_at IS NULL
                 DO UPDATE SET scan_queued = TRUE RETURNING id",
            )
            .bind(cluster_id)
            .bind(&parsed.host)
            .bind(&parsed.name)
            .bind(&parsed.tag)
            .fetch_one(&state.db)
            .await
            {
                let _ = sqlx::query(
                    "INSERT INTO scan_jobs (cluster_id, image_id, payload, priority)
                     VALUES ($1, $2, $3, 10) ON CONFLICT DO NOTHING",
                )
                .bind(cluster_id)
                .bind(img_id)
                .bind(json!({ "imageRef": parsed.full_reference(), "namespace": namespace }))
                .execute(&state.db)
                .await;
            }
            unscanned.push(parsed.full_reference());
        } else if let Some(ref r) = row {
            let crit: i32 = r.try_get("critical_issues").unwrap_or(0);
            if crit > 0 {
                // Check if an active global/generic policy exception covers this image
                let exempted: bool = sqlx::query_scalar(
                    "SELECT EXISTS(
                        SELECT 1 FROM exceptions
                        WHERE status = 'active' AND deleted_at IS NULL
                          AND exception_type = 'policy'
                          AND start_date <= CURRENT_DATE
                          AND (end_date IS NULL OR end_date >= CURRENT_DATE)
                          AND issue_identifier = ''
                          AND ($1 LIKE image_match OR image_match = '' OR image_match = '%')
                    )",
                )
                .bind(parsed.full_reference())
                .fetch_one(&state.db)
                .await
                .unwrap_or(false);
                if !exempted {
                    non_compliant.push(format!(
                        "{} ({crit} critical CVEs)",
                        parsed.full_reference()
                    ));
                }
            }
        }
    }

    if !unscanned.is_empty() {
        let msg = format!(
            "Blocked by m9sweeper: pod in namespace '{namespace}' contains unscanned image(s): {}",
            unscanned.join(", ")
        );
        let _ = sqlx::query(
            "INSERT INTO cluster_events (cluster_id, entity_type, level, type, description) VALUES ($1, 'pod', 'warn', 'admission_deny', $2)",
        )
        .bind(cluster_id)
        .bind(&msg)
        .execute(&state.db)
        .await;
        return Json(admission_reply(&uid, false, &msg));
    }

    if !non_compliant.is_empty() {
        let msg = format!(
            "Blocked by m9sweeper: pod in namespace '{namespace}' contains non-compliant image(s): {}",
            non_compliant.join(", ")
        );
        let _ = sqlx::query(
            "INSERT INTO cluster_events (cluster_id, entity_type, level, type, description) VALUES ($1, 'pod', 'error', 'admission_deny', $2)",
        )
        .bind(cluster_id)
        .bind(&msg)
        .execute(&state.db)
        .await;
        return Json(admission_reply(&uid, false, &msg));
    }

    Json(admission_reply(&uid, true, "Allowed by m9sweeper"))
}

pub fn admission_reply(uid: &str, allowed: bool, message: &str) -> Value {
    if allowed {
        json!({
            "apiVersion": "admission.k8s.io/v1",
            "kind": "AdmissionReview",
            "response": { "uid": uid, "allowed": true }
        })
    } else {
        json!({
            "apiVersion": "admission.k8s.io/v1",
            "kind": "AdmissionReview",
            "response": {
                "uid": uid,
                "allowed": false,
                "status": { "code": 403, "message": message }
            }
        })
    }
}

async fn list_namespaces(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<ClusterQuery>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = sqlx::query(
        "SELECT id, cluster_id, name, compliant, updated_at
         FROM kubernetes_namespaces
         WHERE ($1::BIGINT IS NULL OR cluster_id = $1) ORDER BY name",
    )
    .bind(q.cluster_id)
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "clusterId": r.try_get::<i64, _>("cluster_id")?,
            "name": r.try_get::<String, _>("name")?,
            "compliant": r.try_get::<bool, _>("compliant")?,
        }));
    }
    Ok(Json(out))
}

async fn list_namespaces_history(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<ClusterQuery>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = sqlx::query(
        "SELECT id, cluster_id, name, compliant, saved_date
         FROM history_kubernetes_namespaces
         WHERE ($1::BIGINT IS NULL OR cluster_id = $1)
           AND ($2::TEXT IS NULL OR saved_date::TEXT = $2)
         ORDER BY saved_date DESC, name LIMIT 200",
    )
    .bind(q.cluster_id)
    .bind(&q.date)
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "clusterId": r.try_get::<i64, _>("cluster_id")?,
            "name": r.try_get::<String, _>("name")?,
            "compliant": r.try_get::<bool, _>("compliant")?,
            "savedDate": r.try_get::<chrono::NaiveDate, _>("saved_date")?,
        }));
    }
    Ok(Json(out))
}

async fn count_namespaces(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(cluster_id): Path<i64>,
) -> AppResult<Json<Value>> {
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM kubernetes_namespaces WHERE cluster_id = $1")
            .bind(cluster_id)
            .fetch_one(&state.db)
            .await?;
    Ok(Json(json!({ "count": count })))
}

async fn list_deployments(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<ClusterQuery>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = sqlx::query(
        "SELECT id, cluster_id, namespace, name, k8s_uid, compliant
         FROM kubernetes_deployments
         WHERE ($1::BIGINT IS NULL OR cluster_id = $1)
           AND ($2::TEXT IS NULL OR namespace = $2)
         ORDER BY namespace, name LIMIT 200",
    )
    .bind(q.cluster_id)
    .bind(&q.namespace)
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "clusterId": r.try_get::<i64, _>("cluster_id")?,
            "namespace": r.try_get::<String, _>("namespace")?,
            "name": r.try_get::<String, _>("name")?,
            "k8sUid": r.try_get::<String, _>("k8s_uid")?,
            "compliant": r.try_get::<bool, _>("compliant")?,
        }));
    }
    Ok(Json(out))
}

async fn list_pods(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<ClusterQuery>,
) -> AppResult<Json<Vec<Value>>> {
    let search_like = q.search.map(|s| format!("%{}%", s.trim()));
    let rows = sqlx::query(
        "SELECT id, cluster_id, namespace, name, pod_status, compliant
         FROM kubernetes_pods
         WHERE ($1::BIGINT IS NULL OR cluster_id = $1)
           AND ($2::TEXT IS NULL OR namespace = $2)
           AND ($3::TEXT IS NULL OR name ILIKE $3)
         ORDER BY namespace, name LIMIT 200",
    )
    .bind(q.cluster_id)
    .bind(&q.namespace)
    .bind(&search_like)
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "clusterId": r.try_get::<i64, _>("cluster_id")?,
            "namespace": r.try_get::<String, _>("namespace")?,
            "name": r.try_get::<String, _>("name")?,
            "podStatus": r.try_get::<String, _>("pod_status")?,
            "compliant": r.try_get::<bool, _>("compliant")?,
        }));
    }
    Ok(Json(out))
}

async fn get_pod_detail(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(pod_id): Path<String>,
    Query(q): Query<ClusterQuery>,
) -> AppResult<Json<Value>> {
    let r = sqlx::query(
        "SELECT id, cluster_id, namespace, name, pod_status, compliant
         FROM kubernetes_pods
         WHERE (name = $1 OR id::TEXT = $1)
           AND ($2::BIGINT IS NULL OR cluster_id = $2)
           AND ($3::TEXT IS NULL OR namespace = $3)
         LIMIT 1",
    )
    .bind(&pod_id)
    .bind(q.cluster_id)
    .bind(&q.namespace)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("pod not found".into()))?;
    let pid: i64 = r.try_get("id")?;
    let img_rows = sqlx::query(
        "SELECT pi.container_name, pi.container_type, i.id AS image_id, i.url, i.name, i.tag, i.critical_issues, i.major_issues
         FROM pod_images pi
         JOIN images i ON i.id = pi.image_id
         WHERE pi.pod_id = $1",
    )
    .bind(pid)
    .fetch_all(&state.db)
    .await?;
    let mut containers = Vec::with_capacity(img_rows.len());
    for ir in img_rows {
        containers.push(json!({
            "containerName": ir.try_get::<String, _>("container_name")?,
            "containerType": ir.try_get::<String, _>("container_type")?,
            "imageId": ir.try_get::<i64, _>("image_id")?,
            "url": ir.try_get::<String, _>("url")?,
            "name": ir.try_get::<String, _>("name")?,
            "tag": ir.try_get::<String, _>("tag")?,
            "criticalIssues": ir.try_get::<i32, _>("critical_issues")?,
            "majorIssues": ir.try_get::<i32, _>("major_issues")?,
        }));
    }
    Ok(Json(json!({
        "id": pid,
        "clusterId": r.try_get::<i64, _>("cluster_id")?,
        "namespace": r.try_get::<String, _>("namespace")?,
        "name": r.try_get::<String, _>("name")?,
        "podStatus": r.try_get::<String, _>("pod_status")?,
        "compliant": r.try_get::<bool, _>("compliant")?,
        "containers": containers,
    })))
}

async fn pods_summary(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<ClusterQuery>,
) -> AppResult<Json<Value>> {
    let row = sqlx::query(
        "SELECT COUNT(*) FILTER (WHERE compliant = TRUE) AS compliant,
                COUNT(*) FILTER (WHERE compliant = FALSE) AS non_compliant
         FROM kubernetes_pods WHERE ($1::BIGINT IS NULL OR cluster_id = $1)",
    )
    .bind(q.cluster_id)
    .fetch_one(&state.db)
    .await?;
    let compliant: i64 = row.try_get("compliant")?;
    let non_compliant: i64 = row.try_get("non_compliant")?;
    let total = compliant + non_compliant;
    let pct = if total > 0 {
        (compliant * 100) / total
    } else {
        100
    };
    Ok(Json(json!({
        "compliant": compliant,
        "nonCompliant": non_compliant,
        "total": total,
        "compliancePercentage": pct
    })))
}

async fn list_k8s_images(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<ClusterQuery>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = sqlx::query(
        "SELECT id, cluster_id, url, name, tag, critical_issues, major_issues, medium_issues, low_issues, last_scanned
         FROM images
         WHERE running_in_cluster = TRUE AND deleted_at IS NULL
           AND ($1::BIGINT IS NULL OR cluster_id = $1)
         ORDER BY critical_issues DESC, major_issues DESC LIMIT 200",
    )
    .bind(q.cluster_id)
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "clusterId": r.try_get::<i64, _>("cluster_id")?,
            "url": r.try_get::<String, _>("url")?,
            "name": r.try_get::<String, _>("name")?,
            "tag": r.try_get::<String, _>("tag")?,
            "criticalIssues": r.try_get::<i32, _>("critical_issues")?,
            "majorIssues": r.try_get::<i32, _>("major_issues")?,
            "mediumIssues": r.try_get::<i32, _>("medium_issues")?,
            "lowIssues": r.try_get::<i32, _>("low_issues")?,
            "lastScanned": r.try_get::<Option<chrono::DateTime<chrono::Utc>>, _>("last_scanned")?,
        }));
    }
    Ok(Json(out))
}

/// Live 6-component health probes for Cluster Setup & Operations checklist.
async fn cluster_health_probes(
    State(state): State<AppState>,
    user: AuthUser,
    Path(cluster_id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_human()?;
    let cluster_row = sqlx::query(
        "SELECT name, kube_config_encrypted, is_enforcement_enabled, is_image_scanning_enforcement_enabled
         FROM clusters WHERE id = $1 AND deleted_at IS NULL",
    )
    .bind(cluster_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("cluster not found".into()))?;

    let cluster_name: String = cluster_row.try_get("name")?;
    let enc_kc: Option<String> = cluster_row.try_get("kube_config_encrypted")?;
    let webhook_enforced: bool = cluster_row.try_get("is_enforcement_enabled")?;
    let img_scan_enforced: bool = cluster_row.try_get("is_image_scanning_enforcement_enabled")?;

    // 1. Live Kubernetes API + 4. Gatekeeper CRD discovery
    let k8s_client = match enc_kc {
        Some(ref cipher) if !cipher.is_empty() => state
            .crypto
            .decrypt(cipher)
            .ok()
            .and_then(|yaml| K8sClient::from_kubeconfig_yaml(&yaml).ok()),
        _ => K8sClient::from_in_cluster().ok(),
    };

    let (k8s_reachable, k8s_version, gk_installed, gk_api_version, gk_template_count) =
        if let Some(k8s) = k8s_client {
            let ver = k8s.server_version().await.ok().map(|v| v.git_version);
            let gk_ver = k8s.discover_gatekeeper_template_version().await;
            let tpl_count = if let Some(ref v) = gk_ver {
                k8s.list_paginated(
                    &format!("/apis/templates.gatekeeper.sh/{v}/constrainttemplates"),
                    200,
                )
                .await
                .map(|items| items.len())
                .unwrap_or(0)
            } else {
                0
            };
            (
                ver.is_some(),
                ver,
                gk_ver.is_some(),
                gk_ver.map(|v| format!("templates.gatekeeper.sh/{v}")),
                tpl_count,
            )
        } else {
            (false, None, false, None, 0)
        };

    // 2. Admission Webhook TLS + recent denies
    let tls_configured =
        state.config.tls_cert_path.is_some() && state.config.tls_key_path.is_some();
    let recent_denies: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::BIGINT FROM cluster_events
         WHERE cluster_id = $1 AND type = 'admission_deny' AND created_at > NOW() - INTERVAL '24 hours'",
    )
    .bind(cluster_id)
    .fetch_one(&state.db)
    .await
    .unwrap_or(0);

    // 3. Trawler worker queue & last completed scan
    let queued_jobs: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::BIGINT FROM scan_jobs WHERE cluster_id = $1 AND status IN ('queued', 'failed')",
    )
    .bind(cluster_id)
    .fetch_one(&state.db)
    .await
    .unwrap_or(0);
    let running_jobs: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::BIGINT FROM scan_jobs WHERE cluster_id = $1 AND status = 'running'",
    )
    .bind(cluster_id)
    .fetch_one(&state.db)
    .await
    .unwrap_or(0);
    let last_scan_at: Option<chrono::DateTime<chrono::Utc>> = sqlx::query_scalar(
        "SELECT MAX(last_scanned) FROM images WHERE cluster_id = $1 AND deleted_at IS NULL",
    )
    .bind(cluster_id)
    .fetch_one(&state.db)
    .await
    .ok()
    .flatten();

    // 5. Falco ingestion & notification status
    let falco_24h: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::BIGINT FROM project_falco_logs
         WHERE cluster_id = $1 AND event_timestamp > NOW() - INTERVAL '24 hours'",
    )
    .bind(cluster_id)
    .fetch_one(&state.db)
    .await
    .unwrap_or(0);
    let last_falco_at: Option<chrono::DateTime<chrono::Utc>> = sqlx::query_scalar(
        "SELECT MAX(event_timestamp) FROM project_falco_logs WHERE cluster_id = $1",
    )
    .bind(cluster_id)
    .fetch_one(&state.db)
    .await
    .ok()
    .flatten();
    let falco_notify: bool = sqlx::query_scalar(
        "SELECT send_notification_anomaly FROM falco_settings WHERE cluster_id = $1",
    )
    .bind(cluster_id)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten()
    .unwrap_or(false);

    // 6. CIS kube-bench & trivy-k8s cluster pentest freshness
    let last_kube_bench_at: Option<chrono::DateTime<chrono::Utc>> = sqlx::query_scalar(
        "SELECT MAX(created_at) FROM kube_bench WHERE cluster_id = $1 AND deleted_at IS NULL",
    )
    .bind(cluster_id)
    .fetch_one(&state.db)
    .await
    .ok()
    .flatten();
    let last_pentest_at: Option<chrono::DateTime<chrono::Utc>> = sqlx::query_scalar(
        "SELECT MAX(created_at) FROM kube_hunter WHERE cluster_id = $1 AND deleted_at IS NULL",
    )
    .bind(cluster_id)
    .fetch_one(&state.db)
    .await
    .ok()
    .flatten();

    Ok(Json(json!({
        "clusterId": cluster_id,
        "clusterName": cluster_name,
        "baseUrl": state.config.base_url,
        "kubernetesApi": {
            "reachable": k8s_reachable,
            "version": k8s_version
        },
        "admissionWebhook": {
            "enforced": webhook_enforced,
            "imageScanningEnforced": img_scan_enforced,
            "tlsConfigured": tls_configured,
            "tlsPort": state.config.tls_port,
            "recentDenies24h": recent_denies,
            "path": format!("/api/clusters/{cluster_id}/validation")
        },
        "trawler": {
            "queuedJobs": queued_jobs,
            "runningJobs": running_jobs,
            "lastScanAt": last_scan_at
        },
        "gatekeeper": {
            "installed": gk_installed,
            "apiVersion": gk_api_version,
            "templateCount": gk_template_count
        },
        "falco": {
            "events24h": falco_24h,
            "lastEventAt": last_falco_at,
            "notificationsEnabled": falco_notify,
            "webhookPath": format!("/api/falco/{cluster_id}/create?key=<FALCO_API_KEY>")
        },
        "benchmarks": {
            "lastKubeBenchAt": last_kube_bench_at,
            "lastPentestAt": last_pentest_at
        }
    })))
}

/// Returns Kubernetes RBAC (cluster-admin / wildcard `*`) and Pod Security Admission (PSA) posture findings.
async fn get_cluster_posture_audit(
    State(state): State<AppState>,
    user: AuthUser,
    Path(cluster_id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_human()?;
    let cluster_name: String =
        sqlx::query_scalar("SELECT name FROM clusters WHERE id = $1 AND deleted_at IS NULL")
            .bind(cluster_id)
            .fetch_optional(&state.db)
            .await?
            .ok_or_else(|| AppError::NotFound("cluster not found".into()))?;

    let rows = sqlx::query(
        "SELECT id, category, severity, resource_kind, resource_name, namespace, message, remediation, created_at
         FROM cluster_posture_findings
         WHERE cluster_id = $1
         ORDER BY CASE severity WHEN 'CRITICAL' THEN 1 WHEN 'HIGH' THEN 2 WHEN 'MEDIUM' THEN 3 ELSE 4 END,
                  category, resource_name
         LIMIT 500",
    )
    .bind(cluster_id)
    .fetch_all(&state.db)
    .await?;

    let mut rbac_count: usize = 0;
    let mut psa_count: usize = 0;
    let mut critical_count: usize = 0;
    let mut high_count: usize = 0;
    let mut medium_count: usize = 0;
    let mut low_count: usize = 0;
    let mut findings = Vec::with_capacity(rows.len());

    for r in rows {
        let cat: String = r.try_get("category")?;
        let sev: String = r.try_get("severity")?;
        match cat.as_str() {
            "rbac" => rbac_count += 1,
            "psa" => psa_count += 1,
            _ => {}
        }
        match sev.as_str() {
            "CRITICAL" => critical_count += 1,
            "HIGH" => high_count += 1,
            "MEDIUM" => medium_count += 1,
            _ => low_count += 1,
        }
        findings.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "category": cat,
            "severity": sev,
            "resourceKind": r.try_get::<String, _>("resource_kind")?,
            "resourceName": r.try_get::<String, _>("resource_name")?,
            "namespace": r.try_get::<String, _>("namespace")?,
            "message": r.try_get::<String, _>("message")?,
            "remediation": r.try_get::<String, _>("remediation")?,
            "createdAt": r.try_get::<chrono::DateTime<chrono::Utc>, _>("created_at")?,
        }));
    }

    Ok(Json(json!({
        "clusterId": cluster_id,
        "clusterName": cluster_name,
        "summary": {
            "total": findings.len(),
            "rbacCount": rbac_count,
            "psaCount": psa_count,
            "criticalCount": critical_count,
            "highCount": high_count,
            "mediumCount": medium_count,
            "lowCount": low_count,
        },
        "findings": findings,
    })))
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
        .route(
            "/api/clusters/{clusterId}/health-probes",
            get(cluster_health_probes),
        )
        .route(
            "/api/clusters/{clusterId}/posture-audit",
            get(get_cluster_posture_audit),
        )
        .route(
            "/api/clusters/{clusterId}/validation",
            post(validate_admission_v1),
        )
        .route("/api/namespaces", get(list_namespaces))
        .route("/api/namespaces/current", get(list_namespaces))
        .route("/api/namespaces/history", get(list_namespaces_history))
        .route("/api/namespaces/{clusterId}/count", get(count_namespaces))
        .route("/api/deployments", get(list_deployments))
        .route("/api/deployments/history", get(list_deployments))
        .route("/api/k8s-pods", get(list_pods))
        .route("/api/k8s-pods/search", get(list_pods))
        .route("/api/k8s-pods/summary", get(pods_summary))
        .route("/api/k8s-pods/{podIdentifier}", get(get_pod_detail))
        .route("/api/k8s-images", get(list_k8s_images))
}
