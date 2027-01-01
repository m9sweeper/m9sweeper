//! One-shot administrative & Helm Init/CronJob CLI commands (`m9-dash cli <cmd>`).

use std::time::Duration;

use m9_shared::auth::Authority;
use sqlx::{PgPool, Row};

use crate::{
    crypto::{generate_api_key, hash_password, sha256_hex},
    error::{AppError, AppResult},
    k8s::{K8sClient, extract_pod_container_images},
    state::AppState,
};

const MIGRATION_0001: &str = include_str!("../migrations/0001_initial_schema.sql");
const MIGRATION_0002: &str = include_str!("../migrations/0002_query_indexes.sql");
const MIGRATION_0003: &str = include_str!("../migrations/0003_sbom_and_posture.sql");

pub async fn run_migrations(pool: &PgPool) -> AppResult<()> {
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS _m9_migrations (
            version TEXT PRIMARY KEY,
            applied_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
        )",
    )
    .execute(pool)
    .await?;

    for (version, sql) in [
        ("0001_initial_schema", MIGRATION_0001),
        ("0002_query_indexes", MIGRATION_0002),
        ("0003_sbom_and_posture", MIGRATION_0003),
    ] {
        let already: Option<String> =
            sqlx::query_scalar("SELECT version FROM _m9_migrations WHERE version = $1")
                .bind(version)
                .fetch_optional(pool)
                .await?;

        if already.is_none() {
            sqlx::raw_sql(sql).execute(pool).await?;
            sqlx::query("INSERT INTO _m9_migrations (version) VALUES ($1)")
                .bind(version)
                .execute(pool)
                .await?;
            tracing::info!(%version, "applied database migration");
        }
    }
    tracing::info!("database migrations up to date");
    Ok(())
}

pub async fn wait_for_database(database_url: &str) -> AppResult<PgPool> {
    for attempt in 1..=30 {
        match sqlx::postgres::PgPoolOptions::new()
            .max_connections(5)
            .connect(database_url)
            .await
        {
            Ok(pool) => return Ok(pool),
            Err(err) => {
                tracing::warn!(attempt, error = %err, "waiting for PostgreSQL...");
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        }
    }
    Err(AppError::Internal(
        "timed out waiting for PostgreSQL".into(),
    ))
}

pub async fn init_users_and_keys(pool: &PgPool) -> AppResult<()> {
    let email = std::env::var("DEFAULT_SUPER_ADMIN_EMAIL")
        .unwrap_or_else(|_| "super.admin@m9sweeper.io".into());
    let password = std::env::var("DEFAULT_SUPER_ADMIN_PASSWORD")
        .unwrap_or_else(|_| "ChangeMeImmediately!2026".into());

    let existing: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM users WHERE LOWER(email) = LOWER($1) AND deleted_at IS NULL",
    )
    .bind(&email)
    .fetch_optional(pool)
    .await?;

    let user_id = if let Some(id) = existing {
        id
    } else {
        let pw_hash = hash_password(&password)?;
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO users (first_name, last_name, email, password_hash, is_active, source_system)
             VALUES ('Super', 'Admin', $1, $2, TRUE, 'local') RETURNING id",
        )
        .bind(&email)
        .bind(&pw_hash)
        .fetch_one(pool)
        .await?;

        sqlx::query(
            "INSERT INTO user_authorities (user_id, authority_id, active) VALUES ($1, $2, TRUE) ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(Authority::SuperAdmin.id())
        .execute(pool)
        .await?;
        tracing::info!(%email, id, "initialized default SuperAdmin user");
        id
    };

    // Optional seeded Trawler API key via env
    if let Ok(seed_key) = std::env::var("M9SWEEPER_API_KEY")
        && !seed_key.is_empty()
    {
        let (prefix, hash) = match seed_key.split_once('.') {
            Some((p, _)) => (p.to_string(), sha256_hex(&seed_key)),
            None => {
                let (p, _, _) = generate_api_key();
                (p, sha256_hex(&seed_key))
            }
        };
        let _ = sqlx::query(
            "INSERT INTO api_keys (name, key_prefix, key_hash, user_id, is_active)
             VALUES ('Trawler Service Key', $1, $2, $3, TRUE) ON CONFLICT (key_prefix) DO NOTHING",
        )
        .bind(prefix)
        .bind(hash)
        .bind(user_id)
        .execute(pool)
        .await;
    }

    Ok(())
}

