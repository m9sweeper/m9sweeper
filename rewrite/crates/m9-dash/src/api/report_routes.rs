//! Security reporting, CSV exports, multi-cluster vulnerability drift diffs,
//! SARIF 2.1.0 export, and 5-section printable Security Audit Report routes.
//!
//! All reporting routes enforce `user.require_human()?` so machine service keys
//! cannot exfiltrate org-wide vulnerability reports.

use crate::db::Row;
use axum::{
    Json, Router,
    extract::{Query, State},
    http::header,
    response::IntoResponse,
    routing::get,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{auth::AuthUser, error::AppResult, state::AppState};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReportQuery {
    cluster_id: Option<i64>,
    #[serde(default = "default_limit")]
    limit: i64,
    start_date: Option<String>,
    end_date: Option<String>,
    format: Option<String>,
}

const fn default_limit() -> i64 {
    100
}

async fn vulnerability_export(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<ReportQuery>,
) -> AppResult<Json<Vec<Value>>> {
    user.require_human()?;
    let limit = q.limit.clamp(1, 500);
    let rows = crate::db::query(
        "SELECT i.id AS image_id, i.cluster_id, i.url, i.name, i.tag, i.running_in_cluster,
                iss.type AS cve, iss.severity, iss.is_fixable, iss.package_name, iss.installed_version, iss.fixed_version
         FROM images i
         JOIN image_scan_results r ON r.image_id = i.id
         JOIN image_scan_results_issues iss ON iss.image_results_id = r.id
         WHERE i.deleted_at IS NULL AND ($1::BIGINT IS NULL OR i.cluster_id = $1)
         ORDER BY iss.id DESC LIMIT $2",
    )
    .bind(q.cluster_id)
    .bind(limit)
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "imageId": r.try_get::<i64, _>("image_id")?,
            "clusterId": r.try_get::<i64, _>("cluster_id")?,
            "image": format!("{}/{}:{}", r.try_get::<String, _>("url")?, r.try_get::<String, _>("name")?, r.try_get::<String, _>("tag")?),
            "runningInCluster": r.try_get::<bool, _>("running_in_cluster")?,
            "cve": r.try_get::<String, _>("cve")?,
            "severity": r.try_get::<String, _>("severity")?,
            "isFixable": r.try_get::<bool, _>("is_fixable")?,
            "packageName": r.try_get::<String, _>("package_name")?,
            "installedVersion": r.try_get::<String, _>("installed_version")?,
            "fixedVersion": r.try_get::<String, _>("fixed_version")?,
        }));
    }
    Ok(Json(out))
}

async fn vulnerability_export_csv(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<ReportQuery>,
) -> AppResult<impl IntoResponse> {
    user.require_human()?;
    let rows = crate::db::query(
        "SELECT i.url, i.name, i.tag, iss.type AS cve, iss.severity, iss.is_fixable, iss.package_name, iss.installed_version, iss.fixed_version
         FROM images i
         JOIN image_scan_results r ON r.image_id = i.id
         JOIN image_scan_results_issues iss ON iss.image_results_id = r.id
         WHERE i.deleted_at IS NULL AND ($1::BIGINT IS NULL OR i.cluster_id = $1)
         ORDER BY iss.id DESC LIMIT 10000",
    )
    .bind(q.cluster_id)
    .fetch_all(&state.db)
    .await?;
    let mut csv = String::from("image,cve,severity,fixable,package,installed,fixed\n");
    for r in rows {
        let img = format!(
            "{}/{}:{}",
            r.try_get::<String, _>("url")?,
            r.try_get::<String, _>("name")?,
            r.try_get::<String, _>("tag")?,
        );
        csv.push_str(&format!(
            "{},{},{},{},{},{},{}\n",
            crate::api::csv::escape_csv_field(&img),
            crate::api::csv::escape_csv_field(&r.try_get::<String, _>("cve")?),
            crate::api::csv::escape_csv_field(&r.try_get::<String, _>("severity")?),
            r.try_get::<bool, _>("is_fixable")?,
            crate::api::csv::escape_csv_field(&r.try_get::<String, _>("package_name")?),
            crate::api::csv::escape_csv_field(&r.try_get::<String, _>("installed_version")?),
            crate::api::csv::escape_csv_field(&r.try_get::<String, _>("fixed_version")?),
        ));
    }
    Ok(crate::api::csv::csv_download_response(
        "vulnerability-export.csv",
        csv,
    ))
}

