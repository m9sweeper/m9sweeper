//! Project Falco runtime security ingestion, rule management, throttled SMTP alerting,
//! and formula-safe CSV export.
//!
//! Exposed both in Full mode and in isolated Bulkhead mode (`M9_SERVER_MODE=falco-only`)
//! using full `/api/falco/...` route paths merged directly onto the top-level router so
//! query-string `?key=` webhook auth always resolves the unstripped path.

use crate::db::Row;
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    response::IntoResponse,
    routing::{get, post, put},
};
use m9_shared::auth::Authority;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    api::csv::{csv_download_response, escape_csv_field},
    auth::{AuthUser, record_audit},
    crypto::sha256_hex,
    error::{AppError, AppResult},
    state::AppState,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FalcoFilterQuery {
    cluster_id: Option<i64>,
    signature: Option<String>,
    priority: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FalcoSettingReq {
    send_notification_anomaly: bool,
    #[serde(default = "default_freq")]
    anomaly_frequency_days: i32,
    #[serde(default = "default_who")]
    who_to_notify: String,
    #[serde(default)]
    email_list: String,
    #[serde(default)]
    severity_level: Vec<String>,
}

const fn default_freq() -> i32 {
    1
}
fn default_who() -> String {
    "allAdmin".into()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FalcoRuleReq {
    action: String,
    falco_rule: String,
    #[serde(default)]
    image: String,
    #[serde(default = "default_true")]
    all_clusters: bool,
    #[serde(default = "default_true")]
    all_namespaces: bool,
}

const fn default_true() -> bool {
    true
}

/// Checks whether an active `falco_rules` entry with `action` (`ignore` or `silence`)
/// matches the event's rule name, optional image pattern, and cluster scope.
async fn matches_falco_rule(
    db: &crate::db::PgPool,
    action: &str,
    rule: &str,
    image: &str,
    cluster_id: i64,
) -> bool {
    crate::db::query_scalar::<_, bool>(
        "SELECT EXISTS(
            SELECT 1 FROM falco_rules r
            WHERE r.deleted_at IS NULL
              AND r.action = $1
              AND r.falco_rule = $2
              AND (r.image = '' OR $3 LIKE r.image OR $3 ILIKE '%' || r.image || '%')
              AND (r.all_clusters = TRUE OR EXISTS(
                  SELECT 1 FROM falco_rules_cluster rc WHERE rc.falco_rule_id = r.id AND rc.cluster_id = $4
              ))
        )",
    )
    .bind(action)
    .bind(rule)
    .bind(image)
    .bind(cluster_id)
    .fetch_one(db)
    .await
    .unwrap_or(false)
}

/// Lists recent Falco runtime events with optional cluster, anomaly signature, and priority filters.
async fn list_falco_events(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<FalcoFilterQuery>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = crate::db::query(
        "SELECT id, cluster_id, event_timestamp, namespace, container, image, rule, level, message, anomaly_signature
         FROM project_falco_logs
         WHERE ($1::BIGINT IS NULL OR cluster_id = $1)
           AND ($2::TEXT IS NULL OR anomaly_signature = $2)
           AND ($3::TEXT IS NULL OR LOWER(level) = LOWER($3))
         ORDER BY event_timestamp DESC LIMIT 200",
    )
    .bind(q.cluster_id)
    .bind(&q.signature)
    .bind(&q.priority)
    .fetch_all(&state.db)
    .await?;

    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "clusterId": r.try_get::<i64, _>("cluster_id")?,
            "calendarDate": r.try_get::<chrono::DateTime<chrono::Utc>, _>("event_timestamp")?,
            "namespace": r.try_get::<String, _>("namespace")?,
            "container": r.try_get::<String, _>("container")?,
            "image": r.try_get::<String, _>("image")?,
            "rule": r.try_get::<String, _>("rule")?,
            "priority": r.try_get::<String, _>("level")?,
            "message": r.try_get::<String, _>("message")?,
            "anomalySignature": r.try_get::<String, _>("anomaly_signature")?,
        }));
    }
    Ok(Json(out))
}

