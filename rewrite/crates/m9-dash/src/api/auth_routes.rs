use axum::{
    Form, Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Redirect},
    routing::{get, post, put},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{Duration, Utc};
use ldap3::{LdapConnAsync, LdapConnSettings, Scope, SearchEntry};
use m9_shared::auth::Authority;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::Row;

use crate::{
    auth::{AuthUser, SESSION_COOKIE_NAME, extract_cookie, load_user_by_id, record_audit},
    crypto::{generate_opaque_token, hash_password, sha256_hex, verify_password},
    error::{AppError, AppResult},
    state::AppState,
};

const OAUTH_STATE_COOKIE: &str = "m9_oauth_state";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LocalLoginRequest {
    email: String,
    password: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LdapLoginRequest {
    username: String,
    password: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChangePasswordRequest {
    current_password: String,
    new_password: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResetPasswordEmailRequest {
    email: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TokenPasswordRequest {
    token: String,
    password: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OAuthCallbackParams {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProviderUpsertRequest {
    auth_name: String,
    auth_type: String,
    provider_type: String,
    auth_config: Value,
    #[serde(default = "default_true")]
    is_active: bool,
    #[serde(default = "default_true")]
    is_redirectable: bool,
}

const fn default_true() -> bool {
    true
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CheckStatusResponse {
    logged_in: bool,
    user: Option<AuthUser>,
}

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

/// Pure function resolving effective LDAP authority:
/// matched group permissions override `default_user_authority` even if lower;
/// if no group matches and default is empty/"NONE", returns `None` (403 Access Denied).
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

fn redact_provider_config(mut cfg: Value) -> Value {
    if let Some(map) = cfg.as_object_mut() {
        for secret_key in [
            "clientSecret",
            "adminPassword",
            "client_secret",
            "admin_password",
        ] {
            if let Some(val) = map.get_mut(secret_key)
                && val.as_str().is_some_and(|s| !s.is_empty())
            {
                *val = Value::String("********".into());
            }
        }
    }
    cfg
}

fn merge_preserved_secrets(mut incoming: Value, existing: &Value) -> Value {
    if let (Some(inc), Some(ext)) = (incoming.as_object_mut(), existing.as_object()) {
        for secret_key in [
            "clientSecret",
            "adminPassword",
            "client_secret",
            "admin_password",
        ] {
            if inc.get(secret_key).and_then(Value::as_str) == Some("********")
                && let Some(old_val) = ext.get(secret_key)
            {
                inc.insert(secret_key.to_string(), old_val.clone());
            }
        }
    }
    incoming
}

fn cookie_secure_attr(state: &AppState) -> &'static str {
    if state.config.base_url.starts_with("https://") {
        "; Secure"
    } else {
        ""
    }
}

fn build_auth_cookie(state: &AppState, name: &str, value: &str, max_age: i64) -> String {
    let secure = cookie_secure_attr(state);
    format!("{name}={value}; HttpOnly{secure}; SameSite=Lax; Path=/; Max-Age={max_age}")
}

/// Validates external OAuth2 authorization/token URLs (blocks `javascript:`, `file:`, etc.).
pub fn validate_external_http_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.starts_with("https://")
        || trimmed.starts_with("http://localhost")
        || trimmed.starts_with("http://127.0.0.1")
}

async fn create_session_cookie(state: &AppState, user_id: i64) -> AppResult<(HeaderMap, AuthUser)> {
    let user = load_user_by_id(&state.db, user_id).await?;
    if !user.is_human() {
        return Err(AppError::Forbidden(
            "service accounts cannot establish interactive browser sessions".into(),
        ));
    }

    let raw_token = generate_opaque_token();
    let token_hash = sha256_hex(&raw_token);
    let expires_at = Utc::now() + Duration::hours(state.config.session_ttl_hours);

    sqlx::query("INSERT INTO sessions (user_id, token_hash, expires_at) VALUES ($1, $2, $3)")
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

async fn validate_session(user: AuthUser) -> Json<Value> {
    Json(json!({ "valid": true, "user": user }))
}

async fn check_status(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Json<CheckStatusResponse> {
    if let Some(token) = extract_cookie(&headers, SESSION_COOKIE_NAME) {
        let hash = sha256_hex(&token);
        if let Ok(Some(uid)) = sqlx::query_scalar::<_, i64>(
            "SELECT user_id FROM sessions WHERE token_hash = $1 AND revoked_at IS NULL AND expires_at > NOW()",
        )
        .bind(hash)
        .fetch_optional(&state.db)
        .await
            && let Ok(user) = load_user_by_id(&state.db, uid).await
        {
            return Json(CheckStatusResponse {
                logged_in: true,
                user: Some(user),
            });
        }
    }
    Json(CheckStatusResponse {
        logged_in: false,
        user: None,
    })
}

async fn available_providers(State(state): State<AppState>) -> AppResult<Json<Vec<Value>>> {
    let rows = sqlx::query(
        "SELECT id, auth_name, auth_type, provider_type, is_redirectable
         FROM external_auth_config WHERE is_active = TRUE AND deleted_at IS NULL ORDER BY id",
    )
    .fetch_all(&state.db)
    .await?;

    let mut out = vec![json!({
        "id": 0,
        "authName": "Local",
        "authType": "LOCAL",
        "providerType": "LOCAL",
        "isRedirectable": false
    })];
    for r in rows {
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "authName": r.try_get::<String, _>("auth_name")?,
            "authType": r.try_get::<String, _>("auth_type")?,
            "providerType": r.try_get::<String, _>("provider_type")?,
            "isRedirectable": r.try_get::<bool, _>("is_redirectable")?,
        }));
    }
    Ok(Json(out))
}

async fn list_authorities(
    State(state): State<AppState>,
    user: AuthUser,
) -> AppResult<Json<Vec<Value>>> {
    user.require_any(&[Authority::SuperAdmin, Authority::Admin])?;
    let rows = sqlx::query("SELECT id, type FROM authority_levels ORDER BY id")
        .fetch_all(&state.db)
        .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let id: i16 = r.try_get("id")?;
        // Non-SuperAdmin Admins may only assign ADMIN (2) and READ_ONLY (3)
        if !user.is_super_admin() && id != Authority::Admin.id() && id != Authority::ReadOnly.id() {
            continue;
        }
        out.push(json!({
            "id": id,
            "type": r.try_get::<String, _>("type")?
        }));
    }
    Ok(Json(out))
}

async fn local_login(
    State(state): State<AppState>,
    Json(body): Json<LocalLoginRequest>,
) -> AppResult<impl IntoResponse> {
    let email = body.email.trim();
    if email.is_empty() || body.password.is_empty() {
        return Err(AppError::Unauthorized("invalid email or password".into()));
    }
    if !state.login_limiter.check_allowed(email) {
        return Err(AppError::TooManyRequests(
            "too many failed login attempts; please try again later".into(),
        ));
    }

    let row = sqlx::query(
        "SELECT id, password_hash FROM users
         WHERE LOWER(email) = LOWER($1) AND source_system = 'local' AND is_active = TRUE AND deleted_at IS NULL",
    )
    .bind(email)
    .fetch_optional(&state.db)
    .await?;

    let Some(row) = row else {
        state.login_limiter.record_failure(email);
        return Err(AppError::Unauthorized("invalid email or password".into()));
    };

    let user_id: i64 = row.try_get("id")?;
    let pw_hash: Option<String> = row.try_get("password_hash")?;
    let Some(hash) = pw_hash else {
        // Uniform error prevents enumerating SSO or unactivated accounts
        state.login_limiter.record_failure(email);
        return Err(AppError::Unauthorized("invalid email or password".into()));
    };
    if !verify_password(&body.password, &hash) {
        state.login_limiter.record_failure(email);
        return Err(AppError::Unauthorized("invalid email or password".into()));
    }

    let (headers, user) = create_session_cookie(&state, user_id).await?;
    state.login_limiter.clear(email);
    Ok((StatusCode::OK, headers, Json(json!({ "user": user }))))
}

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

    let escaped_user = ldap3::ldap_escape(body.username.trim());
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
        .unwrap_or_else(|| format!("{}@ldap.local", body.username.trim()));
    let first_name = entry
        .attrs
        .get("givenName")
        .and_then(|v| v.first())
        .cloned()
        .unwrap_or_else(|| body.username.trim().to_string());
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

async fn oauth2_start(
    State(state): State<AppState>,
    Path(provider_id): Path<i64>,
) -> AppResult<impl IntoResponse> {
    let encrypted: String = sqlx::query_scalar(
        "SELECT auth_config_encrypted FROM external_auth_config
         WHERE id = $1 AND is_active = TRUE AND deleted_at IS NULL",
    )
    .bind(provider_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::NotFound("OAuth2 provider not found".into()))?;

    let cfg: Value = serde_json::from_str(&state.crypto.decrypt(&encrypted)?)
        .map_err(|_| AppError::Internal("corrupted OAuth2 config".into()))?;
    let auth_uri = cfg
        .get("authorizationUri")
        .and_then(Value::as_str)
        .filter(|u| validate_external_http_url(u))
        .ok_or_else(|| {
            AppError::BadRequest("provider missing valid HTTPS authorizationUri".into())
        })?;
    let client_id = cfg
        .get("clientId")
        .and_then(Value::as_str)
        .ok_or_else(|| AppError::BadRequest("provider missing clientId".into()))?;
    let scopes = cfg
        .get("accessScopes")
        .and_then(Value::as_str)
        .unwrap_or("openid email profile");

    let csrf_state = generate_opaque_token();
    let code_verifier = generate_opaque_token();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(code_verifier.as_bytes()));
    let redirect_uri = format!(
        "{}/auth/redirectable-login/oauth2-callback",
        state.config.base_url.trim_end_matches('/')
    );

    let state_payload = state.crypto.encrypt(
        &json!({
            "providerId": provider_id,
            "state": csrf_state,
            "verifier": code_verifier,
            "redirectUri": redirect_uri
        })
        .to_string(),
    )?;

    let sep = if auth_uri.contains('?') { "&" } else { "?" };
    let target = format!(
        "{auth_uri}{sep}response_type=code&client_id={}&redirect_uri={}&scope={}&state={csrf_state}&code_challenge={challenge}&code_challenge_method=S256",
        url_encode(client_id),
        url_encode(&redirect_uri),
        url_encode(scopes),
    );

    let mut headers = HeaderMap::new();
    let cookie = build_auth_cookie(&state, OAUTH_STATE_COOKIE, &state_payload, 600);
    if let Ok(hv) = HeaderValue::from_str(&cookie) {
        headers.insert(header::SET_COOKIE, hv);
    }
    Ok((headers, Redirect::temporary(&target)))
}

async fn oauth2_callback_get(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<OAuthCallbackParams>,
) -> impl IntoResponse {
    finish_oauth2_callback(&state, &headers, params).await
}

async fn oauth2_callback_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(params): Form<OAuthCallbackParams>,
) -> impl IntoResponse {
    finish_oauth2_callback(&state, &headers, params).await
}

async fn finish_oauth2_callback(
    state: &AppState,
    headers: &HeaderMap,
    params: OAuthCallbackParams,
) -> (HeaderMap, Redirect) {
    let mut clear_headers = HeaderMap::new();
    if let Ok(hv) = HeaderValue::from_str(&build_auth_cookie(state, OAUTH_STATE_COOKIE, "", 0)) {
        clear_headers.insert(header::SET_COOKIE, hv);
    }

    if let Some(err) = params.error {
        return (
            clear_headers,
            Redirect::temporary(&format!("/public/login-error?reason={}", url_encode(&err))),
        );
    }
    let (Some(code), Some(returned_state), Some(raw_cookie)) = (
        params.code,
        params.state,
        extract_cookie(headers, OAUTH_STATE_COOKIE),
    ) else {
        return (
            clear_headers,
            Redirect::temporary("/public/login-error?reason=missing_oauth_state"),
        );
    };

    let Ok(decrypted) = state.crypto.decrypt(&raw_cookie) else {
        return (
            clear_headers,
            Redirect::temporary("/public/login-error?reason=invalid_oauth_state"),
        );
    };
    let Ok(st) = serde_json::from_str::<Value>(&decrypted) else {
        return (
            clear_headers,
            Redirect::temporary("/public/login-error?reason=invalid_oauth_state"),
        );
    };
    if st.get("state").and_then(Value::as_str) != Some(returned_state.as_str()) {
        return (
            clear_headers,
            Redirect::temporary("/public/login-error?reason=csrf_state_mismatch"),
        );
    }

    let provider_id = st.get("providerId").and_then(Value::as_i64).unwrap_or(0);
    let verifier = st.get("verifier").and_then(Value::as_str).unwrap_or("");
    let redirect_uri = st.get("redirectUri").and_then(Value::as_str).unwrap_or("");

    let Ok(Some(encrypted)) = sqlx::query_scalar::<_, String>(
        "SELECT auth_config_encrypted FROM external_auth_config WHERE id = $1 AND is_active = TRUE AND deleted_at IS NULL",
    )
    .bind(provider_id)
    .fetch_optional(&state.db)
    .await
    else {
        return (
            clear_headers,
            Redirect::temporary("/public/login-error?reason=provider_not_found"),
        );
    };
    let Ok(cfg_str) = state.crypto.decrypt(&encrypted) else {
        return (
            clear_headers,
            Redirect::temporary("/public/login-error?reason=provider_config_error"),
        );
    };
    let Ok(cfg) = serde_json::from_str::<Value>(&cfg_str) else {
        return (
            clear_headers,
            Redirect::temporary("/public/login-error?reason=provider_config_error"),
        );
    };

    let token_uri = cfg
        .get("accessTokenUri")
        .and_then(Value::as_str)
        .unwrap_or("");
    if !validate_external_http_url(token_uri) {
        return (
            clear_headers,
            Redirect::temporary("/public/login-error?reason=invalid_token_uri"),
        );
    }
    let client_id = cfg.get("clientId").and_then(Value::as_str).unwrap_or("");
    let client_secret = cfg
        .get("clientSecret")
        .and_then(Value::as_str)
        .unwrap_or("");

    let Ok(token_resp) = state
        .http
        .post(token_uri)
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", redirect_uri),
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("code_verifier", verifier),
        ])
        .send()
        .await
    else {
        return (
            clear_headers,
            Redirect::temporary("/public/login-error?reason=token_exchange_failed"),
        );
    };
    let Ok(token_json) = token_resp.json::<Value>().await else {
        return (
            clear_headers,
            Redirect::temporary("/public/login-error?reason=token_parse_failed"),
        );
    };

    let email = extract_email_from_oauth_tokens(&token_json).unwrap_or_default();
    if email.is_empty() {
        return (
            clear_headers,
            Redirect::temporary("/public/login-error?reason=email_claim_missing"),
        );
    }

    if let Some(allowed) = cfg.get("allowedUserDomains").and_then(Value::as_str) {
        let domains: Vec<String> = allowed
            .split(',')
            .map(|d| d.trim().to_ascii_lowercase())
            .filter(|d| !d.is_empty())
            .collect();
        if !domains.is_empty() {
            let user_domain = email.rsplit('@').next().unwrap_or("").to_ascii_lowercase();
            if !domains.iter().any(|d| d == &user_domain) {
                return (
                    clear_headers,
                    Redirect::temporary("/public/login-error?reason=domain_not_allowed"),
                );
            }
        }
    }

    let Ok(user_id) = upsert_external_user(
        &state.db,
        &email,
        email.split('@').next().unwrap_or("SSO"),
        "User",
        "oauth2",
        Authority::ReadOnly,
    )
    .await
    else {
        return (
            clear_headers,
            Redirect::temporary("/public/login-error?reason=user_provision_failed"),
        );
    };

    let Ok((mut sess_headers, _)) = create_session_cookie(state, user_id).await else {
        return (
            clear_headers,
            Redirect::temporary("/public/login-error?reason=session_create_failed"),
        );
    };
    if let Ok(hv) = HeaderValue::from_str(&build_auth_cookie(state, OAUTH_STATE_COOKIE, "", 0)) {
        sess_headers.append(header::SET_COOKIE, hv);
    }
    (sess_headers, Redirect::temporary("/private/dashboard"))
}

