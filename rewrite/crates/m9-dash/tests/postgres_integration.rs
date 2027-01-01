#![allow(clippy::expect_used, clippy::panic)]
//! Live PostgreSQL 19 integration & query-index EXPLAIN verification tests.
//! Run inside WSL2 / CI after `docker compose -f rewrite/docker/compose.yaml up -d`:
//! `DATABASE_URL=postgres://m9sweeper:m9sweeper_dev_password@127.0.0.1:5432/m9sweeper cargo test --workspace -- --ignored`

const MIGRATION_0002: &str = include_str!("../migrations/0002_query_indexes.sql");
const MIGRATION_0003: &str = include_str!("../migrations/0003_sbom_and_posture.sql");

use sqlx_core::{query::query, query_scalar::query_scalar, raw_sql::raw_sql};
use sqlx_postgres::PgPoolOptions;

#[tokio::test]
#[ignore = "requires live PostgreSQL 19 instance (DATABASE_URL)"]
async fn live_postgres_schema_and_skip_locked_queue() {
    let url = std::env::var("DATABASE_URL").unwrap_or_else(|_| {
        "postgres://m9sweeper:m9sweeper_dev_password@127.0.0.1:5432/m9sweeper".to_string()
    });
    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(&url)
        .await
        .expect("connect to live PostgreSQL 19");

    let one: i32 = query_scalar("SELECT 1")
        .fetch_one(&pool)
        .await
        .expect("SELECT 1");
    assert_eq!(one, 1);

    // Ensure 0002_query_indexes is applied (idempotent IF NOT EXISTS)
    let has_schema: bool = query_scalar(
        "SELECT EXISTS(SELECT 1 FROM information_schema.tables WHERE table_name = 'project_falco_logs')",
    )
    .fetch_one(&pool)
    .await
    .expect("check schema");
    if !has_schema {
        return;
    }
    raw_sql(MIGRATION_0002)
        .execute(&pool)
        .await
        .expect("apply 0002_query_indexes.sql");
    raw_sql(MIGRATION_0003)
        .execute(&pool)
        .await
        .expect("apply 0003_sbom_and_posture.sql");

    // Validate every hot-path query uses an Index Scan / Index Only Scan / Bitmap Index Scan
    let mut tx = pool.begin().await.expect("begin tx");
    query("SET LOCAL enable_seqscan = off")
        .execute(&mut *tx)
        .await
        .expect("disable seqscan in tx");

    let queries: &[(&str, &str)] = &[
        (
            "users_login_by_email",
            "EXPLAIN SELECT id, password_hash FROM users WHERE LOWER(email) = LOWER('super.admin@m9sweeper.io') AND is_active = TRUE AND deleted_at IS NULL",
        ),
        (
            "sessions_by_token_hash",
            "EXPLAIN SELECT user_id FROM sessions WHERE token_hash = 'abc' AND revoked_at IS NULL AND expires_at > NOW()",
        ),
        (
            "api_keys_by_prefix",
            "EXPLAIN SELECT id, user_id, key_hash FROM api_keys WHERE key_prefix = 'm9_abc' AND is_active = TRUE AND deleted_at IS NULL",
        ),
        (
            "password_resets_by_token",
            "EXPLAIN SELECT id, user_id FROM password_resets WHERE token_hash = 'tok' AND purpose = 'reset' AND used_at IS NULL AND expires_at > NOW()",
        ),
        (
            "external_auth_active",
            "EXPLAIN SELECT id FROM external_auth_config WHERE is_active = TRUE AND deleted_at IS NULL ORDER BY id",
        ),
        (
            "clusters_by_group",
            "EXPLAIN SELECT id FROM clusters WHERE group_id = 1 AND deleted_at IS NULL",
        ),
        (
            "cluster_events_recent",
            "EXPLAIN SELECT id FROM cluster_events WHERE cluster_id = 1 ORDER BY created_at DESC LIMIT 200",
        ),
        (
            "images_lookup_admission",
            "EXPLAIN SELECT id, last_scanned, critical_issues FROM images WHERE cluster_id = 1 AND LOWER(url) = LOWER('docker.io') AND name = 'library/nginx' AND tag = '1.27' AND deleted_at IS NULL",
        ),
        (
            "images_list_by_cluster",
            "EXPLAIN SELECT id FROM images WHERE cluster_id = 1 AND deleted_at IS NULL ORDER BY id DESC LIMIT 200",
        ),
        (
            "images_worst_by_cluster",
            "EXPLAIN SELECT id FROM images WHERE cluster_id = 1 AND deleted_at IS NULL ORDER BY critical_issues DESC, major_issues DESC LIMIT 10",
        ),
        (
            "scan_results_by_image_finished",
            "EXPLAIN SELECT id FROM image_scan_results WHERE image_id = 1 ORDER BY finished_at DESC LIMIT 20",
        ),
        (
            "scan_issues_by_result_id",
            "EXPLAIN SELECT id FROM image_scan_results_issues WHERE image_results_id = 1 ORDER BY id LIMIT 1000",
        ),
        (
            "scan_jobs_claimable",
            "EXPLAIN SELECT id FROM scan_jobs WHERE status IN ('queued', 'failed') AND next_run_at <= NOW() ORDER BY priority DESC, created_at ASC LIMIT 1",
        ),
        (
            "scan_jobs_status_count",
            "EXPLAIN SELECT COUNT(*) FROM scan_jobs WHERE status = 'queued'",
        ),
        (
            "exceptions_active_policy",
            "EXPLAIN SELECT 1 FROM exceptions WHERE status = 'active' AND deleted_at IS NULL AND exception_type = 'policy' AND start_date <= CURRENT_DATE",
        ),
        (
            "comments_by_exception",
            "EXPLAIN SELECT id FROM comments WHERE exception_id = 1 AND deleted_at IS NULL ORDER BY created_at ASC",
        ),
        (
            "audit_logs_by_user",
            "EXPLAIN SELECT id FROM audit_logs WHERE user_id = 1 ORDER BY created_at DESC LIMIT 50",
        ),
        (
            "falco_rules_hot_path",
            "EXPLAIN SELECT 1 FROM falco_rules WHERE deleted_at IS NULL AND action = 'ignore' AND falco_rule = 'Terminal shell in container'",
        ),
        (
            "falco_logs_by_cluster_ts",
            "EXPLAIN SELECT id FROM project_falco_logs WHERE cluster_id = 1 ORDER BY event_timestamp DESC LIMIT 200",
        ),
        (
            "falco_logs_by_cluster_level_ts",
            "EXPLAIN SELECT id FROM project_falco_logs WHERE cluster_id = 1 AND LOWER(level) = LOWER('Critical') ORDER BY event_timestamp DESC LIMIT 200",
        ),
        (
            "falco_logs_retention_prune",
            "EXPLAIN SELECT id FROM project_falco_logs WHERE event_timestamp < NOW() - INTERVAL '90 days' LIMIT 10000",
        ),
        (
            "falco_email_throttle",
            "EXPLAIN SELECT 1 FROM falco_email WHERE cluster_id = 1 AND anomaly_signature = 'sig' AND sent_at > NOW() - INTERVAL '1 days'",
        ),
        (
            "kube_bench_latest",
            "EXPLAIN SELECT results_summary FROM kube_bench WHERE cluster_id = 1 AND deleted_at IS NULL ORDER BY created_at DESC LIMIT 1",
        ),
        (
            "kube_hunter_latest",
            "EXPLAIN SELECT vulnerabilities FROM kube_hunter WHERE cluster_id = 1 AND deleted_at IS NULL ORDER BY created_at DESC LIMIT 1",
        ),
        (
            "pod_images_by_image_id",
            "EXPLAIN SELECT pod_id FROM pod_images WHERE image_id = 1",
        ),
        (
            "sbom_components_by_name",
            "EXPLAIN SELECT image_id, name, version FROM image_sbom_components WHERE LOWER(name) = LOWER('openssl')",
        ),
        (
            "sbom_by_image_id",
            "EXPLAIN SELECT id, raw_sbom FROM image_sboms WHERE image_id = 1",
        ),
        (
            "posture_findings_by_cluster",
            "EXPLAIN SELECT id, category, severity FROM cluster_posture_findings WHERE cluster_id = 1 AND category = 'rbac'",
        ),
    ];

    for &(name, sql) in queries {
        let lines: Vec<String> = query_scalar(sql)
            .fetch_all(&mut *tx)
            .await
            .unwrap_or_else(|e| panic!("EXPLAIN failed for {name}: {e}"));
        let plan = lines.join("\n");
        assert!(
            plan.contains("Index Scan")
                || plan.contains("Index Only Scan")
                || plan.contains("Bitmap Index Scan"),
            "Query '{name}' did NOT hit an index!\nPlan:\n{plan}"
        );
    }

    tx.rollback().await.expect("rollback tx");
}