/// Fetches full details (including raw Falcosidekick JSON) for a single event.
async fn get_falco_event(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(event_id): Path<i64>,
) -> AppResult<Json<Value>> {
    let r = crate::db::query(
        "SELECT id, cluster_id, event_timestamp, namespace, container, image, rule, level, message, raw, anomaly_signature
         FROM project_falco_logs WHERE id = $1",
    )
    .bind(event_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("falco event not found".into()))?;
    Ok(Json(json!({
        "id": r.try_get::<i64, _>("id")?,
        "clusterId": r.try_get::<i64, _>("cluster_id")?,
        "calendarDate": r.try_get::<chrono::DateTime<chrono::Utc>, _>("event_timestamp")?,
        "namespace": r.try_get::<String, _>("namespace")?,
        "container": r.try_get::<String, _>("container")?,
        "image": r.try_get::<String, _>("image")?,
        "rule": r.try_get::<String, _>("rule")?,
        "priority": r.try_get::<String, _>("level")?,
        "message": r.try_get::<String, _>("message")?,
        "raw": r.try_get::<Value, _>("raw")?,
        "anomalySignature": r.try_get::<String, _>("anomaly_signature")?,
    })))
}

/// Returns daily Falco event counts for the past 30 days.
async fn count_falco_events(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<FalcoFilterQuery>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = crate::db::query(
        "SELECT DATE(calendar_date) AS day, COUNT(*)::BIGINT AS count
         FROM project_falco_logs
         WHERE ($1::BIGINT IS NULL OR cluster_id = $1)
           AND ($2::TEXT IS NULL OR anomaly_signature = $2)
         GROUP BY DATE(calendar_date) ORDER BY day DESC LIMIT 30",
    )
    .bind(q.cluster_id)
    .bind(&q.signature)
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "day": r.try_get::<chrono::NaiveDate, _>("day")?,
            "count": r.try_get::<i64, _>("count")?,
        }));
    }
    Ok(Json(out))
}

/// Ingests a Falcosidekick webhook event:
/// 1. Drops events matching an active scoped `ignore` rule.
/// 2. Persists the event with deterministic SHA-256 `anomaly_signature` hashes.
/// 3. Dispatches deduplicated email alerts (honoring `silence` rules, severity filters, and `anomaly_frequency_days`).
async fn ingest_falco_event(
    State(state): State<AppState>,
    user: AuthUser,
    Path(cluster_id): Path<i64>,
    Json(payload): Json<Value>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::Falco, Authority::SuperAdmin])?;
    let rule = payload
        .get("rule")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let priority = payload
        .get("priority")
        .and_then(Value::as_str)
        .unwrap_or("Warning");
    let output = payload.get("output").and_then(Value::as_str).unwrap_or("");
    let fields = payload.get("output_fields").unwrap_or(&Value::Null);
    let namespace = fields
        .get("k8s.ns.name")
        .and_then(Value::as_str)
        .unwrap_or("");
    let container = fields
        .get("k8s.pod.name")
        .and_then(Value::as_str)
        .unwrap_or("");
    let image = fields
        .get("container.image.repository")
        .and_then(Value::as_str)
        .unwrap_or("");

    if matches_falco_rule(&state.db, "ignore", rule, image, cluster_id).await {
        return Ok(Json(json!({ "ignored": true })));
    }

    let sig = sha256_hex(&format!("{cluster_id}|{rule}|{namespace}|{image}"));
    let global_sig = sha256_hex(&format!("{rule}|{image}"));

    let id: i64 = crate::db::query_scalar(
        "INSERT INTO project_falco_logs
            (cluster_id, calendar_date, event_timestamp, namespace, container, image, rule, level, message, raw, anomaly_signature, anomaly_signature_global)
         VALUES ($1, CURRENT_DATE, NOW(), $2, $3, $4, $5, $6, $7, $8, $9, $10) RETURNING id",
    )
    .bind(cluster_id)
    .bind(namespace)
    .bind(container)
    .bind(image)
    .bind(rule)
    .bind(priority)
    .bind(output)
    .bind(&payload)
    .bind(&sig)
    .bind(&global_sig)
    .fetch_one(&state.db)
    .await?;

    let silenced = matches_falco_rule(&state.db, "silence", rule, image, cluster_id).await;
    if !silenced
        && let Ok(Some(setting)) = crate::db::query(
            "SELECT send_notification_anomaly, anomaly_frequency_days, email_list, severity_level
             FROM falco_settings WHERE cluster_id = $1 AND send_notification_anomaly = TRUE",
        )
        .bind(cluster_id)
        .fetch_optional(&state.db)
        .await
    {
        let freq_days: i32 = setting.try_get("anomaly_frequency_days").unwrap_or(1);
        let levels_val: Value = setting
            .try_get("severity_level")
            .unwrap_or_else(|_| json!([]));
        let levels: Vec<String> = levels_val
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let email_list: String = setting.try_get("email_list").unwrap_or_default();
        let level_matches =
            levels.is_empty() || levels.iter().any(|l| l.eq_ignore_ascii_case(priority));
        if level_matches {
            let recently_sent: bool = crate::db::query_scalar(
                "SELECT EXISTS(
                    SELECT 1 FROM falco_email
                    WHERE cluster_id = $1 AND anomaly_signature = $2
                      AND sent_at > NOW() - ($3 || ' days')::INTERVAL
                )",
            )
            .bind(cluster_id)
            .bind(&sig)
            .bind(freq_days)
            .fetch_one(&state.db)
            .await
            .unwrap_or(false);

            if !recently_sent {
                for recipient in email_list
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let link = format!(
                        "{}/private/clusters/{cluster_id}/falco",
                        state.config.base_url.trim_end_matches('/')
                    );
                    let _ = state
                        .mailer
                        .send_html(
                            recipient,
                            &format!("[m9sweeper Falco {priority}] {rule}"),
                            &format!("<p><strong>Rule:</strong> {rule}</p><p><strong>Pod:</strong> {namespace}/{container}</p><p>{output}</p><p><a href=\"{link}\">View in m9sweeper</a></p>"),
                        )
                        .await;
                }
                let _ = crate::db::query(
                    "INSERT INTO falco_email (cluster_id, anomaly_signature, sent_at) VALUES ($1, $2, NOW())",
                )
                .bind(cluster_id)
                .bind(&sig)
                .execute(&state.db)
                .await;
            }
        }
    }

    Ok(Json(json!({ "id": id, "anomalySignature": sig })))
}

