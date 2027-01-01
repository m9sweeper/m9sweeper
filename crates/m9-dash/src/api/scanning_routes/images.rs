//! Cluster container image inventory, CVE drill-down/CSV exports, bulk scanning,
//! and cross-cluster CycloneDX SBOM search & JSON download endpoints.

use crate::db::Row;
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::header,
    response::IntoResponse,
    routing::{get, post},
};
use m9_shared::{auth::Authority, sbom::version_is_less_than};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    api::csv::{csv_download_response, escape_csv_field},
    auth::AuthUser,
    error::{AppError, AppResult},
    state::AppState,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ImageCreateReq {
    url: String,
    name: String,
    tag: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SbomSearchQuery {
    package: String,
    lt_version: Option<String>,
    cluster_id: Option<i64>,
    #[serde(default)]
    running_only: bool,
}

#[derive(Deserialize)]
struct SbomDownloadQuery {
    download: Option<String>,
}

/// Lists tracked images in a cluster alongside their captured SBOM component count.
async fn list_cluster_images(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(cluster_id): Path<i64>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = crate::db::query(
        "SELECT i.id, i.url, i.name, i.tag, i.docker_image_id, i.running_in_cluster, i.scan_queued,
                i.critical_issues, i.major_issues, i.medium_issues, i.low_issues, i.negligible_issues, i.last_scanned,
                COALESCE(s.component_count, 0) AS sbom_component_count
         FROM images i
         LEFT JOIN image_sboms s ON s.image_id = i.id
         WHERE i.cluster_id = $1 AND i.deleted_at IS NULL ORDER BY i.id DESC LIMIT 200",
    )
    .bind(cluster_id)
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "url": r.try_get::<String, _>("url")?,
            "name": r.try_get::<String, _>("name")?,
            "tag": r.try_get::<String, _>("tag")?,
            "dockerImageId": r.try_get::<String, _>("docker_image_id")?,
            "runningInCluster": r.try_get::<bool, _>("running_in_cluster")?,
            "scanQueued": r.try_get::<bool, _>("scan_queued")?,
            "criticalIssues": r.try_get::<i32, _>("critical_issues")?,
            "majorIssues": r.try_get::<i32, _>("major_issues")?,
            "mediumIssues": r.try_get::<i32, _>("medium_issues")?,
            "lowIssues": r.try_get::<i32, _>("low_issues")?,
            "negligibleIssues": r.try_get::<i32, _>("negligible_issues")?,
            "lastScanned": r.try_get::<Option<chrono::DateTime<chrono::Utc>>, _>("last_scanned")?,
            "sbomComponentCount": r.try_get::<i32, _>("sbom_component_count")?,
        }));
    }
    Ok(Json(out))
}

/// Upserts an image into a cluster and enqueues a priority-5 scan job for `m9-trawler`.
async fn add_cluster_image(
    State(state): State<AppState>,
    user: AuthUser,
    Path(cluster_id): Path<i64>,
    Json(body): Json<ImageCreateReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let id: i64 = crate::db::query_scalar(
        "INSERT INTO images (cluster_id, url, name, tag, scan_queued)
         VALUES ($1, $2, $3, $4, TRUE)
         ON CONFLICT (cluster_id, LOWER(url), name, tag) WHERE deleted_at IS NULL
         DO UPDATE SET scan_queued = TRUE RETURNING id",
    )
    .bind(cluster_id)
    .bind(body.url.trim())
    .bind(body.name.trim())
    .bind(body.tag.trim())
    .fetch_one(&state.db)
    .await?;

    let _ = crate::db::query(
        "INSERT INTO scan_jobs (cluster_id, image_id, payload, priority) VALUES ($1, $2, $3, 5) ON CONFLICT DO NOTHING",
    )
    .bind(cluster_id)
    .bind(id)
    .bind(json!({ "imageRef": format!("{}/{}:{}", body.url.trim(), body.name.trim(), body.tag.trim()) }))
    .execute(&state.db)
    .await;

    Ok(Json(json!({ "id": id, "scanQueued": true })))
}

/// Soft-deletes an image from a cluster.
async fn delete_cluster_image(
    State(state): State<AppState>,
    user: AuthUser,
    Path((cluster_id, image_id)): Path<(i64, i64)>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    crate::db::query("UPDATE images SET deleted_at = NOW() WHERE id = $1 AND cluster_id = $2")
        .bind(image_id)
        .bind(cluster_id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "deleted": true })))
}

