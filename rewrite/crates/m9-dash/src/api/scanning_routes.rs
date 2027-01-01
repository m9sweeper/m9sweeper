use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{StatusCode, header},
    response::IntoResponse,
    routing::{delete, get, post},
};
use m9_shared::{
    auth::Authority,
    sbom::{SbomComponent, version_is_less_than},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::Row;
use uuid::Uuid;

use crate::{
    auth::{AuthUser, record_audit},
    error::{AppError, AppResult},
    state::AppState,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaimJobReq {
    worker_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ScanIssuePayload {
    cve_id: String,
    severity: String,
    #[serde(default)]
    is_fixable: bool,
    #[serde(default)]
    package_name: String,
    #[serde(default)]
    installed_version: String,
    #[serde(default)]
    fixed_version: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    extra_data: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SbomPayload {
    #[serde(default = "default_cyclonedx")]
    format: String,
    #[serde(default = "default_spec_version")]
    spec_version: String,
    #[serde(default)]
    components: Vec<SbomComponent>,
    #[serde(default)]
    raw_sbom: Value,
}

fn default_cyclonedx() -> String {
    "cyclonedx".into()
}
fn default_spec_version() -> String {
    "1.5".into()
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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompleteJobReq {
    worker_id: String,
    image_digest: Option<String>,
    critical_issues: i32,
    major_issues: i32,
    medium_issues: i32,
    low_issues: i32,
    negligible_issues: i32,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    issues: Vec<ScanIssuePayload>,
    #[serde(default)]
    sbom: Option<SbomPayload>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FailJobReq {
    worker_id: String,
    error: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ImageCreateReq {
    url: String,
    name: String,
    tag: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PolicyCreateReq {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    enforcement: bool,
    #[serde(default = "default_grace")]
    new_scan_grace_period: i32,
    #[serde(default = "default_rescan")]
    rescan_grace_period: i32,
    #[serde(default)]
    temp_exception_enabled: bool,
    #[serde(default = "default_temp_days")]
    temp_exception_days: i32,
    #[serde(default)]
    scanners: Vec<ScannerInput>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ScannerInput {
    name: String,
    #[serde(default = "default_trivy")]
    scanner_type: String,
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default = "default_true")]
    required: bool,
    #[serde(default)]
    vulnerability_settings: Value,
}

fn default_trivy() -> String {
    "TRIVY".into()
}
const fn default_true() -> bool {
    true
}
const fn default_grace() -> i32 {
    0
}
const fn default_rescan() -> i32 {
    7
}
const fn default_temp_days() -> i32 {
    14
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExceptionCreateReq {
    title: String,
    #[serde(default)]
    reason: String,
    #[serde(default = "default_policy_type")]
    exception_type: String,
    #[serde(default = "default_active")]
    status: String,
    #[serde(default)]
    issue_identifier: String,
    #[serde(default)]
    image_match: String,
    alt_severity: Option<String>,
    start_date: chrono::NaiveDate,
    end_date: Option<chrono::NaiveDate>,
}

fn default_policy_type() -> String {
    "policy".into()
}
fn default_active() -> String {
    "active".into()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommentReq {
    exception_id: i64,
    content: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TagCreateReq {
    name: String,
    cluster_id: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RegistryCreateReq {
    name: String,
    hostname: String,
    #[serde(default)]
    login_required: bool,
    username: Option<String>,
    password: Option<String>,
    #[serde(default = "default_none")]
    auth_type: String,
    #[serde(default)]
    aliases: Vec<String>,
}

fn default_none() -> String {
    "NONE".into()
}

/// Atomic PostgreSQL `FOR UPDATE SKIP LOCKED` job claim for `m9-trawler`.
async fn claim_scan_job(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<ClaimJobReq>,
) -> AppResult<impl IntoResponse> {
    user.require_any(&[Authority::Trawler, Authority::SuperAdmin])?;
    let row = sqlx::query(
        "WITH next_job AS (
            SELECT id FROM scan_jobs
            WHERE (status IN ('queued', 'failed') AND next_run_at <= NOW())
               OR (status = 'running' AND locked_until < NOW())
            ORDER BY priority DESC, created_at ASC
            FOR UPDATE SKIP LOCKED
            LIMIT 1
        )
        UPDATE scan_jobs j
        SET status = 'running',
            attempts = j.attempts + 1,
            worker_id = $1,
            locked_until = NOW() + INTERVAL '5 minutes',
            updated_at = NOW()
        FROM next_job
        WHERE j.id = next_job.id
        RETURNING j.id, j.cluster_id, j.image_id, j.payload",
    )
    .bind(&body.worker_id)
    .fetch_optional(&state.db)
    .await?;

    let Some(r) = row else {
        return Ok(StatusCode::NO_CONTENT.into_response());
    };
    let job = json!({
        "id": r.try_get::<Uuid, _>("id")?,
        "clusterId": r.try_get::<i64, _>("cluster_id")?,
        "imageId": r.try_get::<i64, _>("image_id")?,
        "payload": r.try_get::<Value, _>("payload")?,
    });
    Ok((StatusCode::OK, Json(json!({ "job": job }))).into_response())
}

async fn heartbeat_scan_job(
    State(state): State<AppState>,
    user: AuthUser,
    Path(job_id): Path<Uuid>,
    Json(body): Json<ClaimJobReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::Trawler, Authority::SuperAdmin])?;
    let res = sqlx::query(
        "UPDATE scan_jobs SET locked_until = NOW() + INTERVAL '5 minutes', updated_at = NOW()
         WHERE id = $1 AND worker_id = $2 AND status = 'running'",
    )
    .bind(job_id)
    .bind(&body.worker_id)
    .execute(&state.db)
    .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::Conflict("job lease lost".into()));
    }
    Ok(Json(json!({ "extended": true })))
}

async fn complete_scan_job(
    State(state): State<AppState>,
    user: AuthUser,
    Path(job_id): Path<Uuid>,
    Json(body): Json<CompleteJobReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::Trawler, Authority::SuperAdmin])?;
    let mut tx = state.db.begin().await?;
    let row = sqlx::query(
        "UPDATE scan_jobs SET status = 'completed', updated_at = NOW()
         WHERE id = $1 AND worker_id = $2 AND status = 'running'
         RETURNING image_id",
    )
    .bind(job_id)
    .bind(&body.worker_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::Conflict("job lease lost or already completed".into()))?;

    let image_id: i64 = row.try_get("image_id")?;
    sqlx::query(
        "UPDATE images
         SET docker_image_id = COALESCE($1, docker_image_id),
             critical_issues = $2, major_issues = $3, medium_issues = $4,
             low_issues = $5, negligible_issues = $6,
             summary = $7, last_scanned = NOW(), scan_queued = FALSE, updated_at = NOW()
         WHERE id = $8",
    )
    .bind(&body.image_digest)
    .bind(body.critical_issues)
    .bind(body.major_issues)
    .bind(body.medium_issues)
    .bind(body.low_issues)
    .bind(body.negligible_issues)
    .bind(&body.summary)
    .bind(image_id)
    .execute(&mut *tx)
    .await?;

    let scan_result_id: i64 = sqlx::query_scalar(
        "INSERT INTO image_scan_results
            (image_id, summary, policy_status, critical_issues, major_issues, medium_issues, low_issues, negligible_issues, started_at, finished_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, NOW(), NOW())
         RETURNING id",
    )
    .bind(image_id)
    .bind(&body.summary)
    .bind(body.critical_issues == 0)
    .bind(body.critical_issues)
    .bind(body.major_issues)
    .bind(body.medium_issues)
    .bind(body.low_issues)
    .bind(body.negligible_issues)
    .fetch_one(&mut *tx)
    .await?;

    for iss in &body.issues {
        sqlx::query(
            "INSERT INTO image_scan_results_issues
                (image_results_id, type, severity, is_compliant, is_fixable, package_name, installed_version, fixed_version, description, extra_data)
             VALUES ($1, $2, $3, FALSE, $4, $5, $6, $7, $8, $9)",
        )
        .bind(scan_result_id)
        .bind(&iss.cve_id)
        .bind(&iss.severity)
        .bind(iss.is_fixable)
        .bind(&iss.package_name)
        .bind(&iss.installed_version)
        .bind(&iss.fixed_version)
        .bind(&iss.description)
        .bind(&iss.extra_data)
        .execute(&mut *tx)
        .await?;
    }

    let mut sbom_components_stored: usize = 0;
    if let Some(ref sbom) = body.sbom {
        let comp_count = i32::try_from(sbom.components.len().min(5000)).unwrap_or(0);
        let sbom_id: i64 = sqlx::query_scalar(
            "INSERT INTO image_sboms (image_id, format, spec_version, component_count, raw_sbom, updated_at)
             VALUES ($1, $2, $3, $4, $5, NOW())
             ON CONFLICT (image_id) DO UPDATE
             SET format = EXCLUDED.format,
                 spec_version = EXCLUDED.spec_version,
                 component_count = EXCLUDED.component_count,
                 raw_sbom = EXCLUDED.raw_sbom,
                 updated_at = NOW()
             RETURNING id",
        )
        .bind(image_id)
        .bind(&sbom.format)
        .bind(&sbom.spec_version)
        .bind(comp_count)
        .bind(&sbom.raw_sbom)
        .fetch_one(&mut *tx)
        .await?;

        sqlx::query("DELETE FROM image_sbom_components WHERE image_id = $1")
            .bind(image_id)
            .execute(&mut *tx)
            .await?;

        for comp in sbom.components.iter().take(5000) {
            sqlx::query(
                "INSERT INTO image_sbom_components (image_id, sbom_id, name, version, purl, component_type, license)
                 VALUES ($1, $2, $3, $4, $5, $6, $7)",
            )
            .bind(image_id)
            .bind(sbom_id)
            .bind(&comp.name)
            .bind(&comp.version)
            .bind(&comp.purl)
            .bind(&comp.component_type)
            .bind(&comp.license)
            .execute(&mut *tx)
            .await?;
            sbom_components_stored += 1;
        }
    }

    tx.commit().await?;
    Ok(Json(json!({
        "completed": true,
        "imageId": image_id,
        "scanResultId": scan_result_id,
        "issuesStored": body.issues.len(),
        "sbomComponentsStored": sbom_components_stored
    })))
}

async fn fail_scan_job(
    State(state): State<AppState>,
    user: AuthUser,
    Path(job_id): Path<Uuid>,
    Json(body): Json<FailJobReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::Trawler, Authority::SuperAdmin])?;
    sqlx::query(
        "UPDATE scan_jobs
         SET status = CASE WHEN attempts >= max_attempts THEN 'dead_letter' ELSE 'failed' END,
             next_run_at = NOW() + INTERVAL '2 minutes',
             last_error = $1,
             updated_at = NOW()
         WHERE id = $2 AND worker_id = $3",
    )
    .bind(&body.error)
    .bind(job_id)
    .bind(&body.worker_id)
    .execute(&state.db)
    .await?;
    Ok(Json(json!({ "recorded": true })))
}

async fn list_cluster_images(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(cluster_id): Path<i64>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = sqlx::query(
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

async fn add_cluster_image(
    State(state): State<AppState>,
    user: AuthUser,
    Path(cluster_id): Path<i64>,
    Json(body): Json<ImageCreateReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let id: i64 = sqlx::query_scalar(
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

    let _ = sqlx::query(
        "INSERT INTO scan_jobs (cluster_id, image_id, payload, priority) VALUES ($1, $2, $3, 5) ON CONFLICT DO NOTHING",
    )
    .bind(cluster_id)
    .bind(id)
    .bind(json!({ "imageRef": format!("{}/{}:{}", body.url.trim(), body.name.trim(), body.tag.trim()) }))
    .execute(&state.db)
    .await;

    Ok(Json(json!({ "id": id, "scanQueued": true })))
}

async fn delete_cluster_image(
    State(state): State<AppState>,
    user: AuthUser,
    Path((cluster_id, image_id)): Path<(i64, i64)>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    sqlx::query("UPDATE images SET deleted_at = NOW() WHERE id = $1 AND cluster_id = $2")
        .bind(image_id)
        .bind(cluster_id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "deleted": true })))
}

async fn trigger_image_rescan(
    State(state): State<AppState>,
    user: AuthUser,
    Path((cluster_id, image_id)): Path<(i64, i64)>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let row = sqlx::query("SELECT url, name, tag FROM images WHERE id = $1 AND cluster_id = $2 AND deleted_at IS NULL")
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
    sqlx::query("UPDATE images SET scan_queued = TRUE WHERE id = $1")
        .bind(image_id)
        .execute(&state.db)
        .await?;
    let _ = sqlx::query(
        "INSERT INTO scan_jobs (cluster_id, image_id, payload, priority) VALUES ($1, $2, $3, 8) ON CONFLICT DO NOTHING",
    )
    .bind(cluster_id)
    .bind(image_id)
    .bind(json!({ "imageRef": full_ref }))
    .execute(&state.db)
    .await;
    Ok(Json(json!({ "queued": true, "imageId": image_id })))
}

async fn get_image_scan_detail(
    State(state): State<AppState>,
    _user: AuthUser,
    Path((cluster_id, image_id)): Path<(i64, i64)>,
) -> AppResult<Json<Value>> {
    let r = sqlx::query(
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

    let scans = sqlx::query(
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

/// Cross-cluster CycloneDX SBOM package search ("Where is package X running?").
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

    // Primary query hits idx_sbom_components_name_ver on LOWER(name)
    let mut rows = sqlx::query(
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
         LIMIT 500",
    )
    .bind(pkg)
    .bind(q.cluster_id)
    .bind(q.running_only)
    .fetch_all(&state.db)
    .await?;

    // Fallback partial match if exact name returned no rows (e.g. searching "ssl" -> "openssl" / "libssl3")
    if rows.is_empty() {
        let like_pattern = format!("%{}%", pkg.to_lowercase());
        rows = sqlx::query(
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
             LIMIT 500",
        )
        .bind(&like_pattern)
        .bind(q.cluster_id)
        .bind(q.running_only)
        .fetch_all(&state.db)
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

/// Returns or downloads the stored CycloneDX SBOM JSON for a specific container image.
async fn get_image_sbom(
    State(state): State<AppState>,
    user: AuthUser,
    Path((cluster_id, image_id)): Path<(i64, i64)>,
    Query(q): Query<SbomDownloadQuery>,
) -> AppResult<impl IntoResponse> {
    user.require_human()?;
    let row = sqlx::query(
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

async fn list_scan_issues(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(image_results_id): Path<i64>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = sqlx::query(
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

async fn download_scan_issues_csv(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(image_results_id): Path<i64>,
) -> AppResult<impl IntoResponse> {
    let rows = sqlx::query(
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
            r.try_get::<String, _>("type")?,
            r.try_get::<String, _>("severity")?,
            r.try_get::<bool, _>("is_compliant")?,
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
                "attachment; filename=\"scan-issues.csv\"",
            ),
        ],
        csv,
    ))
}

async fn list_policies(
    State(state): State<AppState>,
    _user: AuthUser,
) -> AppResult<Json<Vec<Value>>> {
    let rows = sqlx::query(
        "SELECT id, name, description, enabled, enforcement, new_scan_grace_period,
                rescan_grace_period, temp_exception_enabled, temp_exception_days
         FROM policies WHERE deleted_at IS NULL ORDER BY id",
    )
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "name": r.try_get::<String, _>("name")?,
            "description": r.try_get::<String, _>("description")?,
            "enabled": r.try_get::<bool, _>("enabled")?,
            "enforcement": r.try_get::<bool, _>("enforcement")?,
            "newScanGracePeriod": r.try_get::<i32, _>("new_scan_grace_period")?,
            "rescanGracePeriod": r.try_get::<i32, _>("rescan_grace_period")?,
            "tempExceptionEnabled": r.try_get::<bool, _>("temp_exception_enabled")?,
            "tempExceptionDays": r.try_get::<i32, _>("temp_exception_days")?,
        }));
    }
    Ok(Json(out))
}

async fn create_policy(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<PolicyCreateReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let mut tx = state.db.begin().await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO policies (name, description, enabled, enforcement, new_scan_grace_period,
                               rescan_grace_period, temp_exception_enabled, temp_exception_days)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING id",
    )
    .bind(body.name.trim())
    .bind(&body.description)
    .bind(body.enabled)
    .bind(body.enforcement)
    .bind(body.new_scan_grace_period)
    .bind(body.rescan_grace_period)
    .bind(body.temp_exception_enabled)
    .bind(body.temp_exception_days)
    .fetch_one(&mut *tx)
    .await?;

    for s in &body.scanners {
        sqlx::query(
            "INSERT INTO scanners (policy_id, name, type, enabled, required, vulnerability_settings)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(id)
        .bind(s.name.trim())
        .bind(&s.scanner_type)
        .bind(s.enabled)
        .bind(s.required)
        .bind(&s.vulnerability_settings)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;

    record_audit(
        &state.db,
        "policies",
        Some(id),
        "create",
        Some(user.id),
        json!({ "name": body.name }),
    )
    .await;
    Ok(Json(json!({ "id": id })))
}

async fn update_policy(
    State(state): State<AppState>,
    user: AuthUser,
    Path(policy_id): Path<i64>,
    Json(body): Json<PolicyCreateReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    sqlx::query(
        "UPDATE policies
         SET name = $1, description = $2, enabled = $3, enforcement = $4,
             new_scan_grace_period = $5, rescan_grace_period = $6,
             temp_exception_enabled = $7, temp_exception_days = $8, updated_at = NOW()
         WHERE id = $9 AND deleted_at IS NULL",
    )
    .bind(body.name.trim())
    .bind(&body.description)
    .bind(body.enabled)
    .bind(body.enforcement)
    .bind(body.new_scan_grace_period)
    .bind(body.rescan_grace_period)
    .bind(body.temp_exception_enabled)
    .bind(body.temp_exception_days)
    .bind(policy_id)
    .execute(&state.db)
    .await?;
    record_audit(
        &state.db,
        "policies",
        Some(policy_id),
        "update",
        Some(user.id),
        json!({ "name": body.name }),
    )
    .await;
    Ok(Json(json!({ "id": policy_id, "updated": true })))
}

async fn delete_policy(
    State(state): State<AppState>,
    user: AuthUser,
    Path(policy_id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    sqlx::query("UPDATE policies SET deleted_at = NOW() WHERE id = $1")
        .bind(policy_id)
        .execute(&state.db)
        .await?;
    record_audit(
        &state.db,
        "policies",
        Some(policy_id),
        "delete",
        Some(user.id),
        json!({}),
    )
    .await;
    Ok(Json(json!({ "deleted": true })))
}

async fn list_exceptions(
    State(state): State<AppState>,
    _user: AuthUser,
) -> AppResult<Json<Vec<Value>>> {
    let rows = sqlx::query(
        "SELECT id, title, reason, exception_type, status, issue_identifier, image_match, alt_severity,
                is_temp_exception, start_date, end_date
         FROM exceptions WHERE deleted_at IS NULL ORDER BY id DESC LIMIT 200",
    )
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "title": r.try_get::<String, _>("title")?,
            "reason": r.try_get::<String, _>("reason")?,
            "type": r.try_get::<String, _>("exception_type")?,
            "status": r.try_get::<String, _>("status")?,
            "issueIdentifier": r.try_get::<String, _>("issue_identifier")?,
            "imageMatch": r.try_get::<String, _>("image_match")?,
            "altSeverity": r.try_get::<Option<String>, _>("alt_severity")?,
            "isTempException": r.try_get::<bool, _>("is_temp_exception")?,
            "startDate": r.try_get::<chrono::NaiveDate, _>("start_date")?,
            "endDate": r.try_get::<Option<chrono::NaiveDate>, _>("end_date")?,
        }));
    }
    Ok(Json(out))
}

async fn create_exception(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<ExceptionCreateReq>,
) -> AppResult<Json<Value>> {
    user.require_human()?;
    let effective_status = if user.is_admin_or_above() {
        body.status
    } else {
        "review".to_string()
    };
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO exceptions (title, reason, exception_type, status, issue_identifier, image_match, alt_severity, start_date, end_date)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING id",
    )
    .bind(body.title.trim())
    .bind(&body.reason)
    .bind(&body.exception_type)
    .bind(&effective_status)
    .bind(&body.issue_identifier)
    .bind(&body.image_match)
    .bind(&body.alt_severity)
    .bind(body.start_date)
    .bind(body.end_date)
    .fetch_one(&state.db)
    .await?;
    record_audit(
        &state.db,
        "exceptions",
        Some(id),
        "create",
        Some(user.id),
        json!({ "title": body.title, "status": effective_status }),
    )
    .await;
    Ok(Json(json!({ "id": id, "status": effective_status })))
}

