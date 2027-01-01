//! Image scanning, CycloneDX SBOM inventory, policy/scanner management,
//! exceptions, and Docker registry routes.
//!
//! Organized by domain responsibility:
//! - [`trawler_jobs`]: PostgreSQL `FOR UPDATE SKIP LOCKED` scan queue for `m9-trawler`
//! - [`images`]: Cluster image CRUD, CVE drill-down/CSV, and cross-cluster CycloneDX SBOM search/export
//! - [`policies`]: Organization vulnerability policies and standalone scanners CRUD
//! - [`exceptions`]: 5-tier policy/override/Gatekeeper exceptions and audit comments
//! - [`registries`]: Cluster tags and encrypted Docker registry credentials

mod exceptions;
mod images;
mod policies;
mod registries;
mod trawler_jobs;

use axum::Router;

use crate::state::AppState;

/// Combines all scanning, SBOM, policy, exception, and registry sub-routers.
pub fn router() -> Router<AppState> {
    Router::new()
        .merge(trawler_jobs::router())
        .merge(images::router())
        .merge(policies::router())
        .merge(exceptions::router())
        .merge(registries::router())
}