/// Exports up to 10,000 recent Falco events as formula-injection-safe CSV.
async fn download_falco_csv(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<FalcoFilterQuery>,
) -> AppResult<impl IntoResponse> {
    let rows = crate::db::query(
        "SELECT id, cluster_id, event_timestamp, namespace, container, image, rule, level
         FROM project_falco_logs
         WHERE ($1::BIGINT IS NULL OR cluster_id = $1)
         ORDER BY event_timestamp DESC LIMIT 10000",
    )
    .bind(q.cluster_id)
    .fetch_all(&state.db)
    .await?;

    let mut csv = String::from("id,cluster_id,timestamp,namespace,pod,image,rule,priority\n");
    for r in rows {
        csv.push_str(&format!(
            "{},{},{},{},{},{},{},{}\n",
            r.try_get::<i64, _>("id")?,
            r.try_get::<i64, _>("cluster_id")?,
            r.try_get::<chrono::DateTime<chrono::Utc>, _>("event_timestamp")?,
            escape_csv_field(&r.try_get::<String, _>("namespace")?),
            escape_csv_field(&r.try_get::<String, _>("container")?),
            escape_csv_field(&r.try_get::<String, _>("image")?),
            escape_csv_field(&r.try_get::<String, _>("rule")?),
            escape_csv_field(&r.try_get::<String, _>("level")?),
        ));
    }
    Ok(csv_download_response("falco-events.csv", csv))
}

