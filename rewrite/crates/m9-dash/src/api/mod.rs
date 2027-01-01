//! Top-level Axum HTTP router assembly for `m9-dash`.
//!
//! Assembles either:
//! - **Full mode (`ServerMode::Full`):** All control-plane REST APIs, `/auth/*`, OpenAPI 3.1,
//!   embedded `/docs/` site, and SPA fallback, wrapped with [`security_middleware`].
//! - **Bulkhead mode (`ServerMode::FalcoOnly`):** Strictly `/api/health`, `/api/info`,
//!   `/api/v1/metrics`, and `/api/falco/*` so high-volume Falco ingestion cannot impact control-plane pods.

use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::IntoResponse,
    routing::get,
};
use serde::Serialize;

use crate::{
    config::ServerMode,
    crypto::{constant_time_eq_hex, sha256_hex},
    error::{AppError, AppResult},
    metrics,
    state::AppState,
    static_assets,
};

pub mod auth_routes;
pub mod cluster_routes;
pub mod csv;
pub mod org_routes;
pub mod report_routes;
pub mod scanning_routes;
pub mod security_middleware;
pub mod security_routes;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HealthResponse {
    postgres: &'static str,
    status: &'static str,
    version: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InfoResponse {
    appname: &'static str,
    version: &'static str,
    git_sha: &'static str,
    build_date: &'static str,
    git_tag: &'static str,
}

async fn health(State(state): State<AppState>) -> impl IntoResponse {
    let ok = crate::db::query_scalar::<_, i32>("SELECT 1")
        .fetch_one(&state.db)
        .await
        .is_ok();
    let status = if ok {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (
        status,
        Json(HealthResponse {
            postgres: if ok { "ok" } else { "error" },
            status: if ok { "healthy" } else { "degraded" },
            version: m9_shared::APP_VERSION,
        }),
    )
}

async fn info() -> Json<InfoResponse> {
    Json(InfoResponse {
        appname: m9_shared::APP_NAME,
        version: m9_shared::APP_VERSION,
        git_sha: option_env!("M9_GIT_SHA").unwrap_or("dev"),
        build_date: option_env!("M9_BUILD_DATE").unwrap_or("unknown"),
        git_tag: option_env!("M9_GIT_TAG").unwrap_or(m9_shared::APP_VERSION),
    })
}

fn verify_metrics_token(state: &AppState, headers: &HeaderMap) -> AppResult<()> {
    let Some(expected) = state.config.metrics_token.as_deref() else {
        return Ok(());
    };
    let provided = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    if provided.is_empty() || !constant_time_eq_hex(&sha256_hex(provided), &sha256_hex(expected)) {
        return Err(AppError::Unauthorized(
            "invalid metrics bearer token".into(),
        ));
    }
    Ok(())
}

async fn process_metrics(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    verify_metrics_token(&state, &headers)?;
    let text = metrics::render_process_metrics(&state.db).await?;
    Ok((
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        text,
    ))
}

async fn env_metrics(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    verify_metrics_token(&state, &headers)?;
    if let Ok(guard) = state.metrics_cache.lock()
        && let Some((ts, cached)) = guard.as_ref()
        && ts.elapsed() < std::time::Duration::from_secs(30)
    {
        return Ok((
            [(
                header::CONTENT_TYPE,
                "text/plain; version=0.0.4; charset=utf-8",
            )],
            cached.clone(),
        ));
    }
    let text = metrics::render_environment_metrics(&state.db).await?;
    if let Ok(mut guard) = state.metrics_cache.lock() {
        *guard = Some((std::time::Instant::now(), text.clone()));
    }
    Ok((
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        text,
    ))
}

pub fn build_app_router(state: AppState) -> Router {
    let common_ops = Router::new()
        .route("/api/health", get(health))
        .route("/api/info", get(info))
        .route("/api/v1/metrics", get(process_metrics));

    if state.config.server_mode == ServerMode::FalcoOnly {
        return common_ops
            .merge(security_routes::falco_router())
            .layer(axum::middleware::from_fn(
                security_middleware::security_middleware,
            ))
            .with_state(state);
    }

    common_ops
        .route("/api/metrics/environment", get(env_metrics))
        .route("/api/openapi.json", get(static_assets::serve_openapi_json))
        .route("/doc", get(static_assets::serve_api_doc_ui))
        .route("/doc/", get(static_assets::serve_api_doc_ui))
        .nest("/auth", auth_routes::router())
        .merge(org_routes::router())
        .merge(cluster_routes::router())
        .merge(scanning_routes::router())
        .merge(security_routes::router())
        .merge(report_routes::router())
        .route("/docs", get(static_assets::serve_docs))
        .route("/docs/", get(static_assets::serve_docs))
        .route("/docs/{*path}", get(static_assets::serve_docs))
        .fallback(static_assets::serve_frontend)
        .layer(axum::middleware::from_fn(
            security_middleware::security_middleware,
        ))
        .with_state(state)
}
