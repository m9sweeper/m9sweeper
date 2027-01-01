use axum::{
    extract::Request,
    http::{HeaderValue, Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};

use crate::auth::SESSION_COOKIE_NAME;

/// Defense-in-depth HTTP security headers + CSRF Origin check for cookie-authenticated mutations.
pub async fn security_middleware(req: Request, next: Next) -> Response {
    let is_mutation = matches!(
        *req.method(),
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    );
    if is_mutation {
        let has_session_cookie = req
            .headers()
            .get(header::COOKIE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|c| c.contains(SESSION_COOKIE_NAME));
        if has_session_cookie
            && let Some(host) = req
                .headers()
                .get(header::HOST)
                .and_then(|v| v.to_str().ok())
        {
            let source_origin = req
                .headers()
                .get(header::ORIGIN)
                .and_then(|v| v.to_str().ok())
                .or_else(|| {
                    req.headers()
                        .get(header::REFERER)
                        .and_then(|v| v.to_str().ok())
                });
            if let Some(origin) = source_origin
                && !origin_matches_host(origin, host)
            {
                return (
                    StatusCode::FORBIDDEN,
                    "CSRF check failed: cross-origin cookie mutation rejected",
                )
                    .into_response();
            }
        }
    }

    let mut resp = next.run(req).await;
    let headers = resp.headers_mut();
    headers
        .entry(header::X_CONTENT_TYPE_OPTIONS)
        .or_insert_with(|| HeaderValue::from_static("nosniff"));
    headers
        .entry(header::X_FRAME_OPTIONS)
        .or_insert_with(|| HeaderValue::from_static("DENY"));
    headers
        .entry(header::REFERRER_POLICY)
        .or_insert_with(|| HeaderValue::from_static("strict-origin-when-cross-origin"));
    headers
        .entry(header::HeaderName::from_static("permissions-policy"))
        .or_insert_with(|| HeaderValue::from_static("camera=(), microphone=(), geolocation=()"));
    resp
}

fn origin_matches_host(origin: &str, host: &str) -> bool {
    let stripped = origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"))
        .unwrap_or(origin);
    let origin_host = stripped.split('/').next().unwrap_or("");
    origin_host.eq_ignore_ascii_case(host)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csrf_origin_host_matching_works() {
        assert!(origin_matches_host(
            "http://127.0.0.1:3000",
            "127.0.0.1:3000"
        ));
        assert!(origin_matches_host(
            "https://m9.example.com",
            "m9.example.com"
        ));
        assert!(!origin_matches_host(
            "https://evil.example.com",
            "m9.example.com"
        ));
    }
}
