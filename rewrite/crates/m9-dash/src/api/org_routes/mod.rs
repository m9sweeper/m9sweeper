//! Organization administration routes: user management & RBAC invariants,
//! API key lifecycle, immutable audit logs, site branding/settings, and file uploads.
//!
//! Organized into three focused submodules:
//! - [`users`]: User CRUD, strict privilege-escalation guard (`validate_role_assignment`), and self-service profile
//! - [`api_keys`]: SuperAdmin API key management (`m9s_<prefix>.<secret>`)
//! - [`settings`]: Audit logs (+ CSV export), site title/logo/settings, and MIME-validated file uploads

mod api_keys;
mod settings;
mod users;

#[cfg(test)]
pub use users::validate_role_assignment;

use axum::Router;

use crate::state::AppState;

/// Combines all organization administration sub-routers.
pub fn router() -> Router<AppState> {
    Router::new()
        .merge(users::router())
        .merge(api_keys::router())
        .merge(settings::router())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use m9_shared::auth::Authority;

    use super::*;
    use crate::auth::AuthUser;

    fn mk_user(id: i64, authorities: Vec<Authority>) -> AuthUser {
        AuthUser {
            id,
            email: format!("u{id}@m9.local"),
            first_name: "Test".into(),
            last_name: "User".into(),
            authorities,
        }
    }

    #[test]
    fn admin_cannot_escalate_to_super_admin_or_service_roles_or_self_modify() {
        let admin = mk_user(10, vec![Authority::Admin]);
        let sa = mk_user(1, vec![Authority::SuperAdmin]);

        assert!(validate_role_assignment(&admin, Some(20), &[3], &[2], Some(true)).is_ok());
        assert!(validate_role_assignment(&admin, Some(20), &[3], &[1], Some(true)).is_err());

        for svc_role in [4, 5, 6, 7] {
            assert!(
                validate_role_assignment(&admin, Some(20), &[3], &[svc_role], Some(true)).is_err(),
                "Admin must not assign service role {svc_role}"
            );
        }

        assert!(validate_role_assignment(&admin, Some(1), &[1], &[3], Some(true)).is_err());
        assert!(validate_role_assignment(&admin, Some(50), &[4], &[3], Some(false)).is_err());

        assert!(validate_role_assignment(&admin, Some(10), &[2], &[2], Some(false)).is_err());
        assert!(validate_role_assignment(&sa, Some(1), &[1], &[1], Some(false)).is_err());
        assert!(validate_role_assignment(&sa, Some(1), &[1], &[3], Some(true)).is_err());

        assert!(validate_role_assignment(&sa, Some(20), &[3], &[99], Some(true)).is_err());
    }

    #[test]
    fn profile_update_dto_rejects_mass_assignment_fields() {
        let ok: Result<users::ProfileUpdateReq, _> =
            serde_json::from_str(r#"{"firstName":"Alice","lastName":"Smith","phone":"555-0100"}"#);
        assert!(ok.is_ok());

        for payload in [
            r#"{"firstName":"Alice","lastName":"Smith","authorities":[1]}"#,
            r#"{"firstName":"Alice","lastName":"Smith","isActive":true}"#,
            r#"{"firstName":"Alice","lastName":"Smith","email":"super.admin@m9sweeper.io"}"#,
        ] {
            let res: Result<users::ProfileUpdateReq, _> = serde_json::from_str(payload);
            assert!(
                res.is_err(),
                "mass assignment payload must be rejected: {payload}"
            );
        }
    }

    #[test]
    fn service_accounts_are_rejected_by_require_human() {
        for role in [
            Authority::Trawler,
            Authority::Falco,
            Authority::KubeBench,
            Authority::KubeHunter,
        ] {
            let svc = mk_user(99, vec![role]);
            assert!(svc.require_human().is_err());
        }
        for role in [Authority::SuperAdmin, Authority::Admin, Authority::ReadOnly] {
            let human = mk_user(2, vec![role]);
            assert!(human.require_human().is_ok());
        }
    }
}