/// Enqueues a high-priority (8) rescan job for an existing image.
async fn trigger_image_rescan(
    State(state): State<AppState>,
    user: AuthUser,
    Path((cluster_id, image_id)): Path<(i64, i64)>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let row = crate::db::query(
        "SELECT url, name, tag FROM images WHERE id = $1 AND cluster_id = $2 AND deleted_at IS NULL",
    )
    .bind(image_id)
    .bind(cluster_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("image not found".into()))?;
    let full_ref = format!(
        "{}/{}:{}",
        row.try_get::<String, _>("url")?,
        row.try_get::<String, _>("name")?,
        row.try_get::<String, _>("tag")?
    );
    crate::db::query("UPDATE images SET scan_queued = TRUE WHERE id = $1")
        .bind(image_id)
        .execute(&state.db)
        .await?;
    let _ = crate::db::query(
        "INSERT INTO scan_jobs (cluster_id, image_id, payload, priority) VALUES ($1, $2, $3, 8) ON CONFLICT DO NOTHING",
    )
    .bind(cluster_id)
    .bind(image_id)
    .bind(json!({ "imageRef": full_ref }))
    .execute(&state.db)
    .await;
    Ok(Json(json!({ "queued": true, "imageId": image_id })))
}

/// Enqueues Trivy scans for up to 500 active images in a cluster ("Scan All").
async fn scan_all_cluster_images(
    State(state): State<AppState>,
    user: AuthUser,
    Path(cluster_id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let rows = crate::db::query(
        "SELECT id, url, name, tag FROM images WHERE cluster_id = $1 AND deleted_at IS NULL LIMIT 500",
    )
    .bind(cluster_id)
    .fetch_all(&state.db)
    .await?;

    let mut queued = 0usize;
    for r in rows {
        let img_id: i64 = r.try_get("id")?;
        let full_ref = format!(
            "{}/{}:{}",
            r.try_get::<String, _>("url")?,
            r.try_get::<String, _>("name")?,
            r.try_get::<String, _>("tag")?
        );
        let _ = crate::db::query("UPDATE images SET scan_queued = TRUE WHERE id = $1")
            .bind(img_id)
            .execute(&state.db)
            .await;
        let _ = crate::db::query(
            "INSERT INTO scan_jobs (cluster_id, image_id, payload, priority) VALUES ($1, $2, $3, 5) ON CONFLICT DO NOTHING",
        )
        .bind(cluster_id)
        .bind(img_id)
        .bind(json!({ "imageRef": full_ref }))
        .execute(&state.db)
        .await;
        queued += 1;
    }
    Ok(Json(json!({ "clusterId": cluster_id, "queued": queued })))
}

/// Returns image metadata, SBOM presence, and the 20 most recent scan history rows.
async fn get_image_scan_detail(
    State(state): State<AppState>,
    _user: AuthUser,
    Path((cluster_id, image_id)): Path<(i64, i64)>,
) -> AppResult<Json<Value>> {
    let r = crate::db::query(
        "SELECT i.id, i.url, i.name, i.tag, i.docker_image_id, i.running_in_cluster, i.scan_queued,
                i.critical_issues, i.major_issues, i.medium_issues, i.low_issues, i.negligible_issues, i.summary, i.last_scanned,
                COALESCE(s.component_count, 0) AS sbom_component_count,
                COALESCE(s.spec_version, '') AS sbom_spec_version
         FROM images i
         LEFT JOIN image_sboms s ON s.image_id = i.id
         WHERE i.id = $1 AND i.cluster_id = $2 AND i.deleted_at IS NULL",
    )
    .bind(image_id)
    .bind(cluster_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("image not found".into()))?;

    let scans = crate::db::query(
        "SELECT sr.id, sr.scanner_id, COALESCE(sc.name, 'TRIVY') AS scanner_name, sr.policy_id, sr.policy_status,
                sr.critical_issues, sr.major_issues, sr.medium_issues, sr.low_issues, sr.negligible_issues, sr.finished_at
         FROM image_scan_results sr
         LEFT JOIN scanners sc ON sc.id = sr.scanner_id
         WHERE sr.image_id = $1 ORDER BY sr.finished_at DESC LIMIT 20",
    )
    .bind(image_id)
    .fetch_all(&state.db)
    .await?;

    let mut results = Vec::with_capacity(scans.len());
    for s in scans {
        results.push(json!({
            "id": s.try_get::<i64, _>("id")?,
            "scannerId": s.try_get::<Option<i64>, _>("scanner_id")?,
            "scannerName": s.try_get::<String, _>("scanner_name")?,
            "policyId": s.try_get::<Option<i64>, _>("policy_id")?,
            "policyStatus": s.try_get::<bool, _>("policy_status")?,
            "criticalIssues": s.try_get::<i32, _>("critical_issues")?,
            "majorIssues": s.try_get::<i32, _>("major_issues")?,
            "mediumIssues": s.try_get::<i32, _>("medium_issues")?,
            "lowIssues": s.try_get::<i32, _>("low_issues")?,
            "negligibleIssues": s.try_get::<i32, _>("negligible_issues")?,
            "finishedAt": s.try_get::<chrono::DateTime<chrono::Utc>, _>("finished_at")?,
        }));
    }

    Ok(Json(json!({
        "id": r.try_get::<i64, _>("id")?,
        "url": r.try_get::<String, _>("url")?,
        "name": r.try_get::<String, _>("name")?,
        "tag": r.try_get::<String, _>("tag")?,
        "dockerImageId": r.try_get::<String, _>("docker_image_id")?,
        "runningInCluster": r.try_get::<bool, _>("running_in_cluster")?,
        "scanQueued": r.try_get::<bool, _>("scan_queued")?,
        "criticalIssues": r.try_get::<i32, _>("critical_issues")?,
        "majorIssues": r.try_get::<i32, _>("major_issues")?,
        "mediumIssues": r.try_get::<i32, _>("medium_issues")?,
        "lowIssues": r.try_get::<i32, _>("low_issues")?,
        "negligibleIssues": r.try_get::<i32, _>("negligible_issues")?,
        "summary": r.try_get::<String, _>("summary")?,
        "lastScanned": r.try_get::<Option<chrono::DateTime<chrono::Utc>>, _>("last_scanned")?,
        "sbomComponentCount": r.try_get::<i32, _>("sbom_component_count")?,
        "sbomSpecVersion": r.try_get::<String, _>("sbom_spec_version")?,
        "scanResults": results
    })))
}

/// Fetches SBOM component rows using either an exact lowercase index match (`idx_sbom_components_name_ver`)
/// or a case-insensitive substring fallback.
async fn fetch_sbom_component_rows(
    db: &crate::db::PgPool,
    name_filter: &str,
    exact: bool,
    cluster_id: Option<i64>,
    running_only: bool,
) -> AppResult<Vec<crate::db::postgres::PgRow>> {
    let sql: &'static str = if exact {
        "SELECT c.name AS pkg_name, c.version, c.purl, c.component_type, c.license,
                s.spec_version,
                i.id AS image_id, i.cluster_id, i.url, i.name AS image_name, i.tag, i.running_in_cluster,
                cl.name AS cluster_name,
                COALESCE(ARRAY_AGG(DISTINCT kp.namespace || '/' || kp.name) FILTER (WHERE kp.id IS NOT NULL), ARRAY[]::TEXT[]) AS pods
         FROM image_sbom_components c
         JOIN image_sboms s ON s.id = c.sbom_id
         JOIN images i ON i.id = c.image_id AND i.deleted_at IS NULL
         JOIN clusters cl ON cl.id = i.cluster_id AND cl.deleted_at IS NULL
         LEFT JOIN pod_images pi ON pi.image_id = i.id
         LEFT JOIN kubernetes_pods kp ON kp.id = pi.pod_id
         WHERE LOWER(c.name) = LOWER($1)
           AND ($2::BIGINT IS NULL OR i.cluster_id = $2)
           AND (NOT $3 OR i.running_in_cluster = TRUE)
         GROUP BY c.id, s.spec_version, i.id, cl.name
         ORDER BY i.running_in_cluster DESC, cl.name, i.name, c.version
         LIMIT 500"
    } else {
        "SELECT c.name AS pkg_name, c.version, c.purl, c.component_type, c.license,
                s.spec_version,
                i.id AS image_id, i.cluster_id, i.url, i.name AS image_name, i.tag, i.running_in_cluster,
                cl.name AS cluster_name,
                COALESCE(ARRAY_AGG(DISTINCT kp.namespace || '/' || kp.name) FILTER (WHERE kp.id IS NOT NULL), ARRAY[]::TEXT[]) AS pods
         FROM image_sbom_components c
         JOIN image_sboms s ON s.id = c.sbom_id
         JOIN images i ON i.id = c.image_id AND i.deleted_at IS NULL
         JOIN clusters cl ON cl.id = i.cluster_id AND cl.deleted_at IS NULL
         LEFT JOIN pod_images pi ON pi.image_id = i.id
         LEFT JOIN kubernetes_pods kp ON kp.id = pi.pod_id
         WHERE LOWER(c.name) LIKE $1
           AND ($2::BIGINT IS NULL OR i.cluster_id = $2)
           AND (NOT $3 OR i.running_in_cluster = TRUE)
         GROUP BY c.id, s.spec_version, i.id, cl.name
         ORDER BY i.running_in_cluster DESC, cl.name, i.name, c.version
         LIMIT 500"
    };
    let rows = crate::db::query(sql)
        .bind(name_filter)
        .bind(cluster_id)
        .bind(running_only)
        .fetch_all(db)
        .await?;
    Ok(rows)
}

