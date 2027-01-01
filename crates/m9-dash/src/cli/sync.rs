//! Live Kubernetes cluster synchronization (`m9-dash cli cluster:sync`) and
//! RBAC / Pod Security Admission (PSA) posture auditing.

use std::collections::HashSet;

use crate::db::Row;
use serde_json::Value;

use crate::{
    error::AppResult,
    k8s::{K8sClient, extract_pod_container_images},
    state::AppState,
};

/// Normalized RBAC or Pod Security Admission finding collected during cluster sync.
struct PostureFindingRow {
    category: &'static str,
    severity: &'static str,
    resource_kind: &'static str,
    resource_name: String,
    namespace: String,
    message: String,
    remediation: String,
}

/// Audits a namespace's `pod-security.kubernetes.io/enforce` label, ignoring Kubernetes system namespaces.
fn audit_namespace_psa(ns: &Value, name: &str) -> Option<PostureFindingRow> {
    let is_system_ns = matches!(
        name,
        "kube-system" | "kube-public" | "kube-node-lease" | "gatekeeper-system"
    );
    if is_system_ns {
        return None;
    }
    let enforce_label = ns
        .pointer("/metadata/labels/pod-security.kubernetes.io~1enforce")
        .and_then(Value::as_str)
        .unwrap_or("");
    if enforce_label == "restricted" {
        return None;
    }
    let severity = if enforce_label.is_empty() || enforce_label == "privileged" {
        "HIGH"
    } else {
        "MEDIUM"
    };
    let message = if enforce_label.is_empty() {
        "Namespace is missing pod-security.kubernetes.io/enforce=restricted label".to_string()
    } else {
        format!("Namespace PSA enforce level is '{enforce_label}' instead of 'restricted'")
    };
    Some(PostureFindingRow {
        category: "psa",
        severity,
        resource_kind: "Namespace",
        resource_name: name.to_string(),
        namespace: name.to_string(),
        message,
        remediation: format!(
            "kubectl label namespace {name} pod-security.kubernetes.io/enforce=restricted --overwrite"
        ),
    })
}

/// Audits live `ClusterRole` and `ClusterRoleBinding` objects for wildcard (`*`) and `cluster-admin` grants.
async fn audit_cluster_rbac(k8s: &K8sClient) -> Vec<PostureFindingRow> {
    let mut findings = Vec::new();
    let mut wildcard_roles = HashSet::<String>::new();

    if let Ok(roles) = k8s
        .list_paginated("/apis/rbac.authorization.k8s.io/v1/clusterroles", 500)
        .await
    {
        for role in roles {
            let rname = role
                .pointer("/metadata/name")
                .and_then(Value::as_str)
                .unwrap_or("");
            if rname.starts_with("system:") || rname == "cluster-admin" {
                continue;
            }
            let has_wildcard = role
                .get("rules")
                .and_then(Value::as_array)
                .is_some_and(|rules| {
                    rules.iter().any(|rule| {
                        let wild_verb = rule
                            .get("verbs")
                            .and_then(Value::as_array)
                            .is_some_and(|vs| vs.iter().any(|v| v.as_str() == Some("*")));
                        let wild_res = rule
                            .get("resources")
                            .and_then(Value::as_array)
                            .is_some_and(|rs| rs.iter().any(|v| v.as_str() == Some("*")));
                        wild_verb && wild_res
                    })
                });
            if has_wildcard {
                wildcard_roles.insert(rname.to_string());
                findings.push(PostureFindingRow {
                    category: "rbac",
                    severity: "HIGH",
                    resource_kind: "ClusterRole",
                    resource_name: rname.to_string(),
                    namespace: String::new(),
                    message: format!(
                        "ClusterRole '{rname}' grants wildcard '*' verbs on '*' resources"
                    ),
                    remediation:
                        "Restrict rules to explicit API groups, resources, and least-privilege verbs"
                            .to_string(),
                });
            }
        }
    }

    if let Ok(bindings) = k8s
        .list_paginated(
            "/apis/rbac.authorization.k8s.io/v1/clusterrolebindings",
            500,
        )
        .await
    {
        for binding in bindings {
            let bname = binding
                .pointer("/metadata/name")
                .and_then(Value::as_str)
                .unwrap_or("");
            if bname.starts_with("system:") || bname == "cluster-admin" {
                continue;
            }
            let role_ref = binding
                .pointer("/roleRef/name")
                .and_then(Value::as_str)
                .unwrap_or("");
            let subjects_desc = binding
                .get("subjects")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|s| {
                            let k = s.get("kind").and_then(Value::as_str)?;
                            let n = s.get("name").and_then(Value::as_str)?;
                            Some(format!("{k}:{n}"))
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "unknown subject".to_string());

            if role_ref == "cluster-admin" {
                findings.push(PostureFindingRow {
                    category: "rbac",
                    severity: "CRITICAL",
                    resource_kind: "ClusterRoleBinding",
                    resource_name: bname.to_string(),
                    namespace: String::new(),
                    message: format!(
                        "ClusterRoleBinding '{bname}' grants cluster-admin to {subjects_desc}"
                    ),
                    remediation: "Replace with a least-privilege namespace-scoped RoleBinding"
                        .to_string(),
                });
            } else if wildcard_roles.contains(role_ref) {
                findings.push(PostureFindingRow {
                    category: "rbac",
                    severity: "HIGH",
                    resource_kind: "ClusterRoleBinding",
                    resource_name: bname.to_string(),
                    namespace: String::new(),
                    message: format!(
                        "ClusterRoleBinding '{bname}' binds wildcard ClusterRole '{role_ref}' to {subjects_desc}"
                    ),
                    remediation: "Bind a scoped Role/ClusterRole without wildcard '*' permissions"
                        .to_string(),
                });
            }
        }
    }

    findings
}

