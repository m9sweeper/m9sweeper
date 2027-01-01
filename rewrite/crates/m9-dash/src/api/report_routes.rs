use axum::{
    Json, Router,
    extract::{Query, State},
    http::header,
    response::IntoResponse,
    routing::get,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::Row;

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
    _user: AuthUser,
    Query(q): Query<ReportQuery>,
) -> AppResult<Json<Vec<Value>>> {
    let limit = q.limit.clamp(1, 500);
    let rows = sqlx::query(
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
    _user: AuthUser,
    Query(q): Query<ReportQuery>,
) -> AppResult<impl IntoResponse> {
    let rows = sqlx::query(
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
        csv.push_str(&format!(
            "\"{}/{}:{}\",{},{},{},{},{},{}\n",
            r.try_get::<String, _>("url")?,
            r.try_get::<String, _>("name")?,
            r.try_get::<String, _>("tag")?,
            r.try_get::<String, _>("cve")?,
            r.try_get::<String, _>("severity")?,
            r.try_get::<bool, _>("is_fixable")?,
            r.try_get::<String, _>("package_name")?,
            r.try_get::<String, _>("installed_version")?,
            r.try_get::<String, _>("fixed_version")?,
        ));
    }
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"vulnerability-export.csv\"",
            ),
        ],
        csv,
    ))
}

async fn running_vulnerabilities(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<ReportQuery>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = sqlx::query(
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
    _user: AuthUser,
    Query(q): Query<ReportQuery>,
) -> AppResult<Json<Vec<Value>>> {
    let limit = q.limit.clamp(1, 50);
    let rows = sqlx::query(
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
    _user: AuthUser,
    Query(q): Query<ReportQuery>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = sqlx::query(
        "SELECT saved_date,
                COALESCE(SUM(critical_issues), 0)::BIGINT AS critical,
                COALESCE(SUM(major_issues), 0)::BIGINT AS major,
                COALESCE(SUM(medium_issues), 0)::BIGINT AS medium,
                COALESCE(SUM(low_issues), 0)::BIGINT AS low
         FROM history_kubernetes_images
         WHERE ($1::BIGINT IS NULL OR cluster_id = $1)
         GROUP BY saved_date
         ORDER BY saved_date DESC LIMIT 90",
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
    _user: AuthUser,
    Query(q): Query<ReportQuery>,
) -> AppResult<Json<Value>> {
    let start = q.start_date.unwrap_or_default();
    let end = q.end_date.unwrap_or_default();
    let row = sqlx::query(
        "SELECT COALESCE(SUM(critical_issues), 0)::BIGINT AS critical,
                COALESCE(SUM(major_issues), 0)::BIGINT AS major,
                COALESCE(SUM(medium_issues), 0)::BIGINT AS medium,
                COALESCE(SUM(low_issues), 0)::BIGINT AS low
         FROM images WHERE deleted_at IS NULL AND ($1::BIGINT IS NULL OR cluster_id = $1)",
    )
    .bind(q.cluster_id)
    .fetch_one(&state.db)
    .await?;
    Ok(Json(json!({
        "startDate": start,
        "endDate": end,
        "currentTotals": {
            "critical": row.try_get::<i64, _>("critical")?,
            "major": row.try_get::<i64, _>("major")?,
            "medium": row.try_get::<i64, _>("medium")?,
            "low": row.try_get::<i64, _>("low")?,
        },
        "added": [],
        "fixed": [],
        "persisted": []
    })))
}

async fn security_audit_report(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<ReportQuery>,
) -> AppResult<impl IntoResponse> {
    let cid = q.cluster_id.unwrap_or(1);
    let cluster_name: String = sqlx::query_scalar("SELECT name FROM clusters WHERE id = $1")
        .bind(cid)
        .fetch_optional(&state.db)
        .await?
        .unwrap_or_else(|| format!("Cluster #{cid}"));

    let img_stats = sqlx::query(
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

    let falco_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::BIGINT FROM project_falco_logs WHERE cluster_id = $1")
            .bind(cid)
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
                "falcoEvents": falco_count
            })
            .to_string(),
        ));
    }

    let html = format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><title>Security Audit Report - {cluster_name}</title><style>@media print{{body{{font-size:11pt}} .no-print{{display:none}}}}body{{font-family:system-ui,sans-serif;max-width:960px;margin:2rem auto;padding:0 1rem;color:#0f172a}}table{{width:100%;border-collapse:collapse;margin:1rem 0}}th,td{{border:1px solid #cbd5e1;padding:0.5rem;text-align:left}}th{{background:#f1f5f9}}</style></head><body><h1>m9sweeper Security Audit Report</h1><p><strong>Cluster:</strong> {cluster_name} &middot; <strong>Generated:</strong> {generated_at}</p><h2>Image Vulnerability Summary</h2><table><thead><tr><th>Total Images</th><th>Critical</th><th>High / Major</th><th>Medium</th><th>Low</th></tr></thead><tbody><tr><td>{total_images}</td><td>{critical}</td><td>{major}</td><td>{medium}</td><td>{low}</td></tr></tbody></table><h2>Runtime Security (Falco)</h2><p>Recorded runtime anomalies: <strong>{falco_count}</strong></p></body></html>"#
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
}