/// Cross-cluster CycloneDX SBOM package search ("Where is package X running?").
///
/// Queries `idx_sbom_components_name_ver` first via exact lowercase match, falling back
/// to substring search if no exact package name matched, then applies version filtering
/// (`installed < ltVersion`) via [`m9_shared::sbom::version_is_less_than`].
async fn search_sbom_packages(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<SbomSearchQuery>,
) -> AppResult<Json<Value>> {
    user.require_human()?;
    let pkg = q.package.trim();
    if pkg.is_empty() {
        return Err(AppError::BadRequest(
            "package query parameter is required".into(),
        ));
    }

    let mut rows =
        fetch_sbom_component_rows(&state.db, pkg, true, q.cluster_id, q.running_only).await?;
    if rows.is_empty() {
        let like_pattern = format!("%{}%", pkg.to_lowercase());
        rows = fetch_sbom_component_rows(
            &state.db,
            &like_pattern,
            false,
            q.cluster_id,
            q.running_only,
        )
        .await?;
    }

    let lt_ver = q
        .lt_version
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut matches = Vec::with_capacity(rows.len());
    for r in rows {
        let installed: String = r.try_get("version")?;
        if let Some(threshold) = lt_ver
            && !version_is_less_than(&installed, threshold)
        {
            continue;
        }
        let url: String = r.try_get("url")?;
        let img_name: String = r.try_get("image_name")?;
        let tag: String = r.try_get("tag")?;
        matches.push(json!({
            "clusterId": r.try_get::<i64, _>("cluster_id")?,
            "clusterName": r.try_get::<String, _>("cluster_name")?,
            "imageId": r.try_get::<i64, _>("image_id")?,
            "imageRef": format!("{url}/{img_name}:{tag}"),
            "runningInCluster": r.try_get::<bool, _>("running_in_cluster")?,
            "packageName": r.try_get::<String, _>("pkg_name")?,
            "installedVersion": installed,
            "purl": r.try_get::<String, _>("purl")?,
            "componentType": r.try_get::<String, _>("component_type")?,
            "license": r.try_get::<String, _>("license")?,
            "specVersion": r.try_get::<String, _>("spec_version")?,
            "pods": r.try_get::<Vec<String>, _>("pods")?,
        }));
    }

    Ok(Json(json!({
        "query": {
            "package": pkg,
            "ltVersion": lt_ver,
            "clusterId": q.cluster_id,
            "runningOnly": q.running_only,
        },
        "totalMatches": matches.len(),
        "matches": matches,
    })))
}

