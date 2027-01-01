//! CIS Kubernetes Benchmark (`kube-bench`) and Cluster Pentest (`trivy k8s` + legacy
//! `kube-hunter`) ingestion and retrieval endpoints.

use crate::db::Row;
use axum::{
    Json, Router,
    extract::{Path, State},
    routing::{get, post},
};
use m9_shared::{auth::Authority, trivy};
use serde_json::{Value, json};

use crate::{
    auth::AuthUser,
    error::{AppError, AppResult},
    state::AppState,
};

/// Ingests a `kube-bench` JSON report (`KUBE_BENCH` or `SUPER_ADMIN` authority).
async fn ingest_kube_bench(
    State(state): State<AppState>,
    user: AuthUser,
    Path(cluster_id): Path<i64>,
    Json(payload): Json<Value>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::KubeBench, Authority::SuperAdmin])?;
    let totals = payload.get("Totals").cloned().unwrap_or_else(
        || json!({ "total_pass": 0, "total_fail": 0, "total_warn": 0, "total_info": 0 }),
    );
    let id: i64 = crate::db::query_scalar(
        "INSERT INTO kube_bench (cluster_id, results_json, results_summary)
         VALUES ($1, $2, $3) RETURNING id",
    )
    .bind(cluster_id)
    .bind(&payload)
    .bind(&totals)
    .fetch_one(&state.db)
    .await?;
    Ok(Json(json!({ "id": id, "summary": totals })))
}

/// Lists the 50 most recent `kube-bench` reports for a cluster.
async fn list_kube_bench_reports(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(cluster_id): Path<i64>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = crate::db::query(
        "SELECT id, results_summary, created_at FROM kube_bench WHERE cluster_id = $1 AND deleted_at IS NULL ORDER BY created_at DESC LIMIT 50",
    )
    .bind(cluster_id)
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let id: i64 = r.try_get("id")?;
        out.push(json!({
            "id": id,
            "uuid": format!("kb-{id}"),
            "summary": r.try_get::<Value, _>("results_summary")?,
            "createdAt": r.try_get::<chrono::DateTime<chrono::Utc>, _>("created_at")?,
        }));
    }
    Ok(Json(out))
}

/// Fetches a full `kube-bench` report by numeric ID.
async fn get_kube_bench_report(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(id): Path<i64>,
) -> AppResult<Json<Value>> {
    let r = crate::db::query(
        "SELECT id, cluster_id, results_json, results_summary, created_at FROM kube_bench WHERE id = $1 AND deleted_at IS NULL",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("kube-bench report not found".into()))?;
    let rid: i64 = r.try_get("id")?;
    Ok(Json(json!({
        "id": rid,
        "clusterId": r.try_get::<i64, _>("cluster_id")?,
        "uuid": format!("kb-{rid}"),
        "resultsJson": r.try_get::<Value, _>("results_json")?,
        "summary": r.try_get::<Value, _>("results_summary")?,
        "createdAt": r.try_get::<chrono::DateTime<chrono::Utc>, _>("created_at")?,
    })))
}

/// Soft-deletes a `kube-bench` report (`SUPER_ADMIN` only).
async fn delete_kube_bench_report(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin])?;
    crate::db::query("UPDATE kube_bench SET deleted_at = NOW() WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "deleted": true })))
}

/// Returns supported CIS Kubernetes Benchmark target profiles.
async fn kube_bench_config_options(_user: AuthUser) -> Json<Vec<&'static str>> {
    Json(vec!["eks", "aks", "gke", "ack", "master", "node"])
}

/// Ingests either a `trivy k8s` JSON posture report or a legacy `kube-hunter` payload.
async fn ingest_cluster_pentest(
    State(state): State<AppState>,
    user: AuthUser,
    Path(cluster_id): Path<i64>,
    Json(payload): Json<Value>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::KubeHunter, Authority::SuperAdmin])?;
    let raw_str = serde_json::to_string(&payload).unwrap_or_default();
    let parsed = trivy::parse_cluster_pentest_json(&raw_str).unwrap_or_default();
    let normalized = json!({
        "nodes": parsed.nodes,
        "services": parsed.services,
        "vulnerabilities": parsed.vulnerabilities
    });

    let id: i64 = crate::db::query_scalar(
        "INSERT INTO kube_hunter (cluster_id, uuid, nodes, services, vulnerabilities)
         VALUES ($1, $2, '[]'::jsonb, '[]'::jsonb, $3) RETURNING id",
    )
    .bind(cluster_id)
    .bind(uuid::Uuid::now_v7().to_string())
    .bind(&normalized)
    .fetch_one(&state.db)
    .await?;

    Ok(Json(json!({ "id": id, "clusterId": cluster_id })))
}

/// Lists the 50 most recent cluster pentest reports for a cluster.
async fn list_cluster_pentest_reports(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(cluster_id): Path<i64>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = crate::db::query(
        "SELECT id, uuid, vulnerabilities, created_at FROM kube_hunter WHERE cluster_id = $1 AND deleted_at IS NULL ORDER BY created_at DESC LIMIT 50",
    )
    .bind(cluster_id)
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "uuid": r.try_get::<String, _>("uuid")?,
            "vulnerabilities": r.try_get::<Value, _>("vulnerabilities")?,
            "createdAt": r.try_get::<chrono::DateTime<chrono::Utc>, _>("created_at")?,
        }));
    }
    Ok(Json(out))
}

/// Returns the Helm command snippet for enabling scheduled `m9-trawler k8s-scan` pentesting.
async fn get_cluster_pentest_manifest(
    State(state): State<AppState>,
    _user: AuthUser,
) -> Json<Value> {
    let base = state.config.base_url.trim_end_matches('/');
    Json(json!({
        "helmCommand": format!("helm upgrade --install m9sweeper ./charts/m9sweeper --set trivyK8s.enabled=true --set global.baseUrl={base}"),
        "engine": "trivy-k8s (m9-trawler k8s-scan)"
    }))
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/kube-bench/config/get-options",
            get(kube_bench_config_options),
        )
        .route(
            "/api/kube-bench/cluster/{clusterId}",
            get(list_kube_bench_reports),
        )
        .route(
            "/api/kube-bench/{id}",
            get(get_kube_bench_report)
                .post(ingest_kube_bench)
                .delete(delete_kube_bench_report),
        )
        .route(
            "/api/kubehunter/hunter/{clusterId}",
            post(ingest_cluster_pentest),
        )
        .route(
            "/api/kubehunter/cluster/{clusterId}",
            get(list_cluster_pentest_reports),
        )
        .route(
            "/api/cluster-pentest/config/manifest",
            get(get_cluster_pentest_manifest),
        )
        .route(
            "/api/cluster-pentest/{clusterId}",
            get(list_cluster_pentest_reports).post(ingest_cluster_pentest),
        )
}