async fn update_exception(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
    Json(body): Json<ExceptionCreateReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    sqlx::query(
        "UPDATE exceptions
         SET title = $1, reason = $2, exception_type = $3, status = $4, issue_identifier = $5,
             image_match = $6, alt_severity = $7, start_date = $8, end_date = $9, updated_at = NOW()
         WHERE id = $10 AND deleted_at IS NULL",
    )
    .bind(body.title.trim())
    .bind(&body.reason)
    .bind(&body.exception_type)
    .bind(&body.status)
    .bind(&body.issue_identifier)
    .bind(&body.image_match)
    .bind(&body.alt_severity)
    .bind(body.start_date)
    .bind(body.end_date)
    .bind(id)
    .execute(&state.db)
    .await?;
    record_audit(
        &state.db,
        "exceptions",
        Some(id),
        "update",
        Some(user.id),
        json!({ "status": body.status }),
    )
    .await;
    Ok(Json(json!({ "id": id, "updated": true })))
}

async fn delete_exception(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    sqlx::query("UPDATE exceptions SET deleted_at = NOW() WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;
    record_audit(
        &state.db,
        "exceptions",
        Some(id),
        "delete",
        Some(user.id),
        json!({}),
    )
    .await;
    Ok(Json(json!({ "deleted": true })))
}

async fn list_comments(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(exception_id): Path<i64>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = sqlx::query(
        "SELECT id, exception_id, user_id, content, created_at
         FROM comments WHERE exception_id = $1 AND deleted_at IS NULL ORDER BY created_at ASC",
    )
    .bind(exception_id)
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "exceptionId": r.try_get::<i64, _>("exception_id")?,
            "userId": r.try_get::<i64, _>("user_id")?,
            "content": r.try_get::<String, _>("content")?,
            "createdAt": r.try_get::<chrono::DateTime<chrono::Utc>, _>("created_at")?,
        }));
    }
    Ok(Json(out))
}

