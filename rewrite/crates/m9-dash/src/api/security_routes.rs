use axum::{
    Json, Router,
    extract::{Path, Query, State},
    response::IntoResponse,
    routing::{get, post, put},
};
use m9_shared::{auth::Authority, kubesec, trivy};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::Row;

use crate::{
    auth::{AuthUser, record_audit},
    crypto::sha256_hex,
    error::{AppError, AppResult},
    state::AppState,
    static_assets,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KubesecManifestReq {
    manifest: String,
    #[serde(default = "default_manifest_name")]
    file_name: String,
}

fn default_manifest_name() -> String {
    "manifest.yaml".to_string()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClusterFilterQuery {
    cluster_id: Option<i64>,
    cluster: Option<i64>,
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

/// Native pure-Rust Kubesec scoring (zero sidecar!).
async fn score_kubesec_manifest(
    _user: AuthUser,
    Json(body): Json<KubesecManifestReq>,
) -> AppResult<Json<Vec<kubesec::KubesecScanResult>>> {
    let results = kubesec::score_manifest(&body.manifest, &body.file_name);
    Ok(Json(results))
}

async fn kubesec_list_namespaces(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<ClusterFilterQuery>,
) -> AppResult<Json<Vec<String>>> {
    let cid = q.cluster.or(q.cluster_id);
    let rows: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM kubernetes_namespaces WHERE ($1::BIGINT IS NULL OR cluster_id = $1) ORDER BY name",
    )
    .bind(cid)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(rows))
}

async fn kubesec_list_pods(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<ClusterFilterQuery>,
) -> AppResult<Json<Vec<Value>>> {
    let cid = q.cluster.or(q.cluster_id);
    let rows = sqlx::query(
        "SELECT id, namespace, name FROM kubernetes_pods WHERE ($1::BIGINT IS NULL OR cluster_id = $1) ORDER BY namespace, name LIMIT 200",
    )
    .bind(cid)
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "namespace": r.try_get::<String, _>("namespace")?,
            "name": r.try_get::<String, _>("name")?,
        }));
    }
    Ok(Json(out))
}

async fn score_kubesec_live_pod(
    _user: AuthUser,
    Path(cluster_id): Path<i64>,
    Json(body): Json<Value>,
) -> AppResult<Json<Vec<kubesec::KubesecScanResult>>> {
    let manifest = body
        .get("manifest")
        .and_then(Value::as_str)
        .map(String::from)
        .unwrap_or_else(|| body.to_string());
    let file_name = format!("cluster-{cluster_id}-pod.yaml");
    Ok(Json(kubesec::score_manifest(&manifest, &file_name)))
}

