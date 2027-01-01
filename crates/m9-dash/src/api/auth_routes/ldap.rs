//! Pure-Rust LDAP / Active Directory authentication (in-house RFC 4511/4515 client over `rustls`)
//! with 14-field configuration and strict group-overrides-default authority resolution.

use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
    routing::post,
};
use m9_shared::auth::Authority;
use serde::Deserialize;
use serde_json::json;

use super::{create_session_cookie, upsert_external_user};
use crate::{
    error::{AppError, AppResult},
    ldap_client::{LdapClient, ldap_escape},
    state::AppState,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LdapLoginRequest {
    username: String,
    password: String,
}

/// All 14 decrypted LDAP / Active Directory provider configuration fields.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct LdapProviderConfig {
    #[serde(default)]
    url: String,
    #[serde(default)]
    user_search_base: String,
    #[serde(default = "default_uid")]
    username_attribute: String,
    #[serde(default)]
    admin_dn: String,
    #[serde(default)]
    admin_password: String,
    #[serde(default)]
    default_user_authority: String,
    #[serde(default)]
    group_search_base: String,
    #[serde(default = "default_group_class")]
    group_class: String,
    #[serde(default = "default_member_attr")]
    group_member_attribute: String,
    #[serde(default)]
    group_member_user_attribute: String,
    #[serde(default = "default_cn")]
    group_auth_level_attribute: String,
    #[serde(default)]
    group_auth_view_only_value: String,
    #[serde(default)]
    group_auth_admin_value: String,
    #[serde(default)]
    group_auth_super_admin_value: String,
}

fn default_uid() -> String {
    "uid".into()
}
fn default_group_class() -> String {
    "groupOfNames".into()
}
fn default_member_attr() -> String {
    "member".into()
}
fn default_cn() -> String {
    "cn".into()
}

/// Resolves the effective m9sweeper [`Authority`] for an LDAP user:
/// - Matched LDAP group permissions strictly override `default_authority` even if lower.
/// - When multiple configured groups match, the highest-ranked matched group wins.
/// - If no group matches and `default_authority` is empty/`NONE`, returns `None` (`403 Forbidden`).
pub fn resolve_ldap_authority(
    matched_group_values: &[String],
    default_authority: &str,
    view_only_val: &str,
    admin_val: &str,
    super_admin_val: &str,
) -> Option<Authority> {
    let mut best_group: Option<Authority> = None;
    for g in matched_group_values {
        let candidate = if !super_admin_val.is_empty() && g.eq_ignore_ascii_case(super_admin_val) {
            Some(Authority::SuperAdmin)
        } else if !admin_val.is_empty() && g.eq_ignore_ascii_case(admin_val) {
            Some(Authority::Admin)
        } else if !view_only_val.is_empty() && g.eq_ignore_ascii_case(view_only_val) {
            Some(Authority::ReadOnly)
        } else {
            None
        };
        if let Some(c) = candidate {
            best_group = match best_group {
                None => Some(c),
                Some(prev) if authority_rank(c) > authority_rank(prev) => Some(c),
                Some(prev) => Some(prev),
            };
        }
    }
    if best_group.is_some() {
        return best_group;
    }
    match default_authority.trim().to_ascii_uppercase().as_str() {
        "SUPER_ADMIN" => Some(Authority::SuperAdmin),
        "ADMIN" => Some(Authority::Admin),
        "READ_ONLY" => Some(Authority::ReadOnly),
        _ => None,
    }
}

const fn authority_rank(a: Authority) -> u8 {
    match a {
        Authority::SuperAdmin => 3,
        Authority::Admin => 2,
        Authority::ReadOnly => 1,
        _ => 0,
    }
}

