//! Authentication, interactive session cookies, OAuth2/OIDC PKCE, LDAP/AD,
//! password reset/activation, and external SSO provider configuration routes.
//!
//! Organized into four cohesive submodules:
//! - [`local`]: Local email/password login (rate-limited), session validation, logout, password reset & activation
//! - [`ldap`]: In-house pure-Rust RFC 4511/4515 LDAPv3 bind and 14-field group-overrides-default authority resolution
//! - [`oauth2`]: OAuth2/OIDC PKCE (`S256`) login, encrypted state cookie, URL/domain & `email_verified` guards
//! - [`providers`]: SuperAdmin CRUD for external auth providers with XChaCha20-Poly1305 encryption and secret redaction

mod ldap;
mod local;
mod oauth2;
mod providers;

#[cfg(test)]
pub use ldap::resolve_ldap_authority;
#[cfg(test)]
pub use oauth2::validate_external_http_url;

use crate::db::Row;
use axum::{
    Router,
    http::{HeaderMap, HeaderValue, header},
};
use chrono::{Duration, Utc};
use m9_shared::auth::Authority;

use crate::{
    auth::{AuthUser, SESSION_COOKIE_NAME, load_user_by_id},
    crypto::{generate_opaque_token, sha256_hex},
    error::{AppError, AppResult},
    state::AppState,
};

/// Combines all `/auth/*` sub-routers.
pub fn router() -> Router<AppState> {
    Router::new()
        .merge(local::router())
        .merge(ldap::router())
        .merge(oauth2::router())
        .merge(providers::router())
}

/// Appends `; Secure` to cookies automatically whenever `SERVER_BASE_URL` uses HTTPS.
pub(super) fn cookie_secure_attr(state: &AppState) -> &'static str {
    if state.config.base_url.starts_with("https://") {
        "; Secure"
    } else {
        ""
    }
}

/// Formats an `HttpOnly; SameSite=Lax; Path=/` cookie header value.
pub(super) fn build_auth_cookie(state: &AppState, name: &str, value: &str, max_age: i64) -> String {
    let secure = cookie_secure_attr(state);
    format!("{name}={value}; HttpOnly{secure}; SameSite=Lax; Path=/; Max-Age={max_age}")
}

/// Mints a new interactive browser session for a human user and returns its `Set-Cookie` header.
///
/// Rejects machine-only service accounts (`TRAWLER`, `FALCO`, `KUBE_BENCH`, `KUBE_HUNTER`)
/// so service credentials can never obtain interactive browser sessions.
pub(super) async fn create_session_cookie(
    state: &AppState,
    user_id: i64,
) -> AppResult<(HeaderMap, AuthUser)> {
    let user = load_user_by_id(&state.db, user_id).await?;
    if !user.is_human() {
        return Err(AppError::Forbidden(
            "service accounts cannot establish interactive browser sessions".into(),
        ));
    }

    let raw_token = generate_opaque_token();
    let token_hash = sha256_hex(&raw_token);
    let expires_at = Utc::now() + Duration::hours(state.config.session_ttl_hours);

    crate::db::query("INSERT INTO sessions (user_id, token_hash, expires_at) VALUES ($1, $2, $3)")
        .bind(user_id)
        .bind(&token_hash)
        .bind(expires_at)
        .execute(&state.db)
        .await?;

    let max_age = state.config.session_ttl_hours * 3600;
    let cookie = build_auth_cookie(state, SESSION_COOKIE_NAME, &raw_token, max_age);
    let mut headers = HeaderMap::new();
    if let Ok(hv) = HeaderValue::from_str(&cookie) {
        headers.insert(header::SET_COOKIE, hv);
    }
    Ok((headers, user))
}

