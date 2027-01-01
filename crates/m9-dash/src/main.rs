//! `m9-dash`: Unified Rust control plane, HTTPS Validating Admission Webhook,
//! embedded Svelte 5 SPA + documentation server, and administrative CLI (`m9-dash cli <cmd>`).

mod api;
mod auth;
mod cli;
mod config;
mod cron;
mod crypto;
mod db;
mod error;
mod k8s;
mod ldap_client;
mod mailer;
mod metrics;
mod smtp;
mod state;
mod static_assets;
mod tls;

use std::net::SocketAddr;

use tokio::net::TcpListener;
use tracing::level_filters::LevelFilter;
use tracing_subscriber::fmt;

use crate::{config::AppConfig, state::AppState};

/// Lightweight `RUST_LOG` parser (eliminates `tracing-subscriber/env-filter` + regex engine).
fn parse_rust_log_level(default: LevelFilter) -> LevelFilter {
    let Ok(raw) = std::env::var("RUST_LOG") else {
        return default;
    };
    let mut best: Option<LevelFilter> = None;
    for directive in raw.split(',') {
        let level_str = directive
            .rsplit_once('=')
            .map_or(directive, |(_, lvl)| lvl)
            .trim();
        let parsed = match level_str.to_ascii_lowercase().as_str() {
            "off" => Some(LevelFilter::OFF),
            "error" => Some(LevelFilter::ERROR),
            "warn" => Some(LevelFilter::WARN),
            "info" => Some(LevelFilter::INFO),
            "debug" => Some(LevelFilter::DEBUG),
            "trace" => Some(LevelFilter::TRACE),
            _ => None,
        };
        if let Some(lvl) = parsed {
            best = Some(match best {
                Some(prev) => prev.max(lvl),
                None => lvl,
            });
        }
    }
    best.unwrap_or(default)
}

/// Resolves the Tokio worker thread count from `TOKIO_WORKER_THREADS` (clamped `1..=64`),
/// falling back to cgroup-aware `available_parallelism()` capped at `8`.
fn resolve_tokio_worker_threads(env_override: Option<&str>) -> usize {
    if let Some(parsed) = env_override.and_then(|raw| raw.trim().parse::<usize>().ok()) {
        return parsed.clamp(1, 64);
    }
    std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(2)
        .clamp(1, 8)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let worker_threads =
        resolve_tokio_worker_threads(std::env::var("TOKIO_WORKER_THREADS").ok().as_deref());
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(worker_threads)
        .enable_all()
        .build()?;
    runtime.block_on(async_main())
}