async fn create_comment(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<CommentReq>,
) -> AppResult<Json<Value>> {
    user.require_human()?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO comments (exception_id, user_id, content) VALUES ($1, $2, $3) RETURNING id",
    )
    .bind(body.exception_id)
    .bind(user.id)
    .bind(body.content.trim())
    .fetch_one(&state.db)
    .await?;
    Ok(Json(json!({ "id": id })))
}

async fn delete_comment(
    State(state): State<AppState>,
    user: AuthUser,
    Path(comment_id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_human()?;
    let owner_id: i64 =
        sqlx::query_scalar("SELECT user_id FROM comments WHERE id = $1 AND deleted_at IS NULL")
            .bind(comment_id)
            .fetch_optional(&state.db)
            .await?
            .ok_or_else(|| AppError::NotFound("comment not found".into()))?;
    if !user.is_admin_or_above() && owner_id != user.id {
        return Err(AppError::Forbidden(
            "cannot delete another user's comment".into(),
        ));
    }
    sqlx::query("UPDATE comments SET deleted_at = NOW() WHERE id = $1")
        .bind(comment_id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "deleted": true })))
}

async fn list_tags(State(state): State<AppState>, _user: AuthUser) -> AppResult<Json<Vec<Value>>> {
    let rows =
        sqlx::query("SELECT id, name, cluster_id FROM tags WHERE deleted_at IS NULL ORDER BY name")
            .fetch_all(&state.db)
            .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "name": r.try_get::<String, _>("name")?,
            "clusterId": r.try_get::<i64, _>("cluster_id")?,
        }));
    }
    Ok(Json(out))
}

