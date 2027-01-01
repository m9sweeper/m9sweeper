//! Kubernetes cluster management, `AdmissionReview` v1 validating webhook,
//! live workload inventory, and cluster health/posture audit routes.
//!
//! Organized into four cohesive submodules:
//! - [`crud`]: Cluster groups, clusters CRUD, ServiceAccount connectivity test, enforcement toggles, and cluster events
//! - [`admission`]: Kubernetes `AdmissionReview` v1 Validating Webhook inspecting `containers`, `initContainers`, and `ephemeralContainers`
//! - [`inventory`]: Synced namespaces, deployments, pods, running images, and historical snapshots
//! - [`posture`]: Live 6-component setup health probes and RBAC/PSA posture audit

mod admission;
mod crud;
mod inventory;
mod posture;

#[cfg(test)]
pub use admission::admission_reply;

use axum::Router;

use crate::state::AppState;

/// Combines all cluster management, admission, inventory, and posture routes.
pub fn router() -> Router<AppState> {
    Router::new()
        .merge(crud::router())
        .merge(admission::router())
        .merge(inventory::router())
        .merge(posture::router())
}