async fn async_main() -> Result<(), Box<dyn std::error::Error>> {
    fmt()
        .with_max_level(parse_rust_log_level(LevelFilter::INFO))
        .json()
        .init();

    let config = AppConfig::from_env();
    let mut args = std::env::args().skip(1);

    match args.next().as_deref() {
        Some("--help" | "-h" | "help") => {
            println!("Usage: m9-dash [serve | healthcheck | cli <subcommand>]");
            println!(
                "CLI subcommands: info, database:wait, database:migrate, users:init, cluster:seed, registries:init, cluster:sync, populate:kubernetes-history, sync:exception-status, retention:prune"
            );
            return Ok(());
        }
        Some("healthcheck") => {
            run_healthcheck(config.port).await?;
            return Ok(());
        }
        Some("cli") => match args.next().as_deref() {
            Some("info") => {
                println!("{} {}", m9_shared::APP_NAME, m9_shared::APP_VERSION);
                return Ok(());
            }
            Some("database:wait") => {
                let _ = cli::wait_for_database(&config.database_url).await?;
                return Ok(());
            }
            Some("database:migrate") => {
                let pool = cli::wait_for_database(&config.database_url).await?;
                cli::run_migrations(&pool).await?;
                return Ok(());
            }
            Some("users:init") => {
                let pool = cli::wait_for_database(&config.database_url).await?;
                cli::init_users_and_keys(&pool).await?;
                return Ok(());
            }
            Some("cluster:seed") => {
                let pool = cli::wait_for_database(&config.database_url).await?;
                cli::seed_default_cluster(&pool).await?;
                return Ok(());
            }
            Some("registries:init") => {
                let pool = cli::wait_for_database(&config.database_url).await?;
                cli::seed_default_registries(&pool).await?;
                return Ok(());
            }
            Some("cluster:sync") => {
                let pool = cli::wait_for_database(&config.database_url).await?;
                let st = AppState::new(pool, config)?;
                cli::sync_all_clusters(&st).await?;
                return Ok(());
            }
            Some("populate:kubernetes-history") => {
                let pool = cli::wait_for_database(&config.database_url).await?;
                cli::populate_kubernetes_history(&pool).await?;
                return Ok(());
            }
            Some("sync:exception-status") => {
                let pool = cli::wait_for_database(&config.database_url).await?;
                cli::sync_exception_status(&pool).await?;
                return Ok(());
            }
            Some("retention:prune") => {
                let pool = cli::wait_for_database(&config.database_url).await?;
                cli::prune_retention(&pool).await?;
                return Ok(());
            }
            Some("demo:seed") => {
                let pool = cli::wait_for_database(&config.database_url).await?;
                cli::seed_demo_data(&pool).await?;
                return Ok(());
            }
            Some("bootstrap") => {
                let pool = cli::wait_for_database(&config.database_url).await?;
                cli::run_migrations(&pool).await?;
                cli::init_users_and_keys(&pool).await?;
                cli::seed_default_cluster(&pool).await?;
                cli::seed_default_registries(&pool).await?;
                return Ok(());
            }
            other => return Err(format!("unknown cli subcommand: {other:?}").into()),
        },
        Some("serve") | None => {
            let pool = crate::db::postgres::PgPoolOptions::new()
                .max_connections(config.db_max_connections)
                .connect_lazy(&config.database_url)?;

            let addr: SocketAddr = format!("{}:{}", config.host, config.port).parse()?;
            let tls_addr: SocketAddr = format!("{}:{}", config.host, config.tls_port).parse()?;
            let tls_pair = config
                .tls_cert_path
                .clone()
                .zip(config.tls_key_path.clone());
            let cron_enabled = config.cron_enabled;
            let mode = config.server_mode;
            let state = AppState::new(pool, config)?;

            if cron_enabled && mode == config::ServerMode::Full {
                cron::spawn_scheduler(state.clone());
            }

            let app = api::build_app_router(state);
            if let Some((cert_path, key_path)) = tls_pair {
                let tls_app = app.clone();
                tokio::spawn(async move {
                    if let Err(err) = tls::serve_tls(tls_addr, &cert_path, &key_path, tls_app).await
                    {
                        tracing::error!(error = %err, "HTTPS TLS listener exited with error");
                    }
                });
            }

            tracing::info!(%addr, ?mode, version = m9_shared::APP_VERSION, "starting m9-dash");
            let listener = TcpListener::bind(addr).await?;
            axum::serve(listener, app).await?;
        }
        Some(other) => return Err(format!("unknown command: {other}").into()),
    }

    Ok(())
}