async fn running_vulnerabilities(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<ReportQuery>,
) -> AppResult<Json<Vec<Value>>> {
    user.require_human()?;
    let rows = crate::db::query(
        "SELECT id, cluster_id, url, name, tag, critical_issues, major_issues, medium_issues, low_issues, negligible_issues, last_scanned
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
            "image": format!("{}/{}:{}", r.try_get::<String, _>("url")?, r.try_get::<String, _>("name")?, r.try_get::<String, _>("tag")?),
            "critical": r.try_get::<i32, _>("critical_issues")?,
            "major": r.try_get::<i32, _>("major_issues")?,
            "medium": r.try_get::<i32, _>("medium_issues")?,
            "low": r.try_get::<i32, _>("low_issues")?,
            "negligible": r.try_get::<i32, _>("negligible_issues")?,
            "lastScanned": r.try_get::<Option<chrono::DateTime<chrono::Utc>>, _>("last_scanned")?,
        }));
    }
    Ok(Json(out))
}

async fn worst_images(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<ReportQuery>,
) -> AppResult<Json<Vec<Value>>> {
    user.require_human()?;
    let limit = q.limit.clamp(1, 50);
    let rows = crate::db::query(
        "SELECT id, cluster_id, url, name, tag, critical_issues, major_issues, medium_issues, low_issues
         FROM images
         WHERE deleted_at IS NULL AND ($1::BIGINT IS NULL OR cluster_id = $1)
         ORDER BY critical_issues DESC, major_issues DESC, medium_issues DESC, low_issues DESC
         LIMIT $2",
    )
    .bind(q.cluster_id)
    .bind(limit)
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "clusterId": r.try_get::<i64, _>("cluster_id")?,
            "image": format!("{}/{}:{}", r.try_get::<String, _>("url")?, r.try_get::<String, _>("name")?, r.try_get::<String, _>("tag")?),
            "critical": r.try_get::<i32, _>("critical_issues")?,
            "major": r.try_get::<i32, _>("major_issues")?,
            "medium": r.try_get::<i32, _>("medium_issues")?,
            "low": r.try_get::<i32, _>("low_issues")?,
        }));
    }
    Ok(Json(out))
}

async fn historical_vulnerabilities(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<ReportQuery>,
) -> AppResult<Json<Vec<Value>>> {
    user.require_human()?;
    let rows = crate::db::query(
        "SELECT h.saved_date,
                COALESCE(SUM(i.critical_issues), 0)::BIGINT AS critical,
                COALESCE(SUM(i.major_issues), 0)::BIGINT AS major,
                COALESCE(SUM(i.medium_issues), 0)::BIGINT AS medium,
                COALESCE(SUM(i.low_issues), 0)::BIGINT AS low
         FROM history_kubernetes_images h
         LEFT JOIN images i ON i.id = h.image_id
         WHERE ($1::BIGINT IS NULL OR h.cluster_id = $1)
         GROUP BY h.saved_date
         ORDER BY h.saved_date DESC LIMIT 90",
    )
    .bind(q.cluster_id)
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "date": r.try_get::<chrono::NaiveDate, _>("saved_date")?,
            "critical": r.try_get::<i64, _>("critical")?,
            "major": r.try_get::<i64, _>("major")?,
            "medium": r.try_get::<i64, _>("medium")?,
            "low": r.try_get::<i64, _>("low")?,
        }));
    }
    Ok(Json(out))
}

