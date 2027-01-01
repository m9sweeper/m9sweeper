//! One-shot administrative & Helm Init/CronJob CLI commands (`m9-dash cli <cmd>`).
//!
//! Split by lifecycle phase:
//! - [`bootstrap`]: PostgreSQL readiness wait, idempotent SQL migrations (`0001`–`0003`),
//!   default SuperAdmin/API key initialization, default cluster/registries, and retention/history jobs
//! - [`sync`]: Live Kubernetes cluster sync (namespaces, pods, container images, RBAC & PSA posture audit)
//! - [`demo`]: Deterministic demo dataset seeder for E2E testing and documentation previews

mod bootstrap;
mod demo;
mod sync;

pub use bootstrap::{
    init_users_and_keys, populate_kubernetes_history, prune_retention, run_migrations,
    seed_default_cluster, seed_default_registries, sync_exception_status, wait_for_database,
};
pub use demo::seed_demo_data;
pub use sync::sync_all_clusters;