async fn create_tag(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<TagCreateReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let id: i64 =
        sqlx::query_scalar("INSERT INTO tags (name, cluster_id) VALUES ($1, $2) RETURNING id")
            .bind(body.name.trim())
            .bind(body.cluster_id)
            .fetch_one(&state.db)
            .await?;
    Ok(Json(json!({ "id": id })))
}

async fn delete_tag(
    State(state): State<AppState>,
    user: AuthUser,
    Path((tag_id, cluster_id)): Path<(i64, i64)>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    sqlx::query("UPDATE tags SET deleted_at = NOW() WHERE id = $1 AND cluster_id = $2")
        .bind(tag_id)
        .bind(cluster_id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "deleted": true })))
}

async fn list_registries(
    State(state): State<AppState>,
    _user: AuthUser,
) -> AppResult<Json<Vec<Value>>> {
    let rows = sqlx::query(
        "SELECT id, name, hostname, login_required, username, auth_type, aliases
         FROM docker_registries WHERE deleted_at IS NULL ORDER BY id",
    )
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "name": r.try_get::<String, _>("name")?,
            "hostname": r.try_get::<String, _>("hostname")?,
            "loginRequired": r.try_get::<bool, _>("login_required")?,
            "username": r.try_get::<Option<String>, _>("username")?,
            "authType": r.try_get::<String, _>("auth_type")?,
            "aliases": r.try_get::<Vec<String>, _>("aliases")?,
        }));
    }
    Ok(Json(out))
}