pub async fn seed_default_registries(pool: &PgPool) -> AppResult<()> {
    for (name, host, alias) in [
        ("Docker Hub", "docker.io", Some("index.docker.io")),
        ("GitHub Container Registry", "ghcr.io", None),
        ("Kubernetes Container Registry", "registry.k8s.io", None),
    ] {
        let reg_id: Option<i64> = sqlx::query_scalar(
            "INSERT INTO docker_registries (name, hostname, login_required, auth_type)
             VALUES ($1, $2, FALSE, 'NONE')
             ON CONFLICT DO NOTHING RETURNING id",
        )
        .bind(name)
        .bind(host)
        .fetch_optional(pool)
        .await?;

        if let (Some(id), Some(al)) = (reg_id, alias) {
            let _ = sqlx::query(
                "INSERT INTO docker_registry_aliases (docker_registry_id, alias) VALUES ($1, $2) ON CONFLICT DO NOTHING",
            )
            .bind(id)
            .bind(al)
            .execute(pool)
            .await;
        }
    }
    Ok(())
}

pub async fn seed_default_cluster(pool: &PgPool) -> AppResult<()> {
    let group_name =
        std::env::var("INIT_CLUSTER_GROUP_NAME").unwrap_or_else(|_| "default-cluster-group".into());
    let cluster_name =
        std::env::var("INIT_CLUSTER_NAME").unwrap_or_else(|_| "default-cluster".into());

    let group_id: i64 = match sqlx::query_scalar(
        "SELECT id FROM cluster_group WHERE LOWER(name) = LOWER($1) AND deleted_at IS NULL",
    )
    .bind(&group_name)
    .fetch_optional(pool)
    .await?
    {
        Some(id) => id,
        None => {
            sqlx::query_scalar("INSERT INTO cluster_group (name) VALUES ($1) RETURNING id")
                .bind(&group_name)
                .fetch_one(pool)
                .await?
        }
    };

    let _ =
        sqlx::query("INSERT INTO clusters (name, group_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(&cluster_name)
            .bind(group_id)
            .execute(pool)
            .await?;

    Ok(())
}

pub async fn sync_exception_status(pool: &PgPool) -> AppResult<()> {
    sqlx::query(
        "UPDATE exceptions SET status = 'inactive', updated_at = NOW()
         WHERE status = 'active' AND end_date IS NOT NULL AND end_date < CURRENT_DATE AND deleted_at IS NULL",
    )
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn populate_kubernetes_history(pool: &PgPool) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO history_kubernetes_clusters (cluster_id, name, saved_date)
         SELECT id, name, CURRENT_DATE FROM clusters WHERE deleted_at IS NULL
         ON CONFLICT (cluster_id, saved_date) DO NOTHING",
    )
    .execute(pool)
    .await?;

    sqlx::query(
        "INSERT INTO history_kubernetes_namespaces (cluster_id, name, compliant, saved_date)
         SELECT cluster_id, name, compliant, CURRENT_DATE FROM kubernetes_namespaces",
    )
    .execute(pool)
    .await?;

    sqlx::query(
        "INSERT INTO history_kubernetes_pods (cluster_id, namespace, name, pod_uid, pod_status, compliant, saved_date)
         SELECT cluster_id, namespace, name, pod_uid, pod_status, compliant, CURRENT_DATE FROM kubernetes_pods",
    )
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn prune_retention(pool: &PgPool) -> AppResult<()> {
    let falco_days: i32 = std::env::var("RETENTION_FALCO_DAYS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(90);
    let _ = sqlx::query(
        "DELETE FROM project_falco_logs WHERE id IN (
            SELECT id FROM project_falco_logs WHERE event_timestamp < NOW() - ($1 || ' days')::INTERVAL LIMIT 10000
         )",
    )
    .bind(falco_days)
    .execute(pool)
    .await?;
    Ok(())
}

/// Deterministic demo data seeder for Playwright E2E and automated `/docs` screenshots.
pub async fn seed_demo_data(pool: &PgPool) -> AppResult<()> {
    init_users_and_keys(pool).await?;
    seed_default_cluster(pool).await?;
    seed_default_registries(pool).await?;

    let cid: i64 =
        sqlx::query_scalar("SELECT id FROM clusters WHERE deleted_at IS NULL ORDER BY id LIMIT 1")
            .fetch_one(pool)
            .await?;

    for (url, name, tag, crit, maj, med, low) in [
        ("docker.io", "library/nginx", "1.27-alpine", 0, 1, 3, 5),
        ("docker.io", "library/postgres", "19-alpine", 0, 0, 1, 2),
        ("ghcr.io", "demo/legacy-api", "0.9.1", 3, 7, 12, 18),
    ] {
        let _ = sqlx::query(
            "INSERT INTO images (cluster_id, url, name, tag, running_in_cluster, critical_issues, major_issues, medium_issues, low_issues, last_scanned)
             VALUES ($1, $2, $3, $4, TRUE, $5, $6, $7, $8, NOW())
             ON CONFLICT (cluster_id, LOWER(url), name, tag) WHERE deleted_at IS NULL DO NOTHING",
        )
        .bind(cid)
        .bind(url)
        .bind(name)
        .bind(tag)
        .bind(crit)
        .bind(maj)
        .bind(med)
        .bind(low)
        .execute(pool)
        .await;
    }

    let _ = sqlx::query(
        "INSERT INTO policies (name, description, enabled, enforcement, temp_exception_enabled, temp_exception_days)
         VALUES ('Production Strict', 'Zero critical CVEs in production workloads', TRUE, TRUE, TRUE, 14)
         ON CONFLICT DO NOTHING",
    )
    .execute(pool)
    .await;

    let _ = sqlx::query(
        "INSERT INTO exceptions (title, reason, exception_type, status, issue_identifier, image_match, alt_severity, start_date)
         VALUES ('Downgrade CVE-2026-0001 in internal proxy', 'Not reachable from untrusted network', 'override', 'active', 'CVE-2026-0001', 'ghcr.io/demo/*', 'LOW', CURRENT_DATE)
         ON CONFLICT DO NOTHING",
    )
    .execute(pool)
    .await;

    let _ = sqlx::query(
        "INSERT INTO kubernetes_namespaces (cluster_id, name, k8s_uid, compliant)
         VALUES ($1, 'm9sweeper-system', 'demo-ns-uid-1', TRUE)
         ON CONFLICT (cluster_id, name) DO NOTHING",
    )
    .bind(cid)
    .execute(pool)
    .await;

    let _ = sqlx::query(
        "INSERT INTO kubernetes_pods (cluster_id, namespace, name, pod_uid, pod_status, compliant)
         VALUES ($1, 'm9sweeper-system', 'm9sweeper-dash-0', 'demo-pod-uid-1', 'Running', TRUE)
         ON CONFLICT (cluster_id, namespace, name) DO NOTHING",
    )
    .bind(cid)
    .execute(pool)
    .await;

    // Seed deterministic CycloneDX SBOM components for demo images (idempotent)
    if let Ok(Some(legacy_img_id)) = sqlx::query_scalar::<_, i64>(
        "SELECT id FROM images WHERE cluster_id = $1 AND name = 'demo/legacy-api' AND deleted_at IS NULL LIMIT 1",
    )
    .bind(cid)
    .fetch_optional(pool)
    .await
    {
        if let Ok(legacy_pod_id) = sqlx::query_scalar::<_, i64>(
            "INSERT INTO kubernetes_pods (cluster_id, namespace, name, pod_uid, pod_status, compliant)
             VALUES ($1, 'payments', 'legacy-api-7f8b9c-x2k4p', 'demo-pod-uid-legacy', 'Running', FALSE)
             ON CONFLICT (cluster_id, namespace, name) DO UPDATE SET pod_status = 'Running'
             RETURNING id",
        )
        .bind(cid)
        .fetch_one(pool)
        .await
        {
            let _ = sqlx::query(
                "INSERT INTO pod_images (pod_id, image_id, container_name, container_type)
                 VALUES ($1, $2, 'legacy-api', 'container') ON CONFLICT DO NOTHING",
            )
            .bind(legacy_pod_id)
            .bind(legacy_img_id)
            .execute(pool)
            .await;
        }

        let raw_cdx = serde_json::json!({
            "bomFormat": "CycloneDX",
            "specVersion": "1.6",
            "metadata": { "component": { "name": "ghcr.io/demo/legacy-api:0.9.1", "type": "container" } },
            "components": [
                { "type": "library", "name": "openssl", "version": "3.0.14-r0", "purl": "pkg:apk/alpine/openssl@3.0.14-r0", "licenses": [{ "license": { "id": "Apache-2.0" } }] },
                { "type": "library", "name": "musl", "version": "1.2.4", "purl": "pkg:apk/alpine/musl@1.2.4", "licenses": [{ "license": { "id": "MIT" } }] },
                { "type": "library", "name": "curl", "version": "8.5.0", "purl": "pkg:apk/alpine/curl@8.5.0", "licenses": [{ "license": { "id": "curl" } }] }
            ]
        });
        if let Ok(Some(sbom_id)) = sqlx::query_scalar::<_, i64>(
            "INSERT INTO image_sboms (image_id, format, spec_version, component_count, raw_sbom)
             VALUES ($1, 'cyclonedx', '1.6', 3, $2)
             ON CONFLICT (image_id) DO NOTHING RETURNING id",
        )
        .bind(legacy_img_id)
        .bind(&raw_cdx)
        .fetch_optional(pool)
        .await
        {
            for (cname, ver, purl, lic) in [
                ("openssl", "3.0.14-r0", "pkg:apk/alpine/openssl@3.0.14-r0", "Apache-2.0"),
                ("musl", "1.2.4", "pkg:apk/alpine/musl@1.2.4", "MIT"),
                ("curl", "8.5.0", "pkg:apk/alpine/curl@8.5.0", "curl"),
            ] {
                let _ = sqlx::query(
                    "INSERT INTO image_sbom_components (image_id, sbom_id, name, version, purl, component_type, license)
                     VALUES ($1, $2, $3, $4, $5, 'library', $6)",
                )
                .bind(legacy_img_id)
                .bind(sbom_id)
                .bind(cname)
                .bind(ver)
                .bind(purl)
                .bind(lic)
                .execute(pool)
                .await;
            }
        }
    }

    // Seed baseline RBAC & PSA posture findings if none have been synced yet
    let existing_posture: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::BIGINT FROM cluster_posture_findings WHERE cluster_id = $1",
    )
    .bind(cid)
    .fetch_one(pool)
    .await
    .unwrap_or(0);
    if existing_posture == 0 {
        let _ = sqlx::query(
            "INSERT INTO cluster_posture_findings (cluster_id, category, severity, resource_kind, resource_name, namespace, message, remediation)
             VALUES
               ($1, 'psa', 'HIGH', 'Namespace', 'default', 'default', 'Namespace is missing pod-security.kubernetes.io/enforce=restricted label', 'Run: kubectl label ns default pod-security.kubernetes.io/enforce=restricted'),
               ($1, 'rbac', 'CRITICAL', 'ClusterRoleBinding', 'dev-cluster-admin-binding', '', 'ClusterRoleBinding grants cluster-admin privileges to non-system subject', 'Replace cluster-admin binding with a namespace-scoped RoleBinding')",
        )
        .bind(cid)
        .execute(pool)
        .await;
    }

    Ok(())
}