/// Provisions or updates an external SSO/LDAP user while strictly preventing
/// cross-identity-provider or SSO-to-local account takeover.
///
/// Security invariants:
/// - If an active/inactive user with the same email already exists under a DIFFERENT
///   `source_system` (e.g., local `super.admin@m9sweeper.io`), login is rejected with `403 Forbidden`.
/// - Deactivated external accounts remain blocked (`is_active == false` → `403 Forbidden`).
/// - For LDAP logins, the user's authorities are synchronized to match current LDAP groups.
pub(super) async fn upsert_external_user(
    db: &crate::db::PgPool,
    email: &str,
    first_name: &str,
    last_name: &str,
    source_system: &str,
    authority: Authority,
) -> AppResult<i64> {
    if let Some(existing) = crate::db::query(
        "SELECT id, source_system, is_active FROM users WHERE LOWER(email) = LOWER($1) AND deleted_at IS NULL",
    )
    .bind(email)
    .fetch_optional(db)
    .await?
    {
        let existing_id: i64 = existing.try_get("id")?;
        let existing_source: String = existing.try_get("source_system")?;
        let existing_active: bool = existing.try_get("is_active")?;

        if existing_source != source_system {
            return Err(AppError::Forbidden(format!(
                "account email is bound to '{existing_source}' authentication and cannot be taken over via '{source_system}'"
            )));
        }
        if !existing_active {
            return Err(AppError::Forbidden("user account is deactivated".into()));
        }

        if source_system == "ldap" {
            crate::db::query("UPDATE user_authorities SET active = FALSE WHERE user_id = $1")
                .bind(existing_id)
                .execute(db)
                .await?;
            crate::db::query(
                "INSERT INTO user_authorities (user_id, authority_id, active) VALUES ($1, $2, TRUE)
                 ON CONFLICT (user_id, authority_id) DO UPDATE SET active = TRUE",
            )
            .bind(existing_id)
            .bind(authority.id())
            .execute(db)
            .await?;
        }
        return Ok(existing_id);
    }

    let id: i64 = crate::db::query_scalar(
        "INSERT INTO users (first_name, last_name, email, phone, is_active, source_system)
         VALUES ($1, $2, $3, '', TRUE, $4) RETURNING id",
    )
    .bind(first_name)
    .bind(last_name)
    .bind(email)
    .bind(source_system)
    .fetch_one(db)
    .await?;

    crate::db::query(
        "INSERT INTO user_authorities (user_id, authority_id, active) VALUES ($1, $2, TRUE) ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(authority.id())
    .execute(db)
    .await?;

    Ok(id)
}

/// RFC 3986 percent-encoding helper (avoids pulling in extra URL-encoding crates).
pub(super) fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use serde_json::json;

    use super::*;

    #[test]
    fn ldap_group_overrides_default_even_if_lower_and_none_denies() {
        let auth = resolve_ldap_authority(
            &["m9-viewers".into()],
            "ADMIN",
            "m9-viewers",
            "m9-admins",
            "m9-superadmins",
        );
        assert_eq!(auth, Some(Authority::ReadOnly));

        let denied = resolve_ldap_authority(
            &["unrelated".into()],
            "NONE",
            "m9-viewers",
            "m9-admins",
            "m9-superadmins",
        );
        assert_eq!(denied, None);

        let super_auth = resolve_ldap_authority(
            &["m9-viewers".into(), "m9-superadmins".into()],
            "NONE",
            "m9-viewers",
            "m9-admins",
            "m9-superadmins",
        );
        assert_eq!(super_auth, Some(Authority::SuperAdmin));
    }

    #[test]
    fn oauth_url_validation_and_email_verified_guard_work() {
        assert!(validate_external_http_url(
            "https://accounts.google.com/o/oauth2/v2/auth"
        ));
        assert!(validate_external_http_url("http://localhost:8080/auth"));
        assert!(!validate_external_http_url("javascript:alert(1)"));
        assert!(!validate_external_http_url("http://evil.example.com/phish"));

        let payload_unverified = URL_SAFE_NO_PAD
            .encode(r#"{"email":"super.admin@m9sweeper.io","email_verified":false}"#.as_bytes());
        let tok_unverified = json!({ "id_token": format!("hdr.{payload_unverified}.sig") });
        assert_eq!(
            oauth2::extract_email_from_oauth_tokens(&tok_unverified),
            None
        );

        let payload_verified = URL_SAFE_NO_PAD
            .encode(r#"{"email":"alice@company.com","email_verified":true}"#.as_bytes());
        let tok_verified = json!({ "id_token": format!("hdr.{payload_verified}.sig") });
        assert_eq!(
            oauth2::extract_email_from_oauth_tokens(&tok_verified).as_deref(),
            Some("alice@company.com")
        );
    }

    #[test]
    fn login_rate_limiter_blocks_after_ten_failures_and_clears_on_success() {
        let limiter = crate::state::LoginRateLimiter::default();
        for _ in 0..10 {
            assert!(limiter.check_allowed("victim@m9.local"));
            limiter.record_failure("victim@m9.local");
        }
        assert!(!limiter.check_allowed("VICTIM@m9.local"));
        limiter.clear("victim@m9.local");
        assert!(limiter.check_allowed("victim@m9.local"));
    }

    #[test]
    fn provider_secret_redaction_and_preservation_works() {
        let existing = json!({ "clientId": "abc", "clientSecret": "real-secret" });
        let redacted = providers::redact_provider_config(existing.clone());
        assert_eq!(redacted["clientSecret"], "********");
        let merged = providers::merge_preserved_secrets(
            json!({ "clientId": "abc", "clientSecret": "********" }),
            &existing,
        );
        assert_eq!(merged["clientSecret"], "real-secret");
    }
}
