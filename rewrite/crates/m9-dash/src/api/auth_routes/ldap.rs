//! Pure-Rust LDAP / Active Directory authentication (`ldap3` over `rustls`)
//! with 14-field configuration and strict group-overrides-default authority resolution.

use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
    routing::post,
};
use ldap3::{LdapConnAsync, LdapConnSettings, Scope, SearchEntry};
use m9_shared::auth::Authority;
use serde::Deserialize;
use serde_json::json;

use super::{create_session_cookie, upsert_external_user};
use crate::{
    error::{AppError, AppResult},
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
    let encrypted: String = sqlx::query_scalar(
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

    let settings = LdapConnSettings::new().set_conn_timeout(std::time::Duration::from_secs(10));
    let (conn, mut ldap) = LdapConnAsync::with_settings(settings, &cfg.url)
        .await
        .map_err(|e| AppError::Unauthorized(format!("LDAP connect failed: {e}")))?;
    tokio::spawn(async move {
        let _ = conn.drive().await;
    });

    if !cfg.admin_dn.is_empty() {
        ldap.simple_bind(&cfg.admin_dn, &cfg.admin_password)
            .await
            .map_err(|e| AppError::Unauthorized(format!("LDAP admin bind failed: {e}")))?
            .success()
            .map_err(|_| AppError::Unauthorized("LDAP admin bind rejected".into()))?;
    }

    let escaped_user = ldap3::ldap_escape(username);
    let filter = format!("({}={escaped_user})", cfg.username_attribute);
    let (rs, _res) = ldap
        .search(
            &cfg.user_search_base,
            Scope::Subtree,
            &filter,
            vec![
                "dn",
                "mail",
                "givenName",
                "sn",
                "cn",
                &cfg.username_attribute,
            ],
        )
        .await
        .map_err(|e| AppError::Unauthorized(format!("LDAP search failed: {e}")))?
        .success()
        .map_err(|_| AppError::Unauthorized("LDAP user not found".into()))?;

    let entry = rs
        .into_iter()
        .next()
        .map(SearchEntry::construct)
        .ok_or_else(|| AppError::Unauthorized("invalid LDAP credentials".into()))?;
    let user_dn = entry.dn.clone();
    let email = entry
        .attrs
        .get("mail")
        .and_then(|v| v.first())
        .cloned()
        .unwrap_or_else(|| format!("{username}@ldap.local"));
    let first_name = entry
        .attrs
        .get("givenName")
        .and_then(|v| v.first())
        .cloned()
        .unwrap_or_else(|| username.to_string());
    let last_name = entry
        .attrs
        .get("sn")
        .and_then(|v| v.first())
        .cloned()
        .unwrap_or_default();

    // Verify user password via direct bind
    if ldap
        .simple_bind(&user_dn, &body.password)
        .await
        .ok()
        .and_then(|r| r.success().ok())
        .is_none()
    {
        state.login_limiter.record_failure(&limiter_key);
        return Err(AppError::Unauthorized("invalid LDAP credentials".into()));
    }

    // Resolve group memberships
    let mut matched_groups = Vec::new();
    if !cfg.group_search_base.is_empty() {
        let member_val = if cfg.group_member_user_attribute.is_empty() {
            user_dn.clone()
        } else {
            entry
                .attrs
                .get(&cfg.group_member_user_attribute)
                .and_then(|v| v.first())
                .cloned()
                .unwrap_or_else(|| user_dn.clone())
        };
        let gfilter = format!(
            "(&(objectClass={})({}={}))",
            cfg.group_class,
            cfg.group_member_attribute,
            ldap3::ldap_escape(&member_val)
        );
        if let Ok(search_res) = ldap
            .search(
                &cfg.group_search_base,
                Scope::Subtree,
                &gfilter,
                vec![&cfg.group_auth_level_attribute],
            )
            .await
            && let Ok((grs, _)) = search_res.success()
        {
            for g in grs {
                let se = SearchEntry::construct(g);
                if let Some(vals) = se.attrs.get(&cfg.group_auth_level_attribute) {
                    matched_groups.extend(vals.iter().cloned());
                }
            }
        }
    }
    let _ = ldap.unbind().await;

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