async fn list_falco_events(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<ClusterFilterQuery>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = sqlx::query(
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

async fn get_falco_event(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(event_id): Path<i64>,
) -> AppResult<Json<Value>> {
    let r = sqlx::query(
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

async fn count_falco_events(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<ClusterFilterQuery>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = sqlx::query(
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

    // Check ignore rules (respecting rule name, optional image pattern, and cluster scope)
    let ignored: bool = sqlx::query_scalar(
        "SELECT EXISTS(
            SELECT 1 FROM falco_rules r
            WHERE r.deleted_at IS NULL
              AND r.action = 'ignore'
              AND r.falco_rule = $1
              AND (r.image = '' OR $2 LIKE r.image OR $2 ILIKE '%' || r.image || '%')
              AND (r.all_clusters = TRUE OR EXISTS(
                  SELECT 1 FROM falco_rules_cluster rc WHERE rc.falco_rule_id = r.id AND rc.cluster_id = $3
              ))
        )",
    )
    .bind(rule)
    .bind(image)
    .bind(cluster_id)
    .fetch_one(&state.db)
    .await
    .unwrap_or(false);
    if ignored {
        return Ok(Json(json!({ "ignored": true })));
    }

    let sig = sha256_hex(&format!("{cluster_id}|{rule}|{namespace}|{image}"));
    let global_sig = sha256_hex(&format!("{rule}|{image}"));

    let id: i64 = sqlx::query_scalar(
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

    // Check silence rules & cluster alert throttling (respecting image pattern & cluster scope)
    let silenced: bool = sqlx::query_scalar(
        "SELECT EXISTS(
            SELECT 1 FROM falco_rules r
            WHERE r.deleted_at IS NULL
              AND r.action = 'silence'
              AND r.falco_rule = $1
              AND (r.image = '' OR $2 LIKE r.image OR $2 ILIKE '%' || r.image || '%')
              AND (r.all_clusters = TRUE OR EXISTS(
                  SELECT 1 FROM falco_rules_cluster rc WHERE rc.falco_rule_id = r.id AND rc.cluster_id = $3
              ))
        )",
    )
    .bind(rule)
    .bind(image)
    .bind(cluster_id)
    .fetch_one(&state.db)
    .await
    .unwrap_or(false);

    if !silenced
        && let Ok(Some(setting)) = sqlx::query(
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
            let recently_sent: bool = sqlx::query_scalar(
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
                let _ = sqlx::query(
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

async fn download_falco_csv(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<ClusterFilterQuery>,
) -> AppResult<impl IntoResponse> {
    let rows = sqlx::query(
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
            crate::api::csv::escape_csv_field(&r.try_get::<String, _>("namespace")?),
            crate::api::csv::escape_csv_field(&r.try_get::<String, _>("container")?),
            crate::api::csv::escape_csv_field(&r.try_get::<String, _>("image")?),
            crate::api::csv::escape_csv_field(&r.try_get::<String, _>("rule")?),
            crate::api::csv::escape_csv_field(&r.try_get::<String, _>("level")?),
        ));
    }
    Ok(crate::api::csv::csv_download_response(
        "falco-events.csv",
        csv,
    ))
}

async fn get_falco_settings(
    State(state): State<AppState>,
    user: AuthUser,
    Path(cluster_id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let row = sqlx::query(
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

async fn save_falco_settings(
    State(state): State<AppState>,
    user: AuthUser,
    Path(cluster_id): Path<i64>,
    Json(body): Json<FalcoSettingReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    sqlx::query(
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

async fn list_falco_rules(
    State(state): State<AppState>,
    _user: AuthUser,
) -> AppResult<Json<Vec<Value>>> {
    let rows = sqlx::query(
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

async fn create_falco_rule(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<FalcoRuleReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let id: i64 = sqlx::query_scalar(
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

async fn update_falco_rule(
    State(state): State<AppState>,
    user: AuthUser,
    Path(rule_id): Path<i64>,
    Json(body): Json<FalcoRuleReq>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    sqlx::query(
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

async fn delete_falco_rule(
    State(state): State<AppState>,
    user: AuthUser,
    Path(rule_id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    sqlx::query("UPDATE falco_rules SET deleted_at = NOW() WHERE id = $1")
        .bind(rule_id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "deleted": true })))
}

async fn list_gatekeeper_blueprints(
    _user: AuthUser,
    Path(_cluster_id): Path<i64>,
) -> Json<Vec<Value>> {
    let list = static_assets::list_embedded_blueprints()
        .into_iter()
        .map(|(name, yaml)| json!({ "name": name, "yaml": yaml }))
        .collect();
    Json(list)
}

async fn cluster_k8s_client(state: &AppState, cluster_id: i64) -> AppResult<crate::k8s::K8sClient> {
    let enc: Option<String> = sqlx::query_scalar(
        "SELECT kube_config_encrypted FROM clusters WHERE id = $1 AND deleted_at IS NULL",
    )
    .bind(cluster_id)
    .fetch_optional(&state.db)
    .await?
    .flatten();
    match enc {
        Some(ref cipher) if !cipher.is_empty() => {
            let yaml = state.crypto.decrypt(cipher)?;
            crate::k8s::K8sClient::from_kubeconfig_yaml(&yaml)
        }
        _ => crate::k8s::K8sClient::from_in_cluster(),
    }
}

async fn gatekeeper_status(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(cluster_id): Path<i64>,
) -> Json<Value> {
    let Ok(k8s) = cluster_k8s_client(&state, cluster_id).await else {
        return Json(json!({
            "clusterId": cluster_id,
            "installed": false,
            "apiVersion": null,
            "templates": []
        }));
    };
    let Some(ver) = k8s.discover_gatekeeper_template_version().await else {
        return Json(json!({
            "clusterId": cluster_id,
            "installed": false,
            "apiVersion": null,
            "templates": []
        }));
    };
    let path = format!("/apis/templates.gatekeeper.sh/{ver}/constrainttemplates");
    let items = k8s.list_paginated(&path, 200).await.unwrap_or_default();
    let templates: Vec<Value> = items
        .into_iter()
        .map(|it| {
            let name = it
                .pointer("/metadata/name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let kind = it
                .pointer("/spec/crd/spec/names/kind")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            json!({ "name": name, "kind": kind })
        })
        .collect();
    Json(json!({
        "clusterId": cluster_id,
        "installed": true,
        "apiVersion": format!("templates.gatekeeper.sh/{ver}"),
        "templates": templates
    }))
}

async fn deploy_gatekeeper_template(
    State(state): State<AppState>,
    user: AuthUser,
    Path(cluster_id): Path<i64>,
    Json(body): Json<Value>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let k8s = cluster_k8s_client(&state, cluster_id).await?;
    let ver = k8s
        .discover_gatekeeper_template_version()
        .await
        .ok_or_else(|| {
            AppError::BadRequest("OPA Gatekeeper CRDs not installed in cluster".into())
        })?;
    let manifest = if let Some(yaml) = body.get("yaml").and_then(Value::as_str) {
        serde_yaml_ng::from_str::<Value>(yaml)
            .map_err(|e| AppError::BadRequest(format!("invalid ConstraintTemplate YAML: {e}")))?
    } else {
        body
    };
    let path = format!("/apis/templates.gatekeeper.sh/{ver}/constrainttemplates");
    let created = k8s.post_json(&path, &manifest).await?;
    record_audit(
        &state.db,
        "gatekeeper_template",
        Some(cluster_id),
        "create",
        Some(user.id),
        json!({ "name": manifest.pointer("/metadata/name") }),
    )
    .await;
    Ok(Json(created))
}

async fn delete_gatekeeper_template(
    State(state): State<AppState>,
    user: AuthUser,
    Path((cluster_id, template_name)): Path<(i64, String)>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let k8s = cluster_k8s_client(&state, cluster_id).await?;
    let ver = k8s
        .discover_gatekeeper_template_version()
        .await
        .ok_or_else(|| {
            AppError::BadRequest("OPA Gatekeeper CRDs not installed in cluster".into())
        })?;
    let path = format!("/apis/templates.gatekeeper.sh/{ver}/constrainttemplates/{template_name}");
    k8s.delete(&path).await?;
    record_audit(
        &state.db,
        "gatekeeper_template",
        Some(cluster_id),
        "delete",
        Some(user.id),
        json!({ "name": template_name }),
    )
    .await;
    Ok(Json(json!({ "deleted": true })))
}

async fn list_gatekeeper_constraints(
    State(state): State<AppState>,
    _user: AuthUser,
    Path((cluster_id, template_name)): Path<(i64, String)>,
) -> AppResult<Json<Vec<Value>>> {
    let k8s = cluster_k8s_client(&state, cluster_id).await?;
    let plural = template_name.to_ascii_lowercase();
    let path = format!("/apis/constraints.gatekeeper.sh/v1beta1/{plural}");
    let items = k8s.list_paginated(&path, 200).await.unwrap_or_default();
    Ok(Json(items))
}

async fn delete_gatekeeper_constraint(
    State(state): State<AppState>,
    user: AuthUser,
    Path((cluster_id, template_name, constraint_name)): Path<(i64, String, String)>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let k8s = cluster_k8s_client(&state, cluster_id).await?;
    let plural = template_name.to_ascii_lowercase();
    let path = format!("/apis/constraints.gatekeeper.sh/v1beta1/{plural}/{constraint_name}");
    k8s.delete(&path).await?;
    record_audit(
        &state.db,
        "gatekeeper_constraint",
        Some(cluster_id),
        "delete",
        Some(user.id),
        json!({ "template": template_name, "name": constraint_name }),
    )
    .await;
    Ok(Json(json!({ "deleted": true })))
}

async fn create_gatekeeper_constraint(
    State(state): State<AppState>,
    user: AuthUser,
    Path((cluster_id, template_name)): Path<(i64, String)>,
    Json(body): Json<Value>,
) -> AppResult<Json<Value>> {
    // Strictly SA / ADM only (fixes legacy v1 READ_ONLY write bug)
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let k8s = cluster_k8s_client(&state, cluster_id).await?;
    let plural = template_name.to_ascii_lowercase();
    let constraint_name = body
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| format!("m9-{plural}"));
    let enforcement = body
        .get("enforcementAction")
        .and_then(Value::as_str)
        .unwrap_or("dryrun");
    let params = body.get("parameters").cloned().unwrap_or_else(|| json!({}));
    let constraint = json!({
        "apiVersion": "constraints.gatekeeper.sh/v1beta1",
        "kind": body.get("kind").and_then(Value::as_str).unwrap_or(&template_name),
        "metadata": { "name": constraint_name },
        "spec": {
            "enforcementAction": enforcement,
            "parameters": params
        }
    });
    let path = format!("/apis/constraints.gatekeeper.sh/v1beta1/{plural}");
    let created = k8s.post_json(&path, &constraint).await?;
    record_audit(
        &state.db,
        "gatekeeper_constraint",
        Some(cluster_id),
        "create",
        Some(user.id),
        json!({ "template": template_name, "name": constraint_name }),
    )
    .await;
    Ok(Json(created))
}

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
    let id: i64 = sqlx::query_scalar(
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

async fn list_kube_bench_reports(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(cluster_id): Path<i64>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = sqlx::query(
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

async fn get_kube_bench_report(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(id): Path<i64>,
) -> AppResult<Json<Value>> {
    let r = sqlx::query(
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

async fn delete_kube_bench_report(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin])?;
    sqlx::query("UPDATE kube_bench SET deleted_at = NOW() WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "deleted": true })))
}

async fn kube_bench_config_options(_user: AuthUser) -> Json<Vec<&'static str>> {
    Json(vec!["eks", "aks", "gke", "ack", "master", "node"])
}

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

    let id: i64 = sqlx::query_scalar(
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

async fn list_cluster_pentest_reports(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(cluster_id): Path<i64>,
) -> AppResult<Json<Vec<Value>>> {
    let rows = sqlx::query(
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

pub fn router() -> Router<AppState> {
    Router::new()
        .merge(falco_router())
        .route("/api/kubesec", post(score_kubesec_manifest))
        .route("/api/kubesec/listnamespaces", get(kubesec_list_namespaces))
        .route("/api/kubesec/listpods", get(kubesec_list_pods))
        .route("/api/kubesec/{clusterId}", post(score_kubesec_live_pod))
        .route(
            "/api/clusters/{clusterId}/gatekeeper",
            get(gatekeeper_status),
        )
        .route(
            "/api/clusters/{clusterId}/gatekeeper/constraint-template-blueprints",
            get(list_gatekeeper_blueprints),
        )
        .route(
            "/api/clusters/{clusterId}/gatekeeper/constraint-templates",
            post(deploy_gatekeeper_template),
        )
        .route(
            "/api/clusters/{clusterId}/gatekeeper/constraint-templates/{templateName}",
            axum::routing::delete(delete_gatekeeper_template),
        )
        .route(
            "/api/clusters/{clusterId}/gatekeeper/constraint-templates/{templateName}/constraints",
            get(list_gatekeeper_constraints).post(create_gatekeeper_constraint),
        )
        .route(
            "/api/clusters/{clusterId}/gatekeeper/constraint-templates/{templateName}/constraints/{constraintName}",
            axum::routing::delete(delete_gatekeeper_constraint),
        )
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
