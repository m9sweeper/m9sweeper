//! Synced Kubernetes workload inventory endpoints (namespaces, deployments,
//! pods, pod container breakdown, running images, and historical snapshots).

use crate::db::Row;
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    routing::get,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    auth::AuthUser,
    error::{AppError, AppResult},
    state::AppState,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InventoryQuery {
    cluster_id: Option<i64>,
    namespace: Option<String>,
    search: Option<String>,
    date: Option<String>,
}

/// Lists synced Kubernetes namespaces, optionally filtered by `clusterId`.
async fn list_namespaces(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<InventoryQuery>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = crate::db::query(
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

/// Lists daily historical namespace compliance snapshots.
async fn list_namespaces_history(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<InventoryQuery>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = crate::db::query(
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

/// Returns the total count of synced namespaces for a cluster.
async fn count_namespaces(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(cluster_id): Path<i64>,
) -> AppResult<Json<Value>> {
    let count: i64 =
        crate::db::query_scalar("SELECT COUNT(*) FROM kubernetes_namespaces WHERE cluster_id = $1")
            .bind(cluster_id)
            .fetch_one(&state.db)
            .await?;
    Ok(Json(json!({ "count": count })))
}

/// Lists synced Kubernetes deployments, optionally filtered by `clusterId` and `namespace`.
async fn list_deployments(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<InventoryQuery>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = crate::db::query(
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

/// Lists synced Kubernetes pods with optional cluster, namespace, and substring name filters.
async fn list_pods(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<InventoryQuery>,
) -> AppResult<Json<Vec<Value>>> {
    let search_like = q.search.map(|s| format!("%{}%", s.trim()));
    let rows = crate::db::query(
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

/// Returns pod details along with all attached container, initContainer, and ephemeralContainer images.
async fn get_pod_detail(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(pod_id): Path<String>,
    Query(q): Query<InventoryQuery>,
) -> AppResult<Json<Value>> {
    let r = crate::db::query(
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
    let img_rows = crate::db::query(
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

/// Aggregates compliant vs non-compliant pod totals and compliance percentage.
async fn pods_summary(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<InventoryQuery>,
) -> AppResult<Json<Value>> {
    let row = crate::db::query(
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

/// Lists images currently marked `running_in_cluster = TRUE`, ranked by Critical/High CVEs.
async fn list_k8s_images(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<InventoryQuery>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = crate::db::query(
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

pub fn router() -> Router<AppState> {
    Router::new()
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