fn extract_email_from_oauth_tokens(token_json: &Value) -> Option<String> {
    if let Some(id_token) = token_json.get("id_token").and_then(Value::as_str) {
        let parts: Vec<&str> = id_token.split('.').collect();
        if parts.len() >= 2
            && let Ok(decoded) = URL_SAFE_NO_PAD.decode(parts[1])
            && let Ok(claims) = serde_json::from_slice::<Value>(&decoded)
        {
            if claims.get("email_verified").and_then(Value::as_bool) == Some(false) {
                return None;
            }
            if let Some(email) = claims
                .get("email")
                .or_else(|| claims.get("preferred_username"))
                .and_then(Value::as_str)
            {
                return Some(email.to_string());
            }
        }
    }
    None
}

async fn upsert_external_user(
    db: &sqlx::PgPool,
    email: &str,
    first_name: &str,
    last_name: &str,
    source_system: &str,
    authority: Authority,
) -> AppResult<i64> {
    if let Some(existing) = sqlx::query(
        "SELECT id, source_system, is_active FROM users WHERE LOWER(email) = LOWER($1) AND deleted_at IS NULL",
    )
    .bind(email)
    .fetch_optional(db)
    .await?
    {
        let existing_id: i64 = existing.try_get("id")?;
        let existing_source: String = existing.try_get("source_system")?;
        let existing_active: bool = existing.try_get("is_active")?;

        // Prevent SSO account takeover of local accounts (e.g. local SuperAdmin) or cross-IdP collision
        if existing_source != source_system {
            return Err(AppError::Forbidden(format!(
                "account email is bound to '{existing_source}' authentication and cannot be taken over via '{source_system}'"
            )));
        }
        if !existing_active {
            return Err(AppError::Forbidden("user account is deactivated".into()));
        }

        if source_system == "ldap" {
            sqlx::query("UPDATE user_authorities SET active = FALSE WHERE user_id = $1")
                .bind(existing_id)
                .execute(db)
                .await?;
            sqlx::query(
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

    let id: i64 = sqlx::query_scalar(
        "INSERT INTO users (first_name, last_name, email, phone, is_active, source_system)
         VALUES ($1, $2, $3, '', TRUE, $4) RETURNING id",
    )
    .bind(first_name)
    .bind(last_name)
    .bind(email)
    .bind(source_system)
    .fetch_one(db)
    .await?;

    sqlx::query(
        "INSERT INTO user_authorities (user_id, authority_id, active) VALUES ($1, $2, TRUE) ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(authority.id())
    .execute(db)
    .await?;

    Ok(id)
}

fn url_encode(s: &str) -> String {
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

async fn logout(State(state): State<AppState>, headers: HeaderMap) -> AppResult<impl IntoResponse> {
    if let Some(token) = extract_cookie(&headers, SESSION_COOKIE_NAME) {
        let hash = sha256_hex(&token);
        let _ = sqlx::query("UPDATE sessions SET revoked_at = NOW() WHERE token_hash = $1")
            .bind(hash)
            .execute(&state.db)
            .await;
    }
    let mut resp_headers = HeaderMap::new();
    if let Ok(hv) = HeaderValue::from_str(&build_auth_cookie(&state, SESSION_COOKIE_NAME, "", 0)) {
        resp_headers.insert(header::SET_COOKIE, hv);
    }
    Ok((
        StatusCode::OK,
        resp_headers,
        Json(json!({ "loggedOut": true })),
    ))
}

async fn change_password(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<ChangePasswordRequest>,
) -> AppResult<Json<Value>> {
    if body.new_password.len() < 12 {
        return Err(AppError::BadRequest(
            "new password must be at least 12 characters".into(),
        ));
    }
    let stored: Option<String> =
        sqlx::query_scalar("SELECT password_hash FROM users WHERE id = $1")
            .bind(user.id)
            .fetch_one(&state.db)
            .await?;
    let Some(hash) = stored else {
        return Err(AppError::BadRequest(
            "password change unavailable for SSO users".into(),
        ));
    };
    if !verify_password(&body.current_password, &hash) {
        return Err(AppError::Unauthorized(
            "current password is incorrect".into(),
        ));
    }
    let new_hash = hash_password(&body.new_password)?;
    sqlx::query("UPDATE users SET password_hash = $1, updated_at = NOW() WHERE id = $2")
        .bind(new_hash)
        .bind(user.id)
        .execute(&state.db)
        .await?;
    sqlx::query("UPDATE sessions SET revoked_at = NOW() WHERE user_id = $1 AND revoked_at IS NULL")
        .bind(user.id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "changed": true })))
}

async fn request_password_reset(
    State(state): State<AppState>,
    Json(body): Json<ResetPasswordEmailRequest>,
) -> Json<Value> {
    if let Ok(Some(uid)) = sqlx::query_scalar::<_, i64>(
        "SELECT id FROM users WHERE LOWER(email) = LOWER($1) AND source_system = 'local' AND is_active = TRUE AND deleted_at IS NULL",
    )
    .bind(body.email.trim())
    .fetch_optional(&state.db)
    .await
    {
        let raw_token = generate_opaque_token();
        let token_hash = sha256_hex(&raw_token);
        let expires = Utc::now() + Duration::hours(1);
        let _ = sqlx::query(
            "INSERT INTO password_resets (user_id, token_hash, purpose, expires_at) VALUES ($1, $2, 'reset', $3)",
        )
        .bind(uid)
        .bind(token_hash)
        .bind(expires)
        .execute(&state.db)
        .await;
        let reset_url = format!(
            "{}/public/reset-password/{raw_token}",
            state.config.base_url.trim_end_matches('/')
        );
        let _ = state
            .mailer
            .send_html(
                body.email.trim(),
                "m9sweeper Password Reset",
                &format!("<p>Reset your m9sweeper password:</p><p><a href=\"{reset_url}\">{reset_url}</a></p>"),
            )
            .await;
    }
    Json(json!({ "sent": true }))
}

async fn apply_token_password(
    state: &AppState,
    token: &str,
    new_password: &str,
    expected_type: &str,
) -> AppResult<Json<Value>> {
    if new_password.len() < 12 {
        return Err(AppError::BadRequest(
            "password must be at least 12 characters".into(),
        ));
    }
    let token_hash = sha256_hex(token);
    let mut tx = state.db.begin().await?;

    // Atomically claim the single-use token (eliminates TOCTOU replay window)
    let user_id: i64 = sqlx::query_scalar(
        "UPDATE password_resets
         SET used_at = NOW()
         WHERE token_hash = $1 AND purpose = $2 AND used_at IS NULL AND expires_at > NOW()
         RETURNING user_id",
    )
    .bind(&token_hash)
    .bind(expected_type)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::BadRequest("invalid or expired token".into()))?;

    let pw_hash = hash_password(new_password)?;
    let updated = if expected_type == "activate" {
        sqlx::query(
            "UPDATE users SET password_hash = $1, is_active = TRUE, updated_at = NOW()
             WHERE id = $2 AND source_system = 'local' AND deleted_at IS NULL",
        )
        .bind(&pw_hash)
        .bind(user_id)
        .execute(&mut *tx)
        .await?
    } else {
        // Password reset must NOT reactivate an admin-deactivated account
        sqlx::query(
            "UPDATE users SET password_hash = $1, updated_at = NOW()
             WHERE id = $2 AND source_system = 'local' AND is_active = TRUE AND deleted_at IS NULL",
        )
        .bind(&pw_hash)
        .bind(user_id)
        .execute(&mut *tx)
        .await?
    };

    if updated.rows_affected() == 0 {
        return Err(AppError::Forbidden(
            "account is not eligible for password reset".into(),
        ));
    }

    sqlx::query("UPDATE sessions SET revoked_at = NOW() WHERE user_id = $1 AND revoked_at IS NULL")
        .bind(user_id)
        .execute(&mut *tx)
        .await?;

    tx.commit().await?;
    Ok(Json(json!({ "updated": true })))
}

async fn complete_password_reset(
    State(state): State<AppState>,
    Json(body): Json<TokenPasswordRequest>,
) -> AppResult<Json<Value>> {
    apply_token_password(&state, &body.token, &body.password, "reset").await
}

async fn activate_user(
    State(state): State<AppState>,
    Json(body): Json<TokenPasswordRequest>,
) -> AppResult<Json<Value>> {
    apply_token_password(&state, &body.token, &body.password, "activate").await
}

async fn list_providers(
    State(state): State<AppState>,
    user: AuthUser,
) -> AppResult<Json<Vec<Value>>> {
    user.require_any(&[Authority::SuperAdmin])?;
    let rows = sqlx::query(
        "SELECT id, auth_name, auth_type, provider_type, auth_config_encrypted, is_active, is_redirectable
         FROM external_auth_config WHERE deleted_at IS NULL ORDER BY id",
    )
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let enc: String = r.try_get("auth_config_encrypted")?;
        let cfg = state
            .crypto
            .decrypt(&enc)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .map(redact_provider_config)
            .unwrap_or_else(|| json!({}));
        out.push(json!({
            "id": r.try_get::<i64, _>("id")?,
            "authName": r.try_get::<String, _>("auth_name")?,
            "authType": r.try_get::<String, _>("auth_type")?,
            "providerType": r.try_get::<String, _>("provider_type")?,
            "authConfig": cfg,
            "isActive": r.try_get::<bool, _>("is_active")?,
            "isRedirectable": r.try_get::<bool, _>("is_redirectable")?,
        }));
    }
    Ok(Json(out))
}