/// Synchronizes namespaces, pods, running container images (`containers`, `initContainers`,
/// `ephemeralContainers`), and RBAC/PSA posture findings for every active cluster.
pub async fn sync_all_clusters(state: &AppState) -> AppResult<()> {
    let rows = crate::db::query(
        "SELECT id, name, kube_config_encrypted FROM clusters WHERE deleted_at IS NULL",
    )
    .fetch_all(&state.db)
    .await?;

    for row in rows {
        let cluster_id: i64 = row.try_get("id")?;
        let enc: Option<String> = row.try_get("kube_config_encrypted")?;
        let client = match enc {
            Some(ref cipher) if !cipher.is_empty() => {
                let yaml = state.crypto.decrypt(cipher)?;
                K8sClient::from_kubeconfig_yaml(&yaml)
            }
            _ => K8sClient::from_in_cluster(),
        };
        let Ok(k8s) = client else {
            continue;
        };

        let mut posture_findings = Vec::new();

        if let Ok(namespaces) = k8s.list_paginated("/api/v1/namespaces", 500).await {
            for ns in namespaces {
                if let Some(name) = ns.pointer("/metadata/name").and_then(Value::as_str) {
                    let uid = ns
                        .pointer("/metadata/uid")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if let Some(f) = audit_namespace_psa(&ns, name) {
                        posture_findings.push(f);
                    }
                    let _ = crate::db::query(
                        "INSERT INTO kubernetes_namespaces (cluster_id, name, k8s_uid, compliant, updated_at)
                         VALUES ($1, $2, $3, TRUE, NOW())
                         ON CONFLICT (cluster_id, name) DO UPDATE SET k8s_uid = EXCLUDED.k8s_uid, updated_at = NOW()",
                    )
                    .bind(cluster_id)
                    .bind(name)
                    .bind(uid)
                    .execute(&state.db)
                    .await;
                }
            }
        }

        posture_findings.extend(audit_cluster_rbac(&k8s).await);

        // Replace live posture audit snapshot for this cluster
        let _ = crate::db::query("DELETE FROM cluster_posture_findings WHERE cluster_id = $1")
            .bind(cluster_id)
            .execute(&state.db)
            .await;
        for f in posture_findings {
            let _ = crate::db::query(
                "INSERT INTO cluster_posture_findings
                    (cluster_id, category, severity, resource_kind, resource_name, namespace, message, remediation)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            )
            .bind(cluster_id)
            .bind(f.category)
            .bind(f.severity)
            .bind(f.resource_kind)
            .bind(f.resource_name)
            .bind(f.namespace)
            .bind(f.message)
            .bind(f.remediation)
            .execute(&state.db)
            .await;
        }

        if let Ok(pods) = k8s.list_paginated("/api/v1/pods", 500).await {
            for pod in pods {
                let Some(name) = pod.pointer("/metadata/name").and_then(Value::as_str) else {
                    continue;
                };
                let ns = pod
                    .pointer("/metadata/namespace")
                    .and_then(Value::as_str)
                    .unwrap_or("default");
                let uid = pod
                    .pointer("/metadata/uid")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let phase = pod
                    .pointer("/status/phase")
                    .and_then(Value::as_str)
                    .unwrap_or("Unknown");

                if let Ok(pod_id) = crate::db::query_scalar::<_, i64>(
                    "INSERT INTO kubernetes_pods (cluster_id, namespace, name, pod_uid, pod_status, updated_at)
                     VALUES ($1, $2, $3, $4, $5, NOW())
                     ON CONFLICT (cluster_id, namespace, name)
                     DO UPDATE SET pod_uid = EXCLUDED.pod_uid, pod_status = EXCLUDED.pod_status, updated_at = NOW()
                     RETURNING id",
                )
                .bind(cluster_id)
                .bind(ns)
                .bind(name)
                .bind(uid)
                .bind(phase)
                .fetch_one(&state.db)
                .await
                {
                    for (cname, ctype, raw_img) in extract_pod_container_images(&pod) {
                        if let Ok(parsed) = m9_shared::image_ref::ImageRef::parse(&raw_img)
                            && let Ok(img_id) = crate::db::query_scalar::<_, i64>(
                                "INSERT INTO images (cluster_id, url, name, tag, running_in_cluster, updated_at)
                                 VALUES ($1, $2, $3, $4, TRUE, NOW())
                                 ON CONFLICT (cluster_id, LOWER(url), name, tag) WHERE deleted_at IS NULL
                                 DO UPDATE SET running_in_cluster = TRUE, updated_at = NOW()
                                 RETURNING id",
                            )
                            .bind(cluster_id)
                            .bind(&parsed.host)
                            .bind(&parsed.name)
                            .bind(&parsed.tag)
                            .fetch_one(&state.db)
                            .await
                        {
                            let _ = crate::db::query(
                                "INSERT INTO pod_images (pod_id, image_id, container_name, container_type)
                                 VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
                            )
                            .bind(pod_id)
                            .bind(img_id)
                            .bind(cname)
                            .bind(ctype)
                            .execute(&state.db)
                            .await;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}
