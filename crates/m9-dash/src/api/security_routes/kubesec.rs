//! Native in-process pure-Rust Kubesec manifest scoring endpoints (zero external sidecar).

use crate::db::Row;
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    routing::{get, post},
};
use m9_shared::kubesec;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{auth::AuthUser, error::AppResult, state::AppState};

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
struct KubesecClusterQuery {
    cluster_id: Option<i64>,
    cluster: Option<i64>,
}

/// Scores a raw Kubernetes YAML/JSON manifest in-process via [`m9_shared::kubesec::score_manifest`].
async fn score_kubesec_manifest(
    _user: AuthUser,
    Json(body): Json<KubesecManifestReq>,
) -> AppResult<Json<Vec<kubesec::KubesecScanResult>>> {
    let results = kubesec::score_manifest(&body.manifest, &body.file_name);
    Ok(Json(results))
}

/// Lists synced namespace names for the Kubesec live-workload picker.
async fn kubesec_list_namespaces(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<KubesecClusterQuery>,
) -> AppResult<Json<Vec<String>>> {
    let cid = q.cluster.or(q.cluster_id);
    let rows: Vec<String> = crate::db::query_scalar(
        "SELECT name FROM kubernetes_namespaces WHERE ($1::BIGINT IS NULL OR cluster_id = $1) ORDER BY name",
    )
    .bind(cid)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(rows))
}

/// Lists synced pods for the Kubesec live-workload picker.
async fn kubesec_list_pods(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<KubesecClusterQuery>,
) -> AppResult<Json<Vec<Value>>> {
    let cid = q.cluster.or(q.cluster_id);
    let rows = crate::db::query(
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

/// Scores a live pod JSON/YAML payload associated with `cluster_id`.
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

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/kubesec", post(score_kubesec_manifest))
        .route("/api/kubesec/listnamespaces", get(kubesec_list_namespaces))
        .route("/api/kubesec/listpods", get(kubesec_list_pods))
        .route("/api/kubesec/{clusterId}", post(score_kubesec_live_pod))
}