async fn create_registry(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<RegistryCreateReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let pw_enc = match &body.password {
        Some(p) if !p.is_empty() => Some(state.crypto.encrypt(p)?),
        _ => None,
    };
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO docker_registries (name, hostname, login_required, username, password_encrypted, auth_type, aliases)
         VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id",
    )
    .bind(body.name.trim())
    .bind(body.hostname.trim())
    .bind(body.login_required)
    .bind(&body.username)
    .bind(&pw_enc)
    .bind(&body.auth_type)
    .bind(&body.aliases)
    .fetch_one(&state.db)
    .await?;
    record_audit(
        &state.db,
        "docker_registries",
        Some(id),
        "create",
        Some(user.id),
        json!({ "hostname": body.hostname }),
    )
    .await;
    Ok(Json(json!({ "id": id })))
}

async fn update_registry(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
    Json(body): Json<RegistryCreateReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let pw_enc = match &body.password {
        Some(p) if !p.is_empty() && p != "********" => Some(state.crypto.encrypt(p)?),
        _ => None,
    };
    sqlx::query(
        "UPDATE docker_registries
         SET name = $1, hostname = $2, login_required = $3, username = $4,
             password_encrypted = COALESCE($5, password_encrypted),
             auth_type = $6, aliases = $7, updated_at = NOW()
         WHERE id = $8 AND deleted_at IS NULL",
    )
    .bind(body.name.trim())
    .bind(body.hostname.trim())
    .bind(body.login_required)
    .bind(&body.username)
    .bind(&pw_enc)
    .bind(&body.auth_type)
    .bind(&body.aliases)
    .bind(id)
    .execute(&state.db)
    .await?;
    record_audit(
        &state.db,
        "docker_registries",
        Some(id),
        "update",
        Some(user.id),
        json!({ "hostname": body.hostname }),
    )
    .await;
    Ok(Json(json!({ "id": id, "updated": true })))
}

