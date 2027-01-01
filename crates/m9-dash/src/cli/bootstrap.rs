//! Database bootstrap, idempotent SQL migrations, initial user/cluster/registry seeding,
//! and periodic maintenance jobs (`sync:exception-status`, `populate:kubernetes-history`, `retention:prune`).

use std::time::Duration;

use crate::db::PgPool;
use m9_shared::auth::Authority;

use crate::{
    crypto::{generate_api_key, hash_password, sha256_hex},
    error::{AppError, AppResult},
};

const MIGRATION_0001: &str = include_str!("../../migrations/0001_initial_schema.sql");
const MIGRATION_0002: &str = include_str!("../../migrations/0002_query_indexes.sql");
const MIGRATION_0003: &str = include_str!("../../migrations/0003_sbom_and_posture.sql");

/// Applies all embedded SQL migrations in order, recording each applied version in `_m9_migrations`.
pub async fn run_migrations(pool: &PgPool) -> AppResult<()> {
    crate::db::query(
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
            crate::db::query_scalar("SELECT version FROM _m9_migrations WHERE version = $1")
                .bind(version)
                .fetch_optional(pool)
                .await?;

        if already.is_none() {
            crate::db::raw_sql(sql).execute(pool).await?;
            crate::db::query("INSERT INTO _m9_migrations (version) VALUES ($1)")
                .bind(version)
                .execute(pool)
                .await?;
            tracing::info!(%version, "applied database migration");
        }
    }
    tracing::info!("database migrations up to date");
    Ok(())
}

/// Polls PostgreSQL for up to 60 seconds (30 × 2s) during pod/container startup.
pub async fn wait_for_database(database_url: &str) -> AppResult<PgPool> {
    for attempt in 1..=30 {
        match crate::db::postgres::PgPoolOptions::new()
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

/// Idempotently creates the default `SuperAdmin` account and optionally seeds `M9SWEEPER_API_KEY`.
pub async fn init_users_and_keys(pool: &PgPool) -> AppResult<()> {
    let email = std::env::var("DEFAULT_SUPER_ADMIN_EMAIL")
        .unwrap_or_else(|_| "super.admin@m9sweeper.io".into());
    let password = std::env::var("DEFAULT_SUPER_ADMIN_PASSWORD")
        .unwrap_or_else(|_| "ChangeMeImmediately!2026".into());

    let existing: Option<i64> = crate::db::query_scalar(
        "SELECT id FROM users WHERE LOWER(email) = LOWER($1) AND deleted_at IS NULL",
    )
    .bind(&email)
    .fetch_optional(pool)
    .await?;

    let user_id = if let Some(id) = existing {
        id
    } else {
        let pw_hash = hash_password(&password)?;
        let id: i64 = crate::db::query_scalar(
            "INSERT INTO users (first_name, last_name, email, password_hash, is_active, source_system)
             VALUES ('Super', 'Admin', $1, $2, TRUE, 'local') RETURNING id",
        )
        .bind(&email)
        .bind(&pw_hash)
        .fetch_one(pool)
        .await?;

        crate::db::query(
            "INSERT INTO user_authorities (user_id, authority_id, active) VALUES ($1, $2, TRUE) ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(Authority::SuperAdmin.id())
        .execute(pool)
        .await?;
        tracing::info!(%email, id, "initialized default SuperAdmin user");
        id
    };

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
        let _ = crate::db::query(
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

/// Idempotently seeds common public container registries (`docker.io`, `ghcr.io`, `registry.k8s.io`).
pub async fn seed_default_registries(pool: &PgPool) -> AppResult<()> {
    for (name, host, alias) in [
        ("Docker Hub", "docker.io", Some("index.docker.io")),
        ("GitHub Container Registry", "ghcr.io", None),
        ("Kubernetes Container Registry", "registry.k8s.io", None),
    ] {
        let reg_id: Option<i64> = crate::db::query_scalar(
            "INSERT INTO docker_registries (name, hostname, login_required, auth_type)
             VALUES ($1, $2, FALSE, 'NONE')
             ON CONFLICT DO NOTHING RETURNING id",
        )
        .bind(name)
        .bind(host)
        .fetch_optional(pool)
        .await?;

        if let (Some(id), Some(al)) = (reg_id, alias) {
            let _ = crate::db::query(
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

/// Idempotently creates the default cluster group and default cluster record.
pub async fn seed_default_cluster(pool: &PgPool) -> AppResult<()> {
    let group_name =
        std::env::var("INIT_CLUSTER_GROUP_NAME").unwrap_or_else(|_| "default-cluster-group".into());
    let cluster_name =
        std::env::var("INIT_CLUSTER_NAME").unwrap_or_else(|_| "default-cluster".into());

    let group_id: i64 = match crate::db::query_scalar(
        "SELECT id FROM cluster_group WHERE LOWER(name) = LOWER($1) AND deleted_at IS NULL",
    )
    .bind(&group_name)
    .fetch_optional(pool)
    .await?
    {
        Some(id) => id,
        None => {
            crate::db::query_scalar("INSERT INTO cluster_group (name) VALUES ($1) RETURNING id")
                .bind(&group_name)
                .fetch_one(pool)
                .await?
        }
    };

    let _ = crate::db::query(
        "INSERT INTO clusters (name, group_id) VALUES ($1, $2) ON CONFLICT DO NOTHING",
    )
    .bind(&cluster_name)
    .bind(group_id)
    .execute(pool)
    .await?;

    Ok(())
}

/// Transitions expired `active` exceptions (`end_date < CURRENT_DATE`) to `inactive`.
pub async fn sync_exception_status(pool: &PgPool) -> AppResult<()> {
    crate::db::query(
        "UPDATE exceptions SET status = 'inactive', updated_at = NOW()
         WHERE status = 'active' AND end_date IS NOT NULL AND end_date < CURRENT_DATE AND deleted_at IS NULL",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Snapshots current cluster, namespace, and pod state into daily `history_kubernetes_*` tables.
pub async fn populate_kubernetes_history(pool: &PgPool) -> AppResult<()> {
    crate::db::query(
        "INSERT INTO history_kubernetes_clusters (cluster_id, name, saved_date)
         SELECT id, name, CURRENT_DATE FROM clusters WHERE deleted_at IS NULL
         ON CONFLICT (cluster_id, saved_date) DO NOTHING",
    )
    .execute(pool)
    .await?;

    crate::db::query(
        "INSERT INTO history_kubernetes_namespaces (cluster_id, name, compliant, saved_date)
         SELECT cluster_id, name, compliant, CURRENT_DATE FROM kubernetes_namespaces",
    )
    .execute(pool)
    .await?;

    crate::db::query(
        "INSERT INTO history_kubernetes_pods (cluster_id, namespace, name, pod_uid, pod_status, compliant, saved_date)
         SELECT cluster_id, namespace, name, pod_uid, pod_status, compliant, CURRENT_DATE FROM kubernetes_pods",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Batch-prunes expired Falco logs beyond `RETENTION_FALCO_DAYS` (default 90 days) in chunks of 10,000.
pub async fn prune_retention(pool: &PgPool) -> AppResult<()> {
    let falco_days: i32 = std::env::var("RETENTION_FALCO_DAYS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(90);
    let _ = crate::db::query(
        "DELETE FROM project_falco_logs WHERE id IN (
            SELECT id FROM project_falco_logs WHERE event_timestamp < NOW() - ($1 || ' days')::INTERVAL LIMIT 10000
         )",
    )
    .bind(falco_days)
    .execute(pool)
    .await?;
    Ok(())
}
