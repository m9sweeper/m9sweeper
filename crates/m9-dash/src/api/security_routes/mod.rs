//! Runtime security, static manifest scoring, admission policy enforcement, and benchmark routes.
//!
//! Organized into four cohesive submodules:
//! - [`falco`]: Project Falco webhook ingestion, scoped ignore/silence rules, alert throttling, and CSV export
//! - [`kubesec`]: In-process pure-Rust Kubesec YAML/JSON manifest scoring (zero sidecar)
//! - [`gatekeeper`]: OPA Gatekeeper v3 CRD discovery, embedded Rego v1 blueprints, and Template/Constraint CRUD
//! - [`benchmarks`]: CIS Kubernetes Benchmarks (`kube-bench`) and Cluster Pentest (`trivy k8s` + `kube-hunter`)

mod benchmarks;
mod falco;
mod gatekeeper;
mod kubesec;

pub use falco::falco_router;

use axum::Router;

use crate::state::AppState;

/// Combines all Falco, Kubesec, Gatekeeper, and CIS/Pentest routes.
pub fn router() -> Router<AppState> {
    Router::new()
        .merge(falco::falco_router())
        .merge(kubesec::router())
        .merge(gatekeeper::router())
        .merge(benchmarks::router())
}