async fn vulnerability_difference(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<ReportQuery>,
) -> AppResult<Json<Value>> {
    user.require_human()?;
    let start = q.start_date.unwrap_or_default();
    let end = q.end_date.unwrap_or_default();
    let row = crate::db::query(
        "SELECT COALESCE(SUM(critical_issues), 0)::BIGINT AS critical,
                COALESCE(SUM(major_issues), 0)::BIGINT AS major,
                COALESCE(SUM(medium_issues), 0)::BIGINT AS medium,
                COALESCE(SUM(low_issues), 0)::BIGINT AS low
         FROM images WHERE deleted_at IS NULL AND ($1::BIGINT IS NULL OR cluster_id = $1)",
    )
    .bind(q.cluster_id)
    .fetch_one(&state.db)
    .await?;

    let cur_crit: i64 = row.try_get("critical")?;
    let cur_maj: i64 = row.try_get("major")?;
    let cur_med: i64 = row.try_get("medium")?;
    let cur_low: i64 = row.try_get("low")?;

    // Compute real added/fixed/persisted CVEs between earliest & latest scan per image
    let scan_pairs = crate::db::query(
        "WITH ranked AS (
            SELECT sr.id, sr.image_id, i.url || '/' || i.name || ':' || i.tag AS image_ref,
                   ROW_NUMBER() OVER (PARTITION BY sr.image_id ORDER BY sr.finished_at ASC) AS rn_first,
                   ROW_NUMBER() OVER (PARTITION BY sr.image_id ORDER BY sr.finished_at DESC) AS rn_last,
                   COUNT(*) OVER (PARTITION BY sr.image_id) AS scan_cnt
            FROM image_scan_results sr
            JOIN images i ON i.id = sr.image_id
            WHERE i.deleted_at IS NULL AND ($1::BIGINT IS NULL OR i.cluster_id = $1)
         )
         SELECT f.image_ref, f.id AS first_id, l.id AS last_id
         FROM ranked f
         JOIN ranked l ON l.image_id = f.image_id AND l.rn_last = 1
         WHERE f.rn_first = 1 AND f.scan_cnt >= 2
         LIMIT 50",
    )
    .bind(q.cluster_id)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();

    let mut added = Vec::new();
    let mut fixed = Vec::new();
    let mut persisted_count: i64 = 0;

    for pair in scan_pairs {
        let image_ref: String = pair.try_get("image_ref")?;
        let first_id: i64 = pair.try_get("first_id")?;
        let last_id: i64 = pair.try_get("last_id")?;

        let first_rows = crate::db::query(
            "SELECT type, severity, package_name, fixed_version FROM image_scan_results_issues WHERE image_results_id = $1 LIMIT 500",
        )
        .bind(first_id)
        .fetch_all(&state.db)
        .await
        .unwrap_or_default();
        let last_rows = crate::db::query(
            "SELECT type, severity, package_name, fixed_version FROM image_scan_results_issues WHERE image_results_id = $1 LIMIT 500",
        )
        .bind(last_id)
        .fetch_all(&state.db)
        .await
        .unwrap_or_default();

        let mut first_set = std::collections::HashSet::new();
        for r in &first_rows {
            let cve: String = r.try_get("type").unwrap_or_default();
            let pkg: String = r.try_get("package_name").unwrap_or_default();
            first_set.insert((cve, pkg));
        }
        let mut last_set = std::collections::HashSet::new();
        for r in &last_rows {
            let cve: String = r.try_get("type").unwrap_or_default();
            let sev: String = r.try_get("severity").unwrap_or_default();
            let pkg: String = r.try_get("package_name").unwrap_or_default();
            let fix: String = r.try_get("fixed_version").unwrap_or_default();
            let key = (cve.clone(), pkg.clone());
            if first_set.contains(&key) {
                persisted_count += 1;
            } else if added.len() < 100 {
                added.push(json!({
                    "image": image_ref,
                    "cve": cve,
                    "severity": sev,
                    "packageName": pkg,
                    "fixedVersion": fix
                }));
            }
            last_set.insert(key);
        }
        for r in &first_rows {
            let cve: String = r.try_get("type").unwrap_or_default();
            let sev: String = r.try_get("severity").unwrap_or_default();
            let pkg: String = r.try_get("package_name").unwrap_or_default();
            if !last_set.contains(&(cve.clone(), pkg.clone())) && fixed.len() < 100 {
                fixed.push(json!({
                    "image": image_ref,
                    "cve": cve,
                    "severity": sev,
                    "packageName": pkg
                }));
            }
        }
    }

    // Multi-cluster posture comparison across all active clusters
    let drift_rows = crate::db::query(
        "SELECT c.id, c.name,
                COUNT(DISTINCT i.id)::BIGINT AS images,
                COALESCE(SUM(i.critical_issues), 0)::BIGINT AS critical,
                COALESCE(SUM(i.major_issues), 0)::BIGINT AS major,
                (SELECT COUNT(*)::BIGINT FROM kubernetes_pods p WHERE p.cluster_id = c.id AND p.compliant = TRUE) AS compliant_pods,
                (SELECT COUNT(*)::BIGINT FROM kubernetes_pods p WHERE p.cluster_id = c.id) AS total_pods
         FROM clusters c
         LEFT JOIN images i ON i.cluster_id = c.id AND i.deleted_at IS NULL
         WHERE c.deleted_at IS NULL
         GROUP BY c.id, c.name
         ORDER BY critical DESC, major DESC, c.id ASC
         LIMIT 50",
    )
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();

    let mut cluster_drift = Vec::with_capacity(drift_rows.len());
    for dr in drift_rows {
        cluster_drift.push(json!({
            "clusterId": dr.try_get::<i64, _>("id")?,
            "clusterName": dr.try_get::<String, _>("name")?,
            "images": dr.try_get::<i64, _>("images")?,
            "critical": dr.try_get::<i64, _>("critical")?,
            "major": dr.try_get::<i64, _>("major")?,
            "compliantPods": dr.try_get::<i64, _>("compliant_pods")?,
            "totalPods": dr.try_get::<i64, _>("total_pods")?,
        }));
    }

    Ok(Json(json!({
        "startDate": start,
        "endDate": end,
        "currentTotals": {
            "critical": cur_crit,
            "major": cur_maj,
            "medium": cur_med,
            "low": cur_low,
        },
        "added": added,
        "fixed": fixed,
        "persistedCount": persisted_count,
        "clusterDrift": cluster_drift
    })))
}

