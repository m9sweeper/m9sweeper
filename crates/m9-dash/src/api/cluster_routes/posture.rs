//! Live cluster observability endpoints:
//! - [`cluster_health_probes`]: 6-component live readiness checklist (Kubernetes API,
//!   Admission Webhook Rustls TLS, Trawler queue, OPA Gatekeeper CRDs, Falco, Benchmarks)
//! - [`get_cluster_posture_audit`]: Kubernetes RBAC (`cluster-admin` / wildcard `*`) and
//!   Pod Security Admission (`enforce=restricted`) posture findings captured by `cluster:sync`

use crate::db::Row;
use axum::{
    Json, Router,
    extract::{Path, State},
    routing::get,
};
use serde_json::{Value, json};

use crate::{
    auth::AuthUser,
    error::{AppError, AppResult},
    k8s::K8sClient,
    state::AppState,
};

/// Runs live readiness probes across all 6 core m9sweeper cluster subsystems.
async fn cluster_health_probes(
    State(state): State<AppState>,
    user: AuthUser,
    Path(cluster_id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_human()?;
    let cluster_row = crate::db::query(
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
    let recent_denies: i64 = crate::db::query_scalar(
        "SELECT COUNT(*)::BIGINT FROM cluster_events
         WHERE cluster_id = $1 AND type = 'admission_deny' AND created_at > NOW() - INTERVAL '24 hours'",
    )
    .bind(cluster_id)
    .fetch_one(&state.db)
    .await
    .unwrap_or(0);

    // 3. Trawler worker queue & last completed scan
    let queued_jobs: i64 = crate::db::query_scalar(
        "SELECT COUNT(*)::BIGINT FROM scan_jobs WHERE cluster_id = $1 AND status IN ('queued', 'failed')",
    )
    .bind(cluster_id)
    .fetch_one(&state.db)
    .await
    .unwrap_or(0);
    let running_jobs: i64 = crate::db::query_scalar(
        "SELECT COUNT(*)::BIGINT FROM scan_jobs WHERE cluster_id = $1 AND status = 'running'",
    )
    .bind(cluster_id)
    .fetch_one(&state.db)
    .await
    .unwrap_or(0);
    let last_scan_at: Option<chrono::DateTime<chrono::Utc>> = crate::db::query_scalar(
        "SELECT MAX(last_scanned) FROM images WHERE cluster_id = $1 AND deleted_at IS NULL",
    )
    .bind(cluster_id)
    .fetch_one(&state.db)
    .await
    .ok()
    .flatten();

    // 5. Falco ingestion & notification status
    let falco_24h: i64 = crate::db::query_scalar(
        "SELECT COUNT(*)::BIGINT FROM project_falco_logs
         WHERE cluster_id = $1 AND event_timestamp > NOW() - INTERVAL '24 hours'",
    )
    .bind(cluster_id)
    .fetch_one(&state.db)
    .await
    .unwrap_or(0);
    let last_falco_at: Option<chrono::DateTime<chrono::Utc>> = crate::db::query_scalar(
        "SELECT MAX(event_timestamp) FROM project_falco_logs WHERE cluster_id = $1",
    )
    .bind(cluster_id)
    .fetch_one(&state.db)
    .await
    .ok()
    .flatten();
    let falco_notify: bool = crate::db::query_scalar(
        "SELECT send_notification_anomaly FROM falco_settings WHERE cluster_id = $1",
    )
    .bind(cluster_id)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten()
    .unwrap_or(false);

    // 6. CIS kube-bench & trivy-k8s cluster pentest freshness
    let last_kube_bench_at: Option<chrono::DateTime<chrono::Utc>> = crate::db::query_scalar(
        "SELECT MAX(created_at) FROM kube_bench WHERE cluster_id = $1 AND deleted_at IS NULL",
    )
    .bind(cluster_id)
    .fetch_one(&state.db)
    .await
    .ok()
    .flatten();
    let last_pentest_at: Option<chrono::DateTime<chrono::Utc>> = crate::db::query_scalar(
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

/// Returns Kubernetes RBAC (`cluster-admin` / wildcard `*`) and Pod Security Admission (PSA)
/// posture findings sorted by severity (`CRITICAL` → `LOW`).
async fn get_cluster_posture_audit(
    State(state): State<AppState>,
    user: AuthUser,
    Path(cluster_id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_human()?;
    let cluster_name: String =
        crate::db::query_scalar("SELECT name FROM clusters WHERE id = $1 AND deleted_at IS NULL")
            .bind(cluster_id)
            .fetch_optional(&state.db)
            .await?
            .ok_or_else(|| AppError::NotFound("cluster not found".into()))?;

    let rows = crate::db::query(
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
            "/api/clusters/{clusterId}/health-probes",
            get(cluster_health_probes),
        )
        .route(
            "/api/clusters/{clusterId}/posture-audit",
            get(get_cluster_posture_audit),
        )
}
