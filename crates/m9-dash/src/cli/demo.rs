//! Deterministic demo dataset seeder (`m9-dash cli demo:seed`) for local development,
//! Playwright E2E testing, and documentation previews.

use crate::db::PgPool;

use super::bootstrap::{init_users_and_keys, seed_default_cluster, seed_default_registries};
use crate::error::AppResult;

/// Idempotently populates demo images, pods, CycloneDX SBOMs (`openssl 3.0.14-r0`),
/// policies, exceptions, and baseline RBAC/PSA posture findings.
pub async fn seed_demo_data(pool: &PgPool) -> AppResult<()> {
    init_users_and_keys(pool).await?;
    seed_default_cluster(pool).await?;
    seed_default_registries(pool).await?;

    let cid: i64 = crate::db::query_scalar(
        "SELECT id FROM clusters WHERE deleted_at IS NULL ORDER BY id LIMIT 1",
    )
    .fetch_one(pool)
    .await?;

    for (url, name, tag, crit, maj, med, low) in [
        ("docker.io", "library/nginx", "1.27-alpine", 0, 1, 3, 5),
        ("docker.io", "library/postgres", "19-alpine", 0, 0, 1, 2),
        ("ghcr.io", "demo/legacy-api", "0.9.1", 3, 7, 12, 18),
    ] {
        let _ = crate::db::query(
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

    let _ = crate::db::query(
        "INSERT INTO policies (name, description, enabled, enforcement, temp_exception_enabled, temp_exception_days)
         VALUES ('Production Strict', 'Zero critical CVEs in production workloads', TRUE, TRUE, TRUE, 14)
         ON CONFLICT DO NOTHING",
    )
    .execute(pool)
    .await;

    let _ = crate::db::query(
        "INSERT INTO exceptions (title, reason, exception_type, status, issue_identifier, image_match, alt_severity, start_date)
         VALUES ('Downgrade CVE-2026-0001 in internal proxy', 'Not reachable from untrusted network', 'override', 'active', 'CVE-2026-0001', 'ghcr.io/demo/*', 'LOW', CURRENT_DATE)
         ON CONFLICT DO NOTHING",
    )
    .execute(pool)
    .await;

    let _ = crate::db::query(
        "INSERT INTO kubernetes_namespaces (cluster_id, name, k8s_uid, compliant)
         VALUES ($1, 'm9sweeper-system', 'demo-ns-uid-1', TRUE)
         ON CONFLICT (cluster_id, name) DO NOTHING",
    )
    .bind(cid)
    .execute(pool)
    .await;

    let _ = crate::db::query(
        "INSERT INTO kubernetes_pods (cluster_id, namespace, name, pod_uid, pod_status, compliant)
         VALUES ($1, 'm9sweeper-system', 'm9sweeper-dash-0', 'demo-pod-uid-1', 'Running', TRUE)
         ON CONFLICT (cluster_id, namespace, name) DO NOTHING",
    )
    .bind(cid)
    .execute(pool)
    .await;

    // Seed deterministic CycloneDX SBOM components and pod mapping for demo/legacy-api:0.9.1
    if let Ok(Some(legacy_img_id)) = crate::db::query_scalar::<_, i64>(
        "SELECT id FROM images WHERE cluster_id = $1 AND name = 'demo/legacy-api' AND deleted_at IS NULL LIMIT 1",
    )
    .bind(cid)
    .fetch_optional(pool)
    .await
    {
        if let Ok(legacy_pod_id) = crate::db::query_scalar::<_, i64>(
            "INSERT INTO kubernetes_pods (cluster_id, namespace, name, pod_uid, pod_status, compliant)
             VALUES ($1, 'payments', 'legacy-api-7f8b9c-x2k4p', 'demo-pod-uid-legacy', 'Running', FALSE)
             ON CONFLICT (cluster_id, namespace, name) DO UPDATE SET pod_status = 'Running'
             RETURNING id",
        )
        .bind(cid)
        .fetch_one(pool)
        .await
        {
            let _ = crate::db::query(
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
        if let Ok(Some(sbom_id)) = crate::db::query_scalar::<_, i64>(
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
                (
                    "openssl",
                    "3.0.14-r0",
                    "pkg:apk/alpine/openssl@3.0.14-r0",
                    "Apache-2.0",
                ),
                ("musl", "1.2.4", "pkg:apk/alpine/musl@1.2.4", "MIT"),
                ("curl", "8.5.0", "pkg:apk/alpine/curl@8.5.0", "curl"),
            ] {
                let _ = crate::db::query(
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

    // Seed baseline RBAC & PSA posture findings if no live cluster:sync has populated them yet
    let existing_posture: i64 = crate::db::query_scalar(
        "SELECT COUNT(*)::BIGINT FROM cluster_posture_findings WHERE cluster_id = $1",
    )
    .bind(cid)
    .fetch_one(pool)
    .await
    .unwrap_or(0);
    if existing_posture == 0 {
        let _ = crate::db::query(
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
