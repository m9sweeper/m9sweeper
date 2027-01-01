//! Zero-dependency static asset server for build-time embedded frontend (`frontend/dist/`),
//! embedded docs (`docs/dist/`), interactive `/doc/` OpenAPI explorer, and Gatekeeper blueprints.

use axum::{
    http::{HeaderMap, HeaderValue, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};

include!(concat!(env!("OUT_DIR"), "/embedded_assets.rs"));

fn content_type_for(path: &str) -> &'static str {
    if path.ends_with(".html") {
        "text/html; charset=utf-8"
    } else if path.ends_with(".js") || path.ends_with(".mjs") {
        "application/javascript; charset=utf-8"
    } else if path.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if path.ends_with(".svg") {
        "image/svg+xml"
    } else if path.ends_with(".png") {
        "image/png"
    } else if path.ends_with(".json") {
        "application/json; charset=utf-8"
    } else if path.ends_with(".ico") {
        "image/x-icon"
    } else {
        "application/octet-stream"
    }
}

fn serve_embedded(
    headers: &HeaderMap,
    path: &str,
    lookup: fn(&str) -> Option<&'static [u8]>,
    spa_fallback: bool,
) -> Response {
    let accept_enc = headers
        .get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");

    let clean = path.trim_start_matches('/');
    let candidate = if clean.is_empty() {
        "index.html"
    } else {
        clean
    };

    let resolved = if lookup(candidate).is_some() {
        candidate
    } else if spa_fallback && lookup("index.html").is_some() {
        "index.html"
    } else {
        return (StatusCode::NOT_FOUND, "Not Found").into_response();
    };

    let (bytes, encoding) = if accept_enc.contains("br")
        && let Some(br) = lookup(&format!("{resolved}.br"))
    {
        (br, Some("br"))
    } else if accept_enc.contains("gzip")
        && let Some(gz) = lookup(&format!("{resolved}.gz"))
    {
        (gz, Some("gzip"))
    } else if let Some(raw) = lookup(resolved) {
        (raw, None)
    } else {
        return (StatusCode::NOT_FOUND, "Not Found").into_response();
    };

    let mut resp_headers = HeaderMap::new();
    resp_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(content_type_for(resolved)),
    );
    resp_headers.insert(
        header::HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    if let Some(enc) = encoding {
        resp_headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static(enc));
    }
    if resolved.starts_with("assets/") {
        resp_headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("public, max-age=31536000, immutable"),
        );
    }

    (StatusCode::OK, resp_headers, bytes).into_response()
}

pub async fn serve_frontend(headers: HeaderMap, uri: Uri) -> Response {
    if uri.path().starts_with("/api/") || uri.path() == "/api" {
        return (StatusCode::NOT_FOUND, "API route not found").into_response();
    }
    serve_embedded(&headers, uri.path(), get_frontend_asset, true)
}

pub async fn serve_docs(headers: HeaderMap, uri: Uri) -> Response {
    if uri.path() == "/docs" {
        return axum::response::Redirect::permanent("/docs/").into_response();
    }
    let sub = uri.path().strip_prefix("/docs").unwrap_or("");
    serve_embedded(&headers, sub, get_docs_asset, true)
}

pub async fn serve_openapi_json() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
        r#"{"openapi":"3.1.0","info":{"title":"m9sweeper v2 API","version":"2.0.0-alpha.1"},"paths":{"/api/health":{"get":{"summary":"Health check"}},"/api/info":{"get":{"summary":"Build metadata"}},"/api/v1/metrics":{"get":{"summary":"Prometheus process metrics"}},"/api/metrics/environment":{"get":{"summary":"24 v1-compatible environment gauges"}},"/auth/non-redirectable-login/local":{"post":{"summary":"Local login"}},"/auth/non-redirectable-login/ldap/{providerId}":{"post":{"summary":"LDAP login"}},"/auth/redirectable-login/oauth2/{providerId}":{"get":{"summary":"OAuth2/OIDC PKCE login"}},"/api/cluster-groups":{"get":{"summary":"List cluster groups"},"post":{"summary":"Create cluster group"}},"/api/clusters":{"get":{"summary":"List clusters"},"post":{"summary":"Create cluster"}},"/api/clusters/{clusterId}/validation":{"post":{"summary":"Kubernetes AdmissionReview v1 webhook"}},"/api/clusters/{clusterId}/posture-audit":{"get":{"summary":"Kubernetes RBAC & PSA posture audit"}},"/api/clusters/{clusterId}/images":{"get":{"summary":"List images"},"post":{"summary":"Add image"}},"/api/clusters/{clusterId}/images/{imageId}/sbom":{"get":{"summary":"Get or export CycloneDX SBOM JSON"}},"/api/sbom/search":{"get":{"summary":"Cross-cluster CycloneDX SBOM package search"}},"/api/policies":{"get":{"summary":"List policies"},"post":{"summary":"Create policy"}},"/api/exceptions":{"get":{"summary":"List exceptions"}},"/api/kubesec":{"post":{"summary":"Native Rust Kubesec scoring"}},"/api/falco":{"get":{"summary":"List Falco events"}},"/api/kube-bench/{id}":{"get":{"summary":"Get kube-bench report"},"post":{"summary":"Ingest kube-bench"}},"/api/cluster-pentest/{clusterId}":{"get":{"summary":"List cluster pentest reports"},"post":{"summary":"Ingest trivy k8s / kube-hunter"}},"/api/reports/security-audit-report":{"get":{"summary":"Security Audit Report"}}}}"#,
    )
}

pub async fn serve_api_doc_ui() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        r#"<!doctype html><html><head><meta charset="utf-8"><title>m9sweeper API Docs</title></head><body style="font-family:system-ui;max-width:900px;margin:2rem auto;padding:0 1rem"><h1>m9sweeper v2 OpenAPI 3.1</h1><p>Raw OpenAPI schema: <a href="/api/openapi.json">/api/openapi.json</a></p><p>Full documentation: <a href="/docs/">/docs/</a></p></body></html>"#,
    )
}

pub fn list_embedded_blueprints() -> Vec<(&'static str, &'static str)> {
    let mut out = Vec::new();
    for (name, file) in [
        ("k8srequiredlabels", "k8srequiredlabels.yaml"),
        ("k8sallowedrepos", "k8sallowedrepos.yaml"),
        ("k8sdisallowedtags", "k8sdisallowedtags.yaml"),
        ("k8scontainerlimits", "k8scontainerlimits.yaml"),
        (
            "k8spspprivilegedcontainer",
            "k8spspprivilegedcontainer.yaml",
        ),
    ] {
        if let Some(bytes) = get_blueprint_asset(file)
            && let Ok(text) = std::str::from_utf8(bytes)
        {
            out.push((name, text));
        }
    }
    out
}
