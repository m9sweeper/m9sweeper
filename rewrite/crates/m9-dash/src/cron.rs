//! In-process advisory-locked cron scheduler using `m9_shared::cron::CronSchedule` + PostgreSQL locks.

use std::time::Duration;

use crate::db::PgPool;
use chrono::Utc;
use m9_shared::cron::CronSchedule;

use crate::{cli, state::AppState};

const LOCK_CLUSTER_SYNC: i64 = 900_001;
const LOCK_HISTORY: i64 = 900_002;
const LOCK_EXCEPTION_STATUS: i64 = 900_003;
const LOCK_RETENTION: i64 = 900_005;

async fn run_with_advisory_lock<F, Fut>(pool: &PgPool, lock_id: i64, name: &str, f: F)
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let acquired: bool = crate::db::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(lock_id)
        .fetch_one(pool)
        .await
        .unwrap_or(false);
    if !acquired {
        tracing::debug!(
            job = name,
            "skipped cron job; advisory lock held by another replica"
        );
        return;
    }
    tracing::info!(job = name, "running scheduled job");
    f().await;
    let _ = crate::db::query("SELECT pg_advisory_unlock($1)")
        .bind(lock_id)
        .execute(pool)
        .await;
}

pub fn spawn_scheduler(state: AppState) {
    tokio::spawn(async move {
        let sync_sched = CronSchedule::parse("*/15 * * * *").ok();
        let history_sched = CronSchedule::parse("0 1 * * *").ok();
        let exception_sched = CronSchedule::parse("0 * * * *").ok();
        let retention_sched = CronSchedule::parse("0 3 * * *").ok();

        let mut ticker = tokio::time::interval(Duration::from_secs(60));
        loop {
            ticker.tick().await;
            let now = Utc::now();

            if sync_sched.as_ref().is_some_and(|s| s.matches(now)) {
                let st = state.clone();
                run_with_advisory_lock(
                    &state.db,
                    LOCK_CLUSTER_SYNC,
                    "cluster:sync",
                    || async move {
                        if let Err(err) = cli::sync_all_clusters(&st).await {
                            tracing::error!(error = %err, "scheduled cluster:sync failed");
                        }
                    },
                )
                .await;
            }
            if exception_sched.as_ref().is_some_and(|s| s.matches(now)) {
                let db = state.db.clone();
                run_with_advisory_lock(
                    &state.db,
                    LOCK_EXCEPTION_STATUS,
                    "sync:exception-status",
                    || async move {
                        if let Err(err) = cli::sync_exception_status(&db).await {
                            tracing::error!(error = %err, "scheduled sync:exception-status failed");
                        }
                    },
                )
                .await;
            }
            if history_sched.as_ref().is_some_and(|s| s.matches(now)) {
                let db = state.db.clone();
                run_with_advisory_lock(
                    &state.db,
                    LOCK_HISTORY,
                    "populate:kubernetes-history",
                    || async move {
                        if let Err(err) = cli::populate_kubernetes_history(&db).await {
                            tracing::error!(error = %err, "scheduled populate:kubernetes-history failed");
                        }
                    },
                )
                .await;
            }
            if retention_sched.as_ref().is_some_and(|s| s.matches(now)) {
                let db = state.db.clone();
                run_with_advisory_lock(
                    &state.db,
                    LOCK_RETENTION,
                    "retention:prune",
                    || async move {
                        if let Err(err) = cli::prune_retention(&db).await {
                            tracing::error!(error = %err, "scheduled retention:prune failed");
                        }
                    },
                )
                .await;
            }
        }
    });
}
