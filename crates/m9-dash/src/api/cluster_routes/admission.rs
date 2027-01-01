//! Kubernetes `AdmissionReview` v1 Validating Admission Webhook.
//!
//! Designed for sub-50ms p99 latency without blocking on Trivy:
//! 1. Extracts all container images (`containers`, `initContainers`, and `ephemeralContainers`).
//! 2. Unscanned images are atomically queued at priority 10 into `scan_jobs` and blocked with HTTP 403.
//! 3. Scanned images with `critical_issues > 0` (and no matching active policy exception) are blocked with HTTP 403.
//! 4. Every block records an `admission_deny` entry in `cluster_events`.
//! 5. Failure behavior when cluster lookup fails is governed by `ADMISSION_CONTROLLER_DEFAULT_ACTION`.

use crate::db::Row;
use axum::{
    Json, Router,
    extract::{Path, State},
    routing::post,
};
use m9_shared::image_ref::ImageRef;
use serde_json::{Value, json};

use crate::{config::AdmissionDefaultAction, k8s::extract_pod_container_images, state::AppState};

/// Evaluates an incoming Kubernetes `AdmissionReview` v1 request for `cluster_id`.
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

    let enforced: Result<bool, _> = crate::db::query_scalar(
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
        let row = crate::db::query(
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
            if let Ok(img_id) = crate::db::query_scalar::<_, i64>(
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
                let _ = crate::db::query(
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
                // Check if an active global/image-scoped policy exception exempts this image
                let exempted: bool = crate::db::query_scalar(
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
        let _ = crate::db::query(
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
        let _ = crate::db::query(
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

/// Constructs a spec-compliant Kubernetes `admission.k8s.io/v1` `AdmissionReview` response
/// echoing the request `uid` and setting `status.code = 403` whenever `allowed == false`.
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

pub fn router() -> Router<AppState> {
    Router::new().route(
        "/api/clusters/{clusterId}/validation",
        post(validate_admission_v1),
    )
}