/// Returns or downloads (`?download=1`) the stored CycloneDX SBOM JSON for a specific image.
async fn get_image_sbom(
    State(state): State<AppState>,
    user: AuthUser,
    Path((cluster_id, image_id)): Path<(i64, i64)>,
    Query(q): Query<SbomDownloadQuery>,
) -> AppResult<impl IntoResponse> {
    user.require_human()?;
    let row = crate::db::query(
        "SELECT s.format, s.spec_version, s.component_count, s.raw_sbom, s.updated_at,
                i.url, i.name, i.tag
         FROM image_sboms s
         JOIN images i ON i.id = s.image_id
         WHERE s.image_id = $1 AND i.cluster_id = $2 AND i.deleted_at IS NULL",
    )
    .bind(image_id)
    .bind(cluster_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("SBOM not yet captured for this image".into()))?;

    let raw_sbom: Value = row.try_get("raw_sbom")?;
    let is_download = matches!(q.download.as_deref(), Some("1" | "true"));
    if is_download {
        let body = serde_json::to_string_pretty(&raw_sbom)
            .map_err(|e| AppError::Internal(format!("SBOM serialize error: {e}")))?;
        let filename = format!("attachment; filename=\"sbom-image-{image_id}.cdx.json\"");
        return Ok((
            [
                (
                    header::CONTENT_TYPE,
                    "application/vnd.cyclonedx+json".to_string(),
                ),
                (header::CONTENT_DISPOSITION, filename),
            ],
            body,
        )
            .into_response());
    }

    let image_ref = format!(
        "{}/{}:{}",
        row.try_get::<String, _>("url")?,
        row.try_get::<String, _>("name")?,
        row.try_get::<String, _>("tag")?,
    );
    Ok(Json(json!({
        "imageId": image_id,
        "clusterId": cluster_id,
        "imageRef": image_ref,
        "format": row.try_get::<String, _>("format")?,
        "specVersion": row.try_get::<String, _>("spec_version")?,
        "componentCount": row.try_get::<i32, _>("component_count")?,
        "updatedAt": row.try_get::<chrono::DateTime<chrono::Utc>, _>("updated_at")?,
        "bom": raw_sbom,
    }))
    .into_response())
}

