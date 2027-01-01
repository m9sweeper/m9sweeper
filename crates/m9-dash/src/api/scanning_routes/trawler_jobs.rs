//! PostgreSQL `FOR UPDATE SKIP LOCKED` job queue endpoints consumed by `m9-trawler`.
//!
//! All endpoints require `TRAWLER` or `SUPER_ADMIN` authority. Leases are held for
//! 5 minutes (`locked_until`), extended every 30s via `/heartbeat`, and finalized
//! atomically inside a single transaction in [`complete_scan_job`] (persisting image
//! summary counts, individual CVE rows, and optional CycloneDX SBOM components).

use crate::db::Row;
use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
    routing::post,
};
use m9_shared::{auth::Authority, sbom::SbomComponent};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    auth::AuthUser,
    error::{AppError, AppResult},
    state::AppState,
};

/// Request payload used by `m9-trawler` when claiming or extending a scan job lease.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaimJobReq {
    worker_id: String,
}

/// Individual CVE finding reported by `m9-trawler` after a Trivy image scan.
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

/// Optional CycloneDX SBOM payload captured alongside Trivy CVEs.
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

/// Scan completion payload containing severity totals, individual CVEs, and optional SBOM.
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

/// Scan failure payload recording an error for retry backoff or dead-letter transition.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FailJobReq {
    worker_id: String,
    error: String,
}

/// Atomically claims the highest-priority ready or expired scan job using
/// PostgreSQL `FOR UPDATE SKIP LOCKED` (eliminating external message brokers).
async fn claim_scan_job(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<ClaimJobReq>,
) -> AppResult<impl IntoResponse> {
    user.require_any(&[Authority::Trawler, Authority::SuperAdmin])?;
    let row = crate::db::query(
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

/// Extends an active scan job's lease by 5 minutes if still owned by `worker_id`.
async fn heartbeat_scan_job(
    State(state): State<AppState>,
    user: AuthUser,
    Path(job_id): Path<Uuid>,
    Json(body): Json<ClaimJobReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::Trawler, Authority::SuperAdmin])?;
    let res = crate::db::query(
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

/// Finalizes a scan job inside a single PostgreSQL transaction:
/// 1. Marks `scan_jobs.status = 'completed'`
/// 2. Updates cached severity counts on `images`
/// 3. Inserts `image_scan_results` and per-CVE `image_scan_results_issues`
/// 4. Upserts `image_sboms` and replaces indexed `image_sbom_components` if supplied
async fn complete_scan_job(
    State(state): State<AppState>,
    user: AuthUser,
    Path(job_id): Path<Uuid>,
    Json(body): Json<CompleteJobReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::Trawler, Authority::SuperAdmin])?;
    let mut tx = state.db.begin().await?;
    let row = crate::db::query(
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
    crate::db::query(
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

    let scan_result_id: i64 = crate::db::query_scalar(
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
        crate::db::query(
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
        let sbom_id: i64 = crate::db::query_scalar(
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

        crate::db::query("DELETE FROM image_sbom_components WHERE image_id = $1")
            .bind(image_id)
            .execute(&mut *tx)
            .await?;

        for comp in sbom.components.iter().take(5000) {
            crate::db::query(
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

/// Records a worker failure and schedules a 2-minute retry backoff (or `dead_letter` once `max_attempts` is reached).
async fn fail_scan_job(
    State(state): State<AppState>,
    user: AuthUser,
    Path(job_id): Path<Uuid>,
    Json(body): Json<FailJobReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::Trawler, Authority::SuperAdmin])?;
    crate::db::query(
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
}