async fn create_provider(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<ProviderUpsertRequest>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin])?;
    let cfg_json = serde_json::to_string(&body.auth_config)
        .map_err(|_| AppError::BadRequest("invalid authConfig JSON".into()))?;
    let encrypted = state.crypto.encrypt(&cfg_json)?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO external_auth_config (auth_name, auth_type, provider_type, auth_config_encrypted, is_active, is_redirectable)
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
    )
    .bind(&body.auth_name)
    .bind(&body.auth_type)
    .bind(&body.provider_type)
    .bind(&encrypted)
    .bind(body.is_active)
    .bind(body.is_redirectable)
    .fetch_one(&state.db)
    .await?;
    record_audit(
        &state.db,
        "external_auth_config",
        Some(id),
        "create",
        Some(user.id),
        json!({ "authName": body.auth_name, "authType": body.auth_type }),
    )
    .await;
    Ok(Json(json!({ "id": id })))
}

async fn update_provider(
    State(state): State<AppState>,
    user: AuthUser,
    Path(auth_id): Path<i64>,
    Json(body): Json<ProviderUpsertRequest>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin])?;
    let existing_cfg = sqlx::query_scalar::<_, String>(
        "SELECT auth_config_encrypted FROM external_auth_config WHERE id = $1 AND deleted_at IS NULL",
    )
    .bind(auth_id)
    .fetch_optional(&state.db)
    .await?
    .and_then(|enc| state.crypto.decrypt(&enc).ok())
    .and_then(|s| serde_json::from_str::<Value>(&s).ok())
    .unwrap_or_else(|| json!({}));

    let merged = merge_preserved_secrets(body.auth_config, &existing_cfg);
    let cfg_json = serde_json::to_string(&merged)
        .map_err(|_| AppError::BadRequest("invalid authConfig JSON".into()))?;
    let encrypted = state.crypto.encrypt(&cfg_json)?;
    sqlx::query(
        "UPDATE external_auth_config
         SET auth_name = $1, auth_type = $2, provider_type = $3, auth_config_encrypted = $4,
             is_active = $5, is_redirectable = $6, updated_at = NOW()
         WHERE id = $7 AND deleted_at IS NULL",
    )
    .bind(&body.auth_name)
    .bind(&body.auth_type)
    .bind(&body.provider_type)
    .bind(&encrypted)
    .bind(body.is_active)
    .bind(body.is_redirectable)
    .bind(auth_id)
    .execute(&state.db)
    .await?;
    record_audit(
        &state.db,
        "external_auth_config",
        Some(auth_id),
        "update",
        Some(user.id),
        json!({ "authName": body.auth_name }),
    )
    .await;
    Ok(Json(json!({ "updated": true })))
}