/// SARIF 2.1.0 export compatible with GitHub Security Code Scanning & GitLab Security Dashboards.
async fn sarif_export(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<ReportQuery>,
) -> AppResult<impl IntoResponse> {
    user.require_human()?;
    let rows = crate::db::query(
        "SELECT i.url || '/' || i.name || ':' || i.tag AS image_ref,
                iss.type AS cve, iss.severity, iss.package_name,
                iss.installed_version, iss.fixed_version, iss.description
         FROM images i
         JOIN image_scan_results r ON r.image_id = i.id
         JOIN image_scan_results_issues iss ON iss.image_results_id = r.id
         WHERE i.deleted_at IS NULL AND ($1::BIGINT IS NULL OR i.cluster_id = $1)
         ORDER BY iss.id DESC LIMIT 2000",
    )
    .bind(q.cluster_id)
    .fetch_all(&state.db)
    .await?;

    let mut rules_map = std::collections::BTreeMap::<String, Value>::new();
    let mut results = Vec::with_capacity(rows.len());

    for r in rows {
        let img: String = r.try_get("image_ref")?;
        let cve: String = r.try_get("cve")?;
        let sev: String = r.try_get("severity")?;
        let pkg: String = r.try_get("package_name")?;
        let installed: String = r.try_get("installed_version")?;
        let fixed: String = r.try_get("fixed_version")?;
        let desc: String = r.try_get("description")?;

        let level = match sev.as_str() {
            "CRITICAL" | "HIGH" => "error",
            "MEDIUM" => "warning",
            _ => "note",
        };
        rules_map.entry(cve.clone()).or_insert_with(|| {
            json!({
                "id": cve,
                "shortDescription": { "text": format!("{cve} ({sev}) in {pkg}") },
                "fullDescription": { "text": if desc.is_empty() { format!("Vulnerability {cve} detected by m9sweeper Trivy scanner.") } else { desc } },
                "properties": { "tags": ["security", "container", sev.to_lowercase()] }
            })
        });
        results.push(json!({
            "ruleId": cve,
            "level": level,
            "message": {
                "text": format!("{cve} ({sev}) in {pkg} {installed} (fixed: {}) on image {img}", if fixed.is_empty() { "none" } else { &fixed })
            },
            "locations": [{
                "physicalLocation": {
                    "artifactLocation": { "uri": img }
                }
            }]
        }));
    }

    let sarif = json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {
                "driver": {
                    "name": "m9sweeper",
                    "version": m9_shared::APP_VERSION,
                    "informationUri": "https://m9sweeper.io",
                    "rules": rules_map.into_values().collect::<Vec<_>>()
                }
            },
            "results": results
        }]
    });

    Ok((
        [
            (
                header::CONTENT_TYPE,
                "application/sarif+json; charset=utf-8",
            ),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"m9sweeper-report.sarif\"",
            ),
        ],
        sarif.to_string(),
    ))
}