async fn delete_registry(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    sqlx::query("UPDATE docker_registries SET deleted_at = NOW() WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;
    record_audit(
        &state.db,
        "docker_registries",
        Some(id),
        "delete",
        Some(user.id),
        json!({}),
    )
    .await;
    Ok(Json(json!({ "deleted": true })))
}

async fn scan_all_cluster_images(
    State(state): State<AppState>,
    user: AuthUser,
    Path(cluster_id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let rows = sqlx::query(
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
        let _ = sqlx::query("UPDATE images SET scan_queued = TRUE WHERE id = $1")
            .bind(img_id)
            .execute(&state.db)
            .await;
        let _ = sqlx::query(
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

async fn list_scanners(
    State(state): State<AppState>,
    _user: AuthUser,
) -> AppResult<Json<Vec<Value>>> {
    let rows = sqlx::query(
        "SELECT id, policy_id, name, type, enabled, required, vulnerability_settings
         FROM scanners WHERE deleted_at IS NULL ORDER BY id",
    )
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "policyId": r.try_get::<i64, _>("policy_id")?,
            "name": r.try_get::<String, _>("name")?,
            "scannerType": r.try_get::<String, _>("type")?,
            "enabled": r.try_get::<bool, _>("enabled")?,
            "required": r.try_get::<bool, _>("required")?,
            "vulnerabilitySettings": r.try_get::<Value, _>("vulnerability_settings")?,
        }));
    }
    Ok(Json(out))
}

async fn list_policy_scanners(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(policy_id): Path<i64>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = sqlx::query(
        "SELECT id, policy_id, name, type, enabled, required, vulnerability_settings
         FROM scanners WHERE policy_id = $1 AND deleted_at IS NULL ORDER BY id",
    )
    .bind(policy_id)
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "policyId": r.try_get::<i64, _>("policy_id")?,
            "name": r.try_get::<String, _>("name")?,
            "scannerType": r.try_get::<String, _>("type")?,
            "enabled": r.try_get::<bool, _>("enabled")?,
            "required": r.try_get::<bool, _>("required")?,
            "vulnerabilitySettings": r.try_get::<Value, _>("vulnerability_settings")?,
        }));
    }
    Ok(Json(out))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StandaloneScannerReq {
    policy_id: i64,
    name: String,
    #[serde(default = "default_trivy")]
    scanner_type: String,
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default = "default_true")]
    required: bool,
    #[serde(default)]
    vulnerability_settings: Value,
}