async fn delete_provider(
    State(state): State<AppState>,
    user: AuthUser,
    Path(auth_id): Path<i64>,
) -> AppResult<Json<Value>> {
    user.require_any(&[Authority::SuperAdmin])?;
    sqlx::query(
        "UPDATE external_auth_config SET deleted_at = NOW(), is_active = FALSE WHERE id = $1",
    )
    .bind(auth_id)
    .execute(&state.db)
    .await?;
    record_audit(
        &state.db,
        "external_auth_config",
        Some(auth_id),
        "delete",
        Some(user.id),
        json!({}),
    )
    .await;
    Ok(Json(json!({ "deleted": true })))
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/validate", get(validate_session))
        .route("/check-status", get(check_status))
        .route("/available-providers", get(available_providers))
        .route("/authorities", get(list_authorities))
        .route("/logout", post(logout))
        .route("/non-redirectable-login/local", post(local_login))
        .route(
            "/non-redirectable-login/ldap/{providerId}",
            post(ldap_login),
        )
        .route("/redirectable-login/oauth2/{providerId}", get(oauth2_start))
        .route(
            "/redirectable-login/oauth2-callback",
            get(oauth2_callback_get).post(oauth2_callback_post),
        )
        .route("/account/change-password", post(change_password))
        .route("/account/reset-password", post(request_password_reset))
        .route(
            "/account/reset-password/post",
            post(complete_password_reset),
        )
        .route("/account/activate-user", post(activate_user))
        .route(
            "/sign-on-method/providers",
            get(list_providers).post(create_provider),
        )
        .route(
            "/sign-on-method/providers/{authId}",
            put(update_provider).delete(delete_provider),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ldap_group_overrides_default_even_if_lower_and_none_denies() {
        // Group matches READ_ONLY even though default is ADMIN -> READ_ONLY wins!
        let auth = resolve_ldap_authority(
            &["m9-viewers".into()],
            "ADMIN",
            "m9-viewers",
            "m9-admins",
            "m9-superadmins",
        );
        assert_eq!(auth, Some(Authority::ReadOnly));

        // No group matches and default is NONE -> None (403)
        let denied = resolve_ldap_authority(
            &["unrelated".into()],
            "NONE",
            "m9-viewers",
            "m9-admins",
            "m9-superadmins",
        );
        assert_eq!(denied, None);

        // Multiple matching groups -> highest group rank wins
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

        // Unverified email claim must be rejected
        let payload_unverified = URL_SAFE_NO_PAD
            .encode(r#"{"email":"super.admin@m9sweeper.io","email_verified":false}"#.as_bytes());
        let tok_unverified = json!({ "id_token": format!("hdr.{payload_unverified}.sig") });
        assert_eq!(extract_email_from_oauth_tokens(&tok_unverified), None);

        // Verified email claim succeeds
        let payload_verified = URL_SAFE_NO_PAD
            .encode(r#"{"email":"alice@company.com","email_verified":true}"#.as_bytes());
        let tok_verified = json!({ "id_token": format!("hdr.{payload_verified}.sig") });
        assert_eq!(
            extract_email_from_oauth_tokens(&tok_verified).as_deref(),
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
        let redacted = redact_provider_config(existing.clone());
        assert_eq!(redacted["clientSecret"], "********");
        let merged = merge_preserved_secrets(
            json!({ "clientId": "abc", "clientSecret": "********" }),
            &existing,
        );
        assert_eq!(merged["clientSecret"], "real-secret");
    }
}