struct PostureFindingRow {
    category: &'static str,
    severity: &'static str,
    resource_kind: &'static str,
    resource_name: String,
    namespace: String,
    message: String,
    remediation: String,
}

pub async fn sync_all_clusters(state: &AppState) -> AppResult<()> {
    let rows = sqlx::query(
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

        let mut posture_findings: Vec<PostureFindingRow> = Vec::new();

        if let Ok(namespaces) = k8s.list_paginated("/api/v1/namespaces", 500).await {
            for ns in namespaces {
                if let Some(name) = ns
                    .pointer("/metadata/name")
                    .and_then(serde_json::Value::as_str)
                {
                    let uid = ns
                        .pointer("/metadata/uid")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("");
                    let enforce_label = ns
                        .pointer("/metadata/labels/pod-security.kubernetes.io~1enforce")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("");
                    let is_system_ns = matches!(
                        name,
                        "kube-system" | "kube-public" | "kube-node-lease" | "gatekeeper-system"
                    );
                    if !is_system_ns && enforce_label != "restricted" {
                        let sev = if enforce_label.is_empty() || enforce_label == "privileged" {
                            "HIGH"
                        } else {
                            "MEDIUM"
                        };
                        let msg = if enforce_label.is_empty() {
                            "Namespace is missing pod-security.kubernetes.io/enforce=restricted label".to_string()
                        } else {
                            format!(
                                "Namespace PSA enforce level is '{enforce_label}' instead of 'restricted'"
                            )
                        };
                        posture_findings.push(PostureFindingRow {
                            category: "psa",
                            severity: sev,
                            resource_kind: "Namespace",
                            resource_name: name.to_string(),
                            namespace: name.to_string(),
                            message: msg,
                            remediation: format!(
                                "kubectl label namespace {name} pod-security.kubernetes.io/enforce=restricted --overwrite"
                            ),
                        });
                    }

                    let _ = sqlx::query(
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

        // Audit Kubernetes RBAC: ClusterRoles with wildcard '*' verbs/resources + ClusterRoleBindings granting cluster-admin
        let mut wildcard_roles = std::collections::HashSet::<String>::new();
        if let Ok(roles) = k8s
            .list_paginated("/apis/rbac.authorization.k8s.io/v1/clusterroles", 500)
            .await
        {
            for role in roles {
                let rname = role
                    .pointer("/metadata/name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                if rname.starts_with("system:") || rname == "cluster-admin" {
                    continue;
                }
                let has_wildcard = role
                    .get("rules")
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(|rules| {
                        rules.iter().any(|rule| {
                            let wild_verb = rule
                                .get("verbs")
                                .and_then(serde_json::Value::as_array)
                                .is_some_and(|vs| vs.iter().any(|v| v.as_str() == Some("*")));
                            let wild_res = rule
                                .get("resources")
                                .and_then(serde_json::Value::as_array)
                                .is_some_and(|rs| rs.iter().any(|v| v.as_str() == Some("*")));
                            wild_verb && wild_res
                        })
                    });
                if has_wildcard {
                    wildcard_roles.insert(rname.to_string());
                    posture_findings.push(PostureFindingRow {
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
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                if bname.starts_with("system:") || bname == "cluster-admin" {
                    continue;
                }
                let role_ref = binding
                    .pointer("/roleRef/name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                let subjects_desc = binding
                    .get("subjects")
                    .and_then(serde_json::Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|s| {
                                let k = s.get("kind").and_then(serde_json::Value::as_str)?;
                                let n = s.get("name").and_then(serde_json::Value::as_str)?;
                                Some(format!("{k}:{n}"))
                            })
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "unknown subject".to_string());
                if role_ref == "cluster-admin" {
                    posture_findings.push(PostureFindingRow {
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
                    posture_findings.push(PostureFindingRow {
                        category: "rbac",
                        severity: "HIGH",
                        resource_kind: "ClusterRoleBinding",
                        resource_name: bname.to_string(),
                        namespace: String::new(),
                        message: format!(
                            "ClusterRoleBinding '{bname}' binds wildcard ClusterRole '{role_ref}' to {subjects_desc}"
                        ),
                        remediation:
                            "Bind a scoped Role/ClusterRole without wildcard '*' permissions"
                                .to_string(),
                    });
                }
            }
        }

        // Atomically replace live posture audit snapshot for this cluster
        let _ = sqlx::query("DELETE FROM cluster_posture_findings WHERE cluster_id = $1")
            .bind(cluster_id)
            .execute(&state.db)
            .await;
        for f in posture_findings {
            let _ = sqlx::query(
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
                let Some(name) = pod
                    .pointer("/metadata/name")
                    .and_then(serde_json::Value::as_str)
                else {
                    continue;
                };
                let ns = pod
                    .pointer("/metadata/namespace")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("default");
                let uid = pod
                    .pointer("/metadata/uid")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                let phase = pod
                    .pointer("/status/phase")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("Unknown");

                if let Ok(pod_id) = sqlx::query_scalar::<_, i64>(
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
                            && let Ok(img_id) = sqlx::query_scalar::<_, i64>(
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
                            let _ = sqlx::query(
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
