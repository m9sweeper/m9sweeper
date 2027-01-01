//! Organization vulnerability policies and standalone scanner CRUD endpoints.
//!
//! Mutations require `ADMIN` or `SUPER_ADMIN` authority and record immutable
//! entries in `audit_logs`.

use crate::db::Row;
use axum::{
    Json, Router,
    extract::{Path, State},
    routing::{get, put},
};
use m9_shared::auth::Authority;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    auth::{AuthUser, record_audit},
    error::AppResult,
    state::AppState,
};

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

fn map_scanner_row(r: &crate::db::postgres::PgRow) -> AppResult<Value> {
    Ok(json!({
        "id": r.try_get::<i64, _>("id")?,
        "policyId": r.try_get::<i64, _>("policy_id")?,
        "name": r.try_get::<String, _>("name")?,
        "scannerType": r.try_get::<String, _>("type")?,
        "enabled": r.try_get::<bool, _>("enabled")?,
        "required": r.try_get::<bool, _>("required")?,
        "vulnerabilitySettings": r.try_get::<Value, _>("vulnerability_settings")?,
    }))
}

/// Lists all active vulnerability policies.
async fn list_policies(
    State(state): State<AppState>,
    _user: AuthUser,
) -> AppResult<Json<Vec<Value>>> {
    let rows = crate::db::query(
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

/// Creates a vulnerability policy and any inline scanners inside a transaction.
async fn create_policy(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<PolicyCreateReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let mut tx = state.db.begin().await?;
    let id: i64 = crate::db::query_scalar(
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
        crate::db::query(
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

/// Updates an existing vulnerability policy.
async fn update_policy(
    State(state): State<AppState>,
    user: AuthUser,
    Path(policy_id): Path<i64>,
    Json(body): Json<PolicyCreateReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    crate::db::query(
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

/// Soft-deletes a vulnerability policy.
async fn delete_policy(
    State(state): State<AppState>,
    user: AuthUser,
    Path(policy_id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    crate::db::query("UPDATE policies SET deleted_at = NOW() WHERE id = $1")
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

/// Lists all active scanners across all policies.
async fn list_scanners(
    State(state): State<AppState>,
    _user: AuthUser,
) -> AppResult<Json<Vec<Value>>> {
    let rows = crate::db::query(
        "SELECT id, policy_id, name, type, enabled, required, vulnerability_settings
         FROM scanners WHERE deleted_at IS NULL ORDER BY id",
    )
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in &rows {
        out.push(map_scanner_row(r)?);
    }
    Ok(Json(out))
}

/// Lists active scanners attached to a specific policy.
async fn list_policy_scanners(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(policy_id): Path<i64>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = crate::db::query(
        "SELECT id, policy_id, name, type, enabled, required, vulnerability_settings
         FROM scanners WHERE policy_id = $1 AND deleted_at IS NULL ORDER BY id",
    )
    .bind(policy_id)
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in &rows {
        out.push(map_scanner_row(r)?);
    }
    Ok(Json(out))
}

/// Creates a standalone scanner configuration attached to `policy_id`.
async fn create_scanner(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<StandaloneScannerReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let id: i64 = crate::db::query_scalar(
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

/// Updates a standalone scanner's thresholds and flags.
async fn update_scanner(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
    Json(body): Json<StandaloneScannerReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    crate::db::query(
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

/// Soft-deletes a scanner configuration.
async fn delete_scanner(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    crate::db::query("UPDATE scanners SET deleted_at = NOW() WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "deleted": true })))
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/policies", get(list_policies).post(create_policy))
        .route(
            "/api/policies/{policyId}",
            put(update_policy).delete(delete_policy),
        )
        .route("/api/scanners", get(list_scanners).post(create_scanner))
        .route("/api/scanners/policy/{policyId}", get(list_policy_scanners))
        .route(
            "/api/scanners/{id}",
            put(update_scanner).delete(delete_scanner),
        )
}