async fn create_scanner(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<StandaloneScannerReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO scanners (policy_id, name, type, enabled, required, vulnerability_settings)
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
    )
    .bind(body.policy_id)
    .bind(body.name.trim())
    .bind(&body.scanner_type)
    .bind(body.enabled)
    .bind(body.required)
    .bind(&body.vulnerability_settings)
    .fetch_one(&state.db)
    .await?;
    Ok(Json(json!({ "id": id })))
}

async fn update_scanner(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
    Json(body): Json<StandaloneScannerReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    sqlx::query(
        "UPDATE scanners SET name = $1, type = $2, enabled = $3, required = $4, vulnerability_settings = $5, updated_at = NOW()
         WHERE id = $6 AND deleted_at IS NULL",
    )
    .bind(body.name.trim())
    .bind(&body.scanner_type)
    .bind(body.enabled)
    .bind(body.required)
    .bind(&body.vulnerability_settings)
    .bind(id)
    .execute(&state.db)
    .await?;
    Ok(Json(json!({ "id": id, "updated": true })))
}

async fn delete_scanner(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    sqlx::query("UPDATE scanners SET deleted_at = NOW() WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "deleted": true })))
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/trawler/jobs/claim", post(claim_scan_job))
        .route(
            "/api/trawler/jobs/{jobId}/heartbeat",
            post(heartbeat_scan_job),
        )
        .route(
            "/api/trawler/jobs/{jobId}/complete",
            post(complete_scan_job),
        )
        .route("/api/trawler/jobs/{jobId}/fail", post(fail_scan_job))
        .route(
            "/api/clusters/{clusterId}/images",
            get(list_cluster_images).post(add_cluster_image),
        )
        .route(
            "/api/clusters/{clusterId}/images/scan-all",
            post(scan_all_cluster_images),
        )
        .route("/api/scanners", get(list_scanners).post(create_scanner))
        .route("/api/scanners/policy/{policyId}", get(list_policy_scanners))
        .route(
            "/api/scanners/{id}",
            axum::routing::put(update_scanner).delete(delete_scanner),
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
        .route("/api/policies", get(list_policies).post(create_policy))
        .route(
            "/api/policies/{policyId}",
            axum::routing::put(update_policy).delete(delete_policy),
        )
        .route("/api/exceptions", get(list_exceptions))
        .route("/api/exceptions/create", post(create_exception))
        .route(
            "/api/exceptions/{id}",
            axum::routing::put(update_exception).delete(delete_exception),
        )
        .route("/api/comments/exception/{exceptionId}", get(list_comments))
        .route("/api/comments", post(create_comment))
        .route("/api/comments/{id}", delete(delete_comment))
        .route("/api/tags", get(list_tags).post(create_tag))
        .route("/api/tags/{tagId}/{clusterId}", delete(delete_tag))
        .route(
            "/api/docker-registries",
            get(list_registries).post(create_registry),
        )
        .route(
            "/api/docker-registries/{id}",
            axum::routing::put(update_registry).delete(delete_registry),
        )
}