/// Pure-Rust shell-free container health probe (`m9-dash healthcheck`) for `FROM scratch` images.
async fn run_healthcheck(port: u16) -> Result<(), Box<dyn std::error::Error>> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(3))
        .build()?;
    let resp = client
        .get(format!("http://127.0.0.1:{port}/api/health"))
        .send()
        .await?;
    if resp.status().is_success() {
        Ok(())
    } else {
        Err(format!("health endpoint returned HTTP {}", resp.status()).into())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;

    fn test_state() -> AppState {
        let cfg = AppConfig::from_env();
        let pool = crate::db::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://m9sweeper:pass@127.0.0.1:5432/m9sweeper")
            .unwrap();
        AppState::new(pool, cfg).unwrap()
    }

    #[tokio::test]
    async fn info_and_openapi_and_embedded_frontend_work() {
        let app = api::build_app_router(test_state());

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/info")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let doc_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/openapi.json")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(doc_resp.status(), StatusCode::OK);

        let spa_resp = app
            .clone()
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(spa_resp.status(), StatusCode::OK);

        let docs_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/docs/")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(docs_resp.status(), StatusCode::OK);

        let logo_resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/settings/site/logo")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(logo_resp.status(), StatusCode::OK);
        assert_eq!(
            static_assets::list_embedded_blueprints().len(),
            5,
            "expected all 5 embedded Rego v1 Gatekeeper blueprints"
        );
        for (name, yaml) in static_assets::list_embedded_blueprints() {
            let parsed = m9_shared::yaml::parse_yaml(yaml).unwrap();
            assert_eq!(parsed["apiVersion"], "templates.gatekeeper.sh/v1");
            assert_eq!(parsed["kind"], "ConstraintTemplate");
            assert_eq!(parsed["metadata"]["name"], name);
            assert!(
                parsed["spec"]["targets"][0]["code"][0]["source"]["rego"]
                    .as_str()
                    .is_some_and(|r| r.contains("package ") && r.contains("violation")),
                "blueprint {name} missing parsed Rego v1 source"
            );
        }
    }

    #[test]
    fn admission_review_v1_reply_echoes_uid_and_sets_403_on_deny() {
        let allow = api::cluster_routes::admission_reply("uid-123", true, "ok");
        assert_eq!(allow["apiVersion"], "admission.k8s.io/v1");
        assert_eq!(allow["response"]["uid"], "uid-123");
        assert_eq!(allow["response"]["allowed"], true);

        let deny = api::cluster_routes::admission_reply("uid-456", false, "blocked");
        assert_eq!(deny["response"]["uid"], "uid-456");
        assert_eq!(deny["response"]["allowed"], false);
        assert_eq!(deny["response"]["status"]["code"], 403);
        assert_eq!(deny["response"]["status"]["message"], "blocked");
    }

    #[tokio::test]
    async fn protected_endpoints_reject_unauthenticated_with_401() {
        let app = api::build_app_router(test_state());
        for (method, path) in [
            ("GET", "/api/users"),
            ("GET", "/api/api-key"),
            ("GET", "/api/audit-logs"),
            ("GET", "/api/cluster-groups"),
            ("GET", "/api/clusters"),
            ("GET", "/api/policies"),
            ("GET", "/api/exceptions"),
            ("GET", "/api/tags"),
            ("GET", "/api/docker-registries"),
            ("GET", "/api/falco"),
            ("GET", "/api/falco/rules"),
            ("POST", "/api/kubesec"),
            ("POST", "/api/trawler/jobs/claim"),
            ("GET", "/api/kube-bench/config/get-options"),
            ("GET", "/api/cluster-pentest/config/manifest"),
            ("GET", "/api/reports/vulnerability-export"),
            ("GET", "/api/reports/worst-images"),
            ("GET", "/api/reports/security-audit-report"),
            ("GET", "/api/reports/sarif"),
            ("GET", "/api/clusters/1/health-probes"),
            ("GET", "/api/clusters/1/posture-audit"),
            ("GET", "/api/sbom/search?package=openssl"),
            ("GET", "/api/clusters/1/images/1/sbom"),
            ("GET", "/api/scanners"),
            ("POST", "/api/scanners"),
            ("POST", "/api/clusters/1/images/scan-all"),
            (
                "DELETE",
                "/api/clusters/1/gatekeeper/constraint-templates/k8srequiredlabels",
            ),
            (
                "GET",
                "/api/clusters/1/gatekeeper/constraint-templates/k8srequiredlabels/constraints",
            ),
            (
                "POST",
                "/api/clusters/1/gatekeeper/constraint-templates/k8srequiredlabels/constraints",
            ),
            (
                "DELETE",
                "/api/clusters/1/gatekeeper/constraint-templates/k8srequiredlabels/constraints/c1",
            ),
        ] {
            let resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(path)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                resp.status(),
                StatusCode::UNAUTHORIZED,
                "expected 401 for {method} {path}"
            );
        }

        let unknown_api = app
            .oneshot(
                Request::builder()
                    .uri("/api/does-not-exist")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unknown_api.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn falco_only_bulkhead_mode_exposes_falco_and_hides_control_plane() {
        let mut cfg = AppConfig::from_env();
        cfg.server_mode = config::ServerMode::FalcoOnly;
        let pool = crate::db::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://m9sweeper:pass@127.0.0.1:5432/m9sweeper")
            .unwrap();
        let app = api::build_app_router(AppState::new(pool, cfg).unwrap());

        let falco_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/falco")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(falco_resp.status(), StatusCode::UNAUTHORIZED);

        // Verify nested `/api/falco/{id}/create?key=...` resolves OriginalUri and enters API key verification
        let nested_key_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/falco/1/create?key=malformed_without_dot")
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(nested_key_resp.status(), StatusCode::UNAUTHORIZED);
        let nested_body = axum::body::to_bytes(nested_key_resp.into_body(), 4096)
            .await
            .unwrap();
        assert!(
            String::from_utf8_lossy(&nested_body).contains("invalid api key format"),
            "expected nested Falco ?key= to reach API key parser, got: {}",
            String::from_utf8_lossy(&nested_body)
        );

        let clusters_resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/clusters")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(clusters_resp.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn spa_routes_all_return_200_index_html() {
        let app = api::build_app_router(test_state());
        for route in [
            "/public/login",
            "/public/reset-password",
            "/private/dashboard",
            "/private/policies",
            "/private/exceptions",
            "/private/single-sign-on",
            "/private/audit-logs",
            "/private/clusters/1/summary",
            "/private/clusters/1/kubesec",
            "/private/clusters/1/reports",
        ] {
            let resp = app
                .clone()
                .oneshot(Request::builder().uri(route).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK, "SPA route failed: {route}");
        }
    }

    #[tokio::test]
    async fn healthcheck_subcommand_checks_200_503_and_unreachable() {
        let ok_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ok_port = ok_listener.local_addr().unwrap().port();
        let ok_app = axum::Router::new().route(
            "/api/health",
            axum::routing::get(|| async { StatusCode::OK }),
        );
        let ok_server = tokio::spawn(async move {
            let _ = axum::serve(ok_listener, ok_app).await;
        });
        assert!(
            run_healthcheck(ok_port).await.is_ok(),
            "healthcheck should succeed on HTTP 200"
        );
        ok_server.abort();

        let degraded_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let degraded_port = degraded_listener.local_addr().unwrap().port();
        let degraded_app = axum::Router::new().route(
            "/api/health",
            axum::routing::get(|| async { StatusCode::SERVICE_UNAVAILABLE }),
        );
        let degraded_server = tokio::spawn(async move {
            let _ = axum::serve(degraded_listener, degraded_app).await;
        });
        assert!(
            run_healthcheck(degraded_port).await.is_err(),
            "healthcheck should fail on HTTP 503"
        );
        degraded_server.abort();

        let closed_port = TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        assert!(
            run_healthcheck(closed_port).await.is_err(),
            "healthcheck should fail when port is closed"
        );
    }

    #[test]
    fn tokio_worker_threads_respects_override_and_clamps_bounds() {
        assert_eq!(resolve_tokio_worker_threads(Some("2")), 2);
        assert_eq!(resolve_tokio_worker_threads(Some("0")), 1);
        assert_eq!(resolve_tokio_worker_threads(Some("256")), 64);
        assert_eq!(resolve_tokio_worker_threads(Some(" 4 ")), 4);
        let fallback = resolve_tokio_worker_threads(None);
        assert!((1..=8).contains(&fallback));
    }
}
