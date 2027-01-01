//! OPA Gatekeeper v3 integration routes: CRD discovery (`templates.gatekeeper.sh/v1` with
//! `v1beta1` fallback), embedded Rego v1 `targets[].code` blueprints, and ConstraintTemplate /
//! Constraint CRUD.
//!
//! All write operations strictly require `ADMIN` or `SUPER_ADMIN` authority and record
//! immutable `audit_logs` entries.

use axum::{
    Json, Router,
    extract::{Path, State},
    routing::{delete, get, post},
};
use m9_shared::auth::Authority;
use serde_json::{Value, json};

use crate::{
    auth::{AuthUser, record_audit},
    error::{AppError, AppResult},
    k8s::K8sClient,
    state::AppState,
    static_assets,
};

/// Resolves a live [`K8sClient`] for `cluster_id` using its encrypted kubeconfig or in-cluster ServiceAccount.
async fn cluster_k8s_client(state: &AppState, cluster_id: i64) -> AppResult<K8sClient> {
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
            K8sClient::from_kubeconfig_yaml(&yaml)
        }
        _ => K8sClient::from_in_cluster(),
    }
}

/// Returns all 5 build-time embedded Rego v1 `ConstraintTemplate` blueprints.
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

/// Probes the target cluster for Gatekeeper CRDs and returns deployed ConstraintTemplates.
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

/// Deploys a `ConstraintTemplate` YAML/JSON manifest into the target cluster.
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

/// Deletes a deployed `ConstraintTemplate` by name from the target cluster.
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

/// Lists active Constraints instantiated for `template_name`.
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

/// Creates a Gatekeeper Constraint (`dryrun`, `warn`, or `deny`) in the target cluster.
async fn create_gatekeeper_constraint(
    State(state): State<AppState>,
    user: AuthUser,
    Path((cluster_id, template_name)): Path<(i64, String)>,
    Json(body): Json<Value>,
) -> AppResult<Json<Value>> {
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

/// Deletes a Gatekeeper Constraint by name from the target cluster.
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

pub fn router() -> Router<AppState> {
    Router::new()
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
            delete(delete_gatekeeper_template),
        )
        .route(
            "/api/clusters/{clusterId}/gatekeeper/constraint-templates/{templateName}/constraints",
            get(list_gatekeeper_constraints).post(create_gatekeeper_constraint),
        )
        .route(
            "/api/clusters/{clusterId}/gatekeeper/constraint-templates/{templateName}/constraints/{constraintName}",
            delete(delete_gatekeeper_constraint),
        )
}