async fn security_audit_report(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<ReportQuery>,
) -> AppResult<impl IntoResponse> {
    user.require_human()?;
    let cid = q.cluster_id.unwrap_or(1);
    let cluster_name: String = crate::db::query_scalar("SELECT name FROM clusters WHERE id = $1")
        .bind(cid)
        .fetch_optional(&state.db)
        .await?
        .unwrap_or_else(|| format!("Cluster #{cid}"));

    let img_stats = crate::db::query(
        "SELECT COUNT(*)::BIGINT AS total_images,
                COALESCE(SUM(critical_issues), 0)::BIGINT AS critical,
                COALESCE(SUM(major_issues), 0)::BIGINT AS major,
                COALESCE(SUM(medium_issues), 0)::BIGINT AS medium,
                COALESCE(SUM(low_issues), 0)::BIGINT AS low
         FROM images WHERE cluster_id = $1 AND deleted_at IS NULL",
    )
    .bind(cid)
    .fetch_one(&state.db)
    .await?;

    let total_images: i64 = img_stats.try_get("total_images")?;
    let critical: i64 = img_stats.try_get("critical")?;
    let major: i64 = img_stats.try_get("major")?;
    let medium: i64 = img_stats.try_get("medium")?;
    let low: i64 = img_stats.try_get("low")?;

    let falco_count: i64 = crate::db::query_scalar(
        "SELECT COUNT(*)::BIGINT FROM project_falco_logs WHERE cluster_id = $1",
    )
    .bind(cid)
    .fetch_one(&state.db)
    .await
    .unwrap_or(0);

    let pod_stats = crate::db::query(
        "SELECT COUNT(*) FILTER (WHERE compliant = TRUE)::BIGINT AS compliant,
                COUNT(*) FILTER (WHERE compliant = FALSE)::BIGINT AS non_compliant
         FROM kubernetes_pods WHERE cluster_id = $1",
    )
    .bind(cid)
    .fetch_one(&state.db)
    .await?;
    let pods_compliant: i64 = pod_stats.try_get("compliant")?;
    let pods_noncompliant: i64 = pod_stats.try_get("non_compliant")?;

    let worst_rows = crate::db::query(
        "SELECT url, name, tag, critical_issues, major_issues, medium_issues, low_issues
         FROM images WHERE cluster_id = $1 AND deleted_at IS NULL
         ORDER BY critical_issues DESC, major_issues DESC LIMIT 10",
    )
    .bind(cid)
    .fetch_all(&state.db)
    .await?;

    let latest_bench: Option<Value> = crate::db::query_scalar(
        "SELECT results_summary FROM kube_bench WHERE cluster_id = $1 AND deleted_at IS NULL ORDER BY created_at DESC LIMIT 1",
    )
    .bind(cid)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();

    let pentest_count: i64 = crate::db::query_scalar(
        "SELECT COUNT(*)::BIGINT FROM kube_hunter WHERE cluster_id = $1 AND deleted_at IS NULL",
    )
    .bind(cid)
    .fetch_one(&state.db)
    .await
    .unwrap_or(0);

    let active_exceptions: i64 = crate::db::query_scalar(
        "SELECT COUNT(*)::BIGINT FROM exceptions WHERE status = 'active' AND deleted_at IS NULL",
    )
    .fetch_one(&state.db)
    .await
    .unwrap_or(0);

    let generated_at = chrono::Utc::now().to_rfc3339();
    if q.format.as_deref() == Some("json") {
        return Ok((
            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
            json!({
                "clusterId": cid,
                "clusterName": cluster_name,
                "generatedAt": generated_at,
                "images": { "total": total_images, "critical": critical, "major": major, "medium": medium, "low": low },
                "pods": { "compliant": pods_compliant, "nonCompliant": pods_noncompliant },
                "falcoEvents": falco_count,
                "latestKubeBench": latest_bench,
                "clusterPentestReports": pentest_count,
                "activeExceptions": active_exceptions
            })
            .to_string(),
        ));
    }

    let mut worst_html = String::new();
    for r in &worst_rows {
        let img = format!(
            "{}/{}:{}",
            r.try_get::<String, _>("url")?,
            r.try_get::<String, _>("name")?,
            r.try_get::<String, _>("tag")?
        );
        worst_html.push_str(&format!(
            "<tr><td><code>{img}</code></td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
            r.try_get::<i32, _>("critical_issues")?,
            r.try_get::<i32, _>("major_issues")?,
            r.try_get::<i32, _>("medium_issues")?,
            r.try_get::<i32, _>("low_issues")?
        ));
    }
    let bench_summary = latest_bench
        .as_ref()
        .map(|b| {
            format!(
                "Pass: {} | Fail: {} | Warn: {} | Info: {}",
                b.get("total_pass").and_then(Value::as_i64).unwrap_or(0),
                b.get("total_fail").and_then(Value::as_i64).unwrap_or(0),
                b.get("total_warn").and_then(Value::as_i64).unwrap_or(0),
                b.get("total_info").and_then(Value::as_i64).unwrap_or(0),
            )
        })
        .unwrap_or_else(|| "No kube-bench CIS report ingested yet".to_string());

    let html = format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><title>Security Audit Report - {cluster_name}</title><style>@media print{{body{{font-size:10.5pt}} .no-print{{display:none}}}}body{{font-family:system-ui,sans-serif;max-width:960px;margin:2rem auto;padding:0 1rem;color:#0f172a}}h1{{margin-bottom:.25rem}}h2{{margin-top:1.75rem;border-bottom:1px solid #e2e8f0;padding-bottom:.25rem}}table{{width:100%;border-collapse:collapse;margin:.75rem 0}}th,td{{border:1px solid #cbd5e1;padding:0.45rem 0.6rem;text-align:left;font-size:.9rem}}th{{background:#f1f5f9}}.btn{{background:#4f46e5;color:#fff;border:none;padding:.5rem 1rem;border-radius:.375rem;cursor:pointer;font-weight:600}}</style></head><body><div class="no-print" style="float:right"><button class="btn" onclick="window.print()">Print / Save PDF</button></div><h1>m9sweeper Security Audit Report</h1><p><strong>Cluster:</strong> {cluster_name} &middot; <strong>Generated:</strong> {generated_at}</p><h2>1. Image Vulnerability Summary</h2><table><thead><tr><th>Total Images</th><th>Critical</th><th>High / Major</th><th>Medium</th><th>Low</th></tr></thead><tbody><tr><td>{total_images}</td><td>{critical}</td><td>{major}</td><td>{medium}</td><td>{low}</td></tr></tbody></table><h2>2. Top Vulnerable Images</h2><table><thead><tr><th>Image</th><th>Critical</th><th>High</th><th>Medium</th><th>Low</th></tr></thead><tbody>{worst_html}</tbody></table><h2>3. Pod Compliance &amp; Active Exceptions</h2><p>Compliant Pods: <strong>{pods_compliant}</strong> &middot; Non-Compliant Pods: <strong>{pods_noncompliant}</strong> &middot; Active Org Exceptions: <strong>{active_exceptions}</strong></p><h2>4. CIS Kubernetes Benchmark (kube-bench)</h2><p>{bench_summary}</p><h2>5. Runtime Security (Falco) &amp; Cluster Pentest (trivy k8s)</h2><p>Recorded Falco Anomalies: <strong>{falco_count}</strong> &middot; Cluster Pentest Reports: <strong>{pentest_count}</strong></p></body></html>"#
    );
    Ok(([(header::CONTENT_TYPE, "text/html; charset=utf-8")], html))
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/reports/vulnerability-export",
            get(vulnerability_export),
        )
        .route(
            "/api/reports/vulnerability-export/download",
            get(vulnerability_export_csv),
        )
        .route(
            "/api/reports/running-vulnerabilities",
            get(running_vulnerabilities),
        )
        .route(
            "/api/reports/running-vulnerabilities/download",
            get(vulnerability_export_csv),
        )
        .route(
            "/api/reports/historical-vulnerabilities",
            get(historical_vulnerabilities),
        )
        .route(
            "/api/reports/historical-vulnerabilities/download",
            get(vulnerability_export_csv),
        )
        .route("/api/reports/worst-images", get(worst_images))
        .route(
            "/api/reports/vulnerability-difference",
            get(vulnerability_difference),
        )
        .route(
            "/api/reports/vulnerability-difference/download",
            get(vulnerability_export_csv),
        )
        .route(
            "/api/reports/security-audit-report",
            get(security_audit_report),
        )
        .route("/api/reports/sarif", get(sarif_export))
}
