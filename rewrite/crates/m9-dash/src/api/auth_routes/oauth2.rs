//! OAuth2 / OIDC PKCE (`S256`) login flow supporting Google, Entra ID, and generic providers.
//!
//! Security invariants:
//! - Authorization and token URLs must pass [`validate_external_http_url`] (HTTPS or localhost).
//! - CSRF `state` and PKCE `code_verifier` are sealed in an encrypted HttpOnly cookie (`m9_oauth_state`).
//! - OIDC ID tokens with `email_verified: false` are explicitly rejected.
//! - Optional `allowedUserDomains` restricts sign-in to configured corporate email domains.

use axum::{
    Form, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, header},
    response::{IntoResponse, Redirect},
    routing::get,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use m9_shared::auth::Authority;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{build_auth_cookie, create_session_cookie, upsert_external_user, url_encode};
use crate::{
    auth::extract_cookie,
    crypto::generate_opaque_token,
    error::{AppError, AppResult},
    state::AppState,
};

const OAUTH_STATE_COOKIE: &str = "m9_oauth_state";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OAuthCallbackParams {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

/// Validates external OAuth2 authorization/token URLs (blocks `javascript:`, `file:`, plain remote HTTP).
pub fn validate_external_http_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.starts_with("https://")
        || trimmed.starts_with("http://localhost")
        || trimmed.starts_with("http://127.0.0.1")
}

/// Starts an OAuth2/OIDC PKCE (`S256`) authorization redirect and seals state in an encrypted cookie.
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

/// Validates CSRF state, exchanges the authorization code with PKCE `code_verifier`,
/// enforces `email_verified` and `allowedUserDomains`, provisions a `READ_ONLY` user, and establishes a session.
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

/// Extracts the user email from an OIDC `id_token` JWT payload, rejecting explicit `email_verified: false`.
pub(super) fn extract_email_from_oauth_tokens(token_json: &Value) -> Option<String> {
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

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/redirectable-login/oauth2/{providerId}", get(oauth2_start))
        .route(
            "/redirectable-login/oauth2-callback",
            get(oauth2_callback_get).post(oauth2_callback_post),
        )
}