/// Performs LDAP admin search, direct user DN bind, group lookup, user provisioning, and session creation.
async fn ldap_login(
    State(state): State<AppState>,
    Path(provider_id): Path<i64>,
    Json(body): Json<LdapLoginRequest>,
) -> AppResult<impl IntoResponse> {
    let username = body.username.trim();
    if username.is_empty() || body.password.is_empty() {
        return Err(AppError::Unauthorized(
            "username and password required".into(),
        ));
    }
    let limiter_key = format!("ldap:{provider_id}:{username}");
    if !state.login_limiter.check_allowed(&limiter_key) {
        return Err(AppError::TooManyRequests(
            "too many failed login attempts; please try again later".into(),
        ));
    }
    let encrypted: String = crate::db::query_scalar(
        "SELECT auth_config_encrypted FROM external_auth_config
         WHERE id = $1 AND UPPER(auth_type) = 'LDAP' AND is_active = TRUE AND deleted_at IS NULL",
    )
    .bind(provider_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("LDAP provider not found".into()))?;

    let cfg_str = state.crypto.decrypt(&encrypted)?;
    let cfg: LdapProviderConfig = serde_json::from_str(&cfg_str)
        .map_err(|_| AppError::Internal("corrupted LDAP provider configuration".into()))?;

    let mut ldap = LdapClient::connect(&cfg.url, std::time::Duration::from_secs(10))
        .await
        .map_err(|e| AppError::Unauthorized(format!("LDAP connect failed: {e}")))?;

    if !cfg.admin_dn.is_empty() {
        ldap.simple_bind(&cfg.admin_dn, &cfg.admin_password)
            .await
            .map_err(|e| AppError::Unauthorized(format!("LDAP admin bind failed: {e}")))?;
    }

    let escaped_user = ldap_escape(username);
    let filter = format!("({}={escaped_user})", cfg.username_attribute);
    let rs = ldap
        .search_subtree(
            &cfg.user_search_base,
            &filter,
            &[
                "dn",
                "mail",
                "givenName",
                "sn",
                "cn",
                &cfg.username_attribute,
            ],
        )
        .await
        .map_err(|e| AppError::Unauthorized(format!("LDAP search failed: {e}")))?;

    let entry = rs
        .into_iter()
        .next()
        .ok_or_else(|| AppError::Unauthorized("invalid LDAP credentials".into()))?;
    let user_dn = entry.dn.clone();
    let email = entry
        .first_attr("mail")
        .map(String::from)
        .unwrap_or_else(|| format!("{username}@ldap.local"));
    let first_name = entry
        .first_attr("givenName")
        .map(String::from)
        .unwrap_or_else(|| username.to_string());
    let last_name = entry.first_attr("sn").map(String::from).unwrap_or_default();

    // Verify user password via direct bind
    if ldap.simple_bind(&user_dn, &body.password).await.is_err() {
        state.login_limiter.record_failure(&limiter_key);
        return Err(AppError::Unauthorized("invalid LDAP credentials".into()));
    }

    // Resolve group memberships (re-bind as admin_dn when configured so locked-down LDAP ACLs allow group reads)
    let mut matched_groups = Vec::new();
    if !cfg.group_search_base.is_empty() {
        if !cfg.admin_dn.is_empty() {
            let _ = ldap.simple_bind(&cfg.admin_dn, &cfg.admin_password).await;
        }
        let member_val = if cfg.group_member_user_attribute.is_empty() {
            user_dn.clone()
        } else {
            entry
                .first_attr(&cfg.group_member_user_attribute)
                .map(String::from)
                .unwrap_or_else(|| user_dn.clone())
        };
        let gfilter = format!(
            "(&(objectClass={})({}={}))",
            cfg.group_class,
            cfg.group_member_attribute,
            ldap_escape(&member_val)
        );
        if let Ok(grs) = ldap
            .search_subtree(
                &cfg.group_search_base,
                &gfilter,
                &[&cfg.group_auth_level_attribute],
            )
            .await
        {
            for g in grs {
                if let Some(vals) = g.get_attr(&cfg.group_auth_level_attribute) {
                    matched_groups.extend(vals.iter().cloned());
                }
            }
        }
    }
    ldap.unbind().await;

    let Some(authority) = resolve_ldap_authority(
        &matched_groups,
        &cfg.default_user_authority,
        &cfg.group_auth_view_only_value,
        &cfg.group_auth_admin_value,
        &cfg.group_auth_super_admin_value,
    ) else {
        return Err(AppError::Forbidden(
            "LDAP user has no matching m9sweeper authority group".into(),
        ));
    };

    let user_id = upsert_external_user(
        &state.db,
        &email,
        &first_name,
        &last_name,
        "ldap",
        authority,
    )
    .await?;

    let (headers, user) = create_session_cookie(&state, user_id).await?;
    state.login_limiter.clear(&limiter_key);
    Ok((StatusCode::OK, headers, Json(json!({ "user": user }))))
}

pub fn router() -> Router<AppState> {
    Router::new().route(
        "/non-redirectable-login/ldap/{providerId}",
        post(ldap_login),
    )
}