/// Returns cluster-level Falco email alerting settings (or defaults if not yet saved).
async fn get_falco_settings(
    State(state): State<AppState>,
    user: AuthUser,
    Path(cluster_id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let row = crate::db::query(
        "SELECT send_notification_anomaly, anomaly_frequency_days, who_to_notify, email_list, severity_level
         FROM falco_settings WHERE cluster_id = $1",
    )
    .bind(cluster_id)
    .fetch_optional(&state.db)
    .await?;
    let Some(r) = row else {
        return Ok(Json(json!({
            "clusterId": cluster_id,
            "sendNotificationAnomaly": false,
            "anomalyFrequencyDays": 1,
            "whoToNotify": "allAdmin",
            "emailList": "",
            "severityLevel": ["Emergency", "Alert", "Critical"]
        })));
    };
    Ok(Json(json!({
        "clusterId": cluster_id,
        "sendNotificationAnomaly": r.try_get::<bool, _>("send_notification_anomaly")?,
        "anomalyFrequencyDays": r.try_get::<i32, _>("anomaly_frequency_days")?,
        "whoToNotify": r.try_get::<String, _>("who_to_notify")?,
        "emailList": r.try_get::<String, _>("email_list")?,
        "severityLevel": r.try_get::<Value, _>("severity_level")?,
    })))
}

/// Upserts cluster-level Falco email notification preferences.
async fn save_falco_settings(
    State(state): State<AppState>,
    user: AuthUser,
    Path(cluster_id): Path<i64>,
    Json(body): Json<FalcoSettingReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    crate::db::query(
        "INSERT INTO falco_settings (cluster_id, send_notification_anomaly, anomaly_frequency_days, who_to_notify, email_list, severity_level)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (cluster_id) DO UPDATE SET
            send_notification_anomaly = EXCLUDED.send_notification_anomaly,
            anomaly_frequency_days = EXCLUDED.anomaly_frequency_days,
            who_to_notify = EXCLUDED.who_to_notify,
            email_list = EXCLUDED.email_list,
            severity_level = EXCLUDED.severity_level,
            updated_at = NOW()",
    )
    .bind(cluster_id)
    .bind(body.send_notification_anomaly)
    .bind(body.anomaly_frequency_days)
    .bind(&body.who_to_notify)
    .bind(&body.email_list)
    .bind(json!(&body.severity_level))
    .execute(&state.db)
    .await?;
    record_audit(
        &state.db,
        "falco_settings",
        Some(cluster_id),
        "update",
        Some(user.id),
        json!({ "sendNotificationAnomaly": body.send_notification_anomaly }),
    )
    .await;
    Ok(Json(json!({ "saved": true })))
}

/// Lists active organization-wide Falco ignore/silence/email rules.
async fn list_falco_rules(
    State(state): State<AppState>,
    _user: AuthUser,
) -> AppResult<Json<Vec<Value>>> {
    let rows = crate::db::query(
        "SELECT id, action, falco_rule, image, all_clusters, all_namespaces
         FROM falco_rules WHERE deleted_at IS NULL ORDER BY id DESC",
    )
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "action": r.try_get::<String, _>("action")?,
            "falcoRule": r.try_get::<String, _>("falco_rule")?,
            "image": r.try_get::<String, _>("image")?,
            "allClusters": r.try_get::<bool, _>("all_clusters")?,
            "allNamespaces": r.try_get::<bool, _>("all_namespaces")?,
        }));
    }
    Ok(Json(out))
}

/// Creates a Falco rule (`ADMIN` / `SUPER_ADMIN` only).
async fn create_falco_rule(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<FalcoRuleReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let id: i64 = crate::db::query_scalar(
        "INSERT INTO falco_rules (action, falco_rule, image, all_clusters, all_namespaces)
         VALUES ($1, $2, $3, $4, $5) RETURNING id",
    )
    .bind(&body.action)
    .bind(&body.falco_rule)
    .bind(&body.image)
    .bind(body.all_clusters)
    .bind(body.all_namespaces)
    .fetch_one(&state.db)
    .await?;
    Ok(Json(json!({ "id": id })))
}

/// Updates an existing Falco rule.
async fn update_falco_rule(
    State(state): State<AppState>,
    user: AuthUser,
    Path(rule_id): Path<i64>,
    Json(body): Json<FalcoRuleReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    crate::db::query(
        "UPDATE falco_rules SET action = $1, falco_rule = $2, image = $3, all_clusters = $4, all_namespaces = $5, updated_at = NOW()
         WHERE id = $6 AND deleted_at IS NULL",
    )
    .bind(&body.action)
    .bind(&body.falco_rule)
    .bind(&body.image)
    .bind(body.all_clusters)
    .bind(body.all_namespaces)
    .bind(rule_id)
    .execute(&state.db)
    .await?;
    Ok(Json(json!({ "updated": true })))
}

/// Soft-deletes a Falco rule.
async fn delete_falco_rule(
    State(state): State<AppState>,
    user: AuthUser,
    Path(rule_id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    crate::db::query("UPDATE falco_rules SET deleted_at = NOW() WHERE id = $1")
        .bind(rule_id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "deleted": true })))
}

/// Builds the Falco router mounted both in Full mode and isolated `M9_SERVER_MODE=falco-only` bulkheads.
pub fn falco_router() -> Router<AppState> {
    Router::new()
        .route("/api/falco", get(list_falco_events))
        .route("/api/falco/count", get(count_falco_events))
        .route("/api/falco/download", get(download_falco_csv))
        .route(
            "/api/falco/rules",
            get(list_falco_rules).post(create_falco_rule),
        )
        .route(
            "/api/falco/rules/{ruleId}",
            put(update_falco_rule).delete(delete_falco_rule),
        )
        .route("/api/falco/{eventId}", get(get_falco_event))
        .route("/api/falco/{clusterId}/create", post(ingest_falco_event))
        .route(
            "/api/falco/{clusterId}/findsetting",
            get(get_falco_settings),
        )
        .route("/api/falco/{clusterId}/settings", post(save_falco_settings))
}