/// Lists up to 1,000 individual CVE rows for a single `image_scan_results` record.
async fn list_scan_issues(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(image_results_id): Path<i64>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = crate::db::query(
        "SELECT id, type, severity, is_compliant, is_fixable, package_name, installed_version, fixed_version, description, extra_data
         FROM image_scan_results_issues WHERE image_results_id = $1 ORDER BY id LIMIT 1000",
    )
    .bind(image_results_id)
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "cve": r.try_get::<String, _>("type")?,
            "severity": r.try_get::<String, _>("severity")?,
            "isCompliant": r.try_get::<bool, _>("is_compliant")?,
            "isFixable": r.try_get::<bool, _>("is_fixable")?,
            "packageName": r.try_get::<String, _>("package_name")?,
            "installedVersion": r.try_get::<String, _>("installed_version")?,
            "fixedVersion": r.try_get::<String, _>("fixed_version")?,
            "description": r.try_get::<String, _>("description")?,
            "extraData": r.try_get::<Value, _>("extra_data")?,
        }));
    }
    Ok(Json(out))
}

/// Exports persisted CVEs for a scan result as formula-injection-safe CSV.
async fn download_scan_issues_csv(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(image_results_id): Path<i64>,
) -> AppResult<impl IntoResponse> {
    let rows = crate::db::query(
        "SELECT type, severity, is_compliant, is_fixable, package_name, installed_version, fixed_version
         FROM image_scan_results_issues WHERE image_results_id = $1 ORDER BY id LIMIT 10000",
    )
    .bind(image_results_id)
    .fetch_all(&state.db)
    .await?;
    let mut csv =
        String::from("cve,severity,compliant,fixable,package,installed_version,fixed_version\n");
    for r in rows {
        csv.push_str(&format!(
            "{},{},{},{},{},{},{}\n",
            escape_csv_field(&r.try_get::<String, _>("type")?),
            escape_csv_field(&r.try_get::<String, _>("severity")?),
            r.try_get::<bool, _>("is_compliant")?,
            r.try_get::<bool, _>("is_fixable")?,
            escape_csv_field(&r.try_get::<String, _>("package_name")?),
            escape_csv_field(&r.try_get::<String, _>("installed_version")?),
            escape_csv_field(&r.try_get::<String, _>("fixed_version")?),
        ));
    }
    Ok(csv_download_response("scan-issues.csv", csv))
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/clusters/{clusterId}/images",
            get(list_cluster_images).post(add_cluster_image),
        )
        .route(
            "/api/clusters/{clusterId}/images/scan-all",
            post(scan_all_cluster_images),
        )
        .route(
            "/api/clusters/{clusterId}/images/{imageId}",
            get(get_image_scan_detail).delete(delete_cluster_image),
        )
        .route(
            "/api/clusters/{clusterId}/images/{imageId}/rescan",
            post(trigger_image_rescan),
        )
        .route(
            "/api/clusters/{clusterId}/images/{imageId}/sbom",
            get(get_image_sbom),
        )
        .route("/api/sbom/search", get(search_sbom_packages))
        .route(
            "/api/images/scan/issues/{imageResultsId}",
            get(list_scan_issues),
        )
        .route(
            "/api/images/scan/issues/{imageResultsId}/download",
            get(download_scan_issues_csv),
        )
}
