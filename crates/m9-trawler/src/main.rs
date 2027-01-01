//! m9-trawler: Zero-shell Rust Trivy scanner supporting three modes:
//! - `listen`: Cluster worker claiming PostgreSQL `FOR UPDATE SKIP LOCKED` jobs from `m9-dash`
//!   over HTTPS and uploading both CVEs and CycloneDX SBOMs
//! - `scan`: Standalone CI/CD pipeline scanner (exit `0` compliant, `2` non-compliant, `1` error)
//! - `k8s-scan`: Cluster posture/pentest scanner via `trivy k8s` (replaces archived `kube-hunter`)

mod ecr;
mod trivy_exec;

use std::collections::HashMap;
use std::process::ExitCode;
use std::time::Duration;

use m9_shared::image_ref::ImageRef;
use serde::Deserialize;
use serde_json::{Value, json};
use tracing::level_filters::LevelFilter;
use tracing_subscriber::fmt;
use uuid::Uuid;

use crate::trivy_exec::{
    run_trivy_healthcheck, run_trivy_image_scan, run_trivy_k8s_scan, run_trivy_sbom_scan,
};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaimResponse {
    job: ClaimedJob,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaimedJob {
    id: Uuid,
    payload: Value,
}

/// Continuously claims queued image scan jobs from `m9-dash`, maintains a 30s lease heartbeat,
/// runs Trivy CVE + CycloneDX SBOM scans, prunes oversized layer caches, and reports results.
async fn run_worker_loop(
    http: reqwest::Client,
    dash_url: String,
    api_key: String,
    worker_id: String,
) {
    let base = dash_url.trim_end_matches('/');
    tracing::info!(%worker_id, dash_url = base, "m9-trawler worker slot started");

    loop {
        let resp = http
            .post(format!("{base}/api/trawler/jobs/claim"))
            .header("x-api-key", &api_key)
            .json(&json!({ "workerId": worker_id }))
            .send()
            .await;

        let Ok(r) = resp else {
            tokio::time::sleep(Duration::from_secs(5)).await;
            continue;
        };

        if r.status() == reqwest::StatusCode::NO_CONTENT {
            tokio::time::sleep(Duration::from_secs(5)).await;
            continue;
        }

        if !r.status().is_success() {
            tracing::warn!(%worker_id, status = %r.status(), "failed to claim scan job");
            tokio::time::sleep(Duration::from_secs(5)).await;
            continue;
        }

        let Ok(claimed) = r.json::<ClaimResponse>().await else {
            tokio::time::sleep(Duration::from_secs(3)).await;
            continue;
        };

        let job = claimed.job;
        let image_ref = job
            .payload
            .get("imageRef")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        // Maintain 5-minute lease with 30s heartbeats while Trivy scans large images
        let hb_http = http.clone();
        let hb_url = format!("{base}/api/trawler/jobs/{}/heartbeat", job.id);
        let hb_key = api_key.clone();
        let hb_worker = worker_id.clone();
        let hb_handle = tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(30));
            loop {
                interval.tick().await;
                let _ = hb_http
                    .post(&hb_url)
                    .header("x-api-key", &hb_key)
                    .json(&json!({ "workerId": hb_worker }))
                    .send()
                    .await;
            }
        });

        let scan_res = run_trivy_image_scan(&image_ref, &HashMap::new()).await;
        let sbom_payload = if scan_res.is_ok() {
            run_trivy_sbom_scan(&image_ref, &HashMap::new()).await
        } else {
            None
        };
        hb_handle.abort();
        crate::trivy_exec::prune_scan_cache_if_needed().await;

        match scan_res {
            Ok(parsed) => {
                let issues_json: Vec<Value> = parsed
                    .issues
                    .iter()
                    .map(|i| {
                        json!({
                            "cveId": i.cve_id,
                            "severity": i.severity,
                            "isFixable": i.is_fixable,
                            "packageName": i.package_name,
                            "installedVersion": i.installed_version,
                            "fixedVersion": i.fixed_version,
                            "description": i.description,
                            "extraData": i.extra_data,
                        })
                    })
                    .collect();
                let _ = http
                    .post(format!("{base}/api/trawler/jobs/{}/complete", job.id))
                    .header("x-api-key", &api_key)
                    .json(&json!({
                        "workerId": worker_id,
                        "imageDigest": parsed.image_digest,
                        "criticalIssues": parsed.critical_count,
                        "majorIssues": parsed.high_count,
                        "mediumIssues": parsed.medium_count,
                        "lowIssues": parsed.low_count,
                        "negligibleIssues": parsed.negligible_count,
                        "summary": format!("{} total vulnerabilities", parsed.issues.len()),
                        "issues": issues_json,
                        "sbom": sbom_payload,
                    }))
                    .send()
                    .await;
            }
            Err(err) => {
                tracing::error!(%worker_id, job_id = %job.id, %image_ref, error = %err, "trivy scan failed");
                let _ = http
                    .post(format!("{base}/api/trawler/jobs/{}/fail", job.id))
                    .header("x-api-key", &api_key)
                    .json(&json!({ "workerId": worker_id, "error": err }))
                    .send()
                    .await;
            }
        }
    }
}

/// Starts `parallel_scans` (`1..=16`) worker tasks sharing the HTTP client.
async fn run_listen_mode(
    http: &reqwest::Client,
    dash_url: &str,
    api_key: &str,
    parallel_scans: usize,
) -> Result<(), String> {
    let slots = parallel_scans.clamp(1, 16);
    let base_id = format!("trawler-{}", Uuid::new_v4());
    tracing::info!(worker_group = %base_id, parallel_scans = slots, dash_url, "m9-trawler listen mode started");

    if slots == 1 {
        run_worker_loop(
            http.clone(),
            dash_url.to_string(),
            api_key.to_string(),
            base_id,
        )
        .await;
        return Ok(());
    }

    let mut handles = Vec::with_capacity(slots);
    for idx in 0..slots {
        let worker_id = format!("{base_id}-{idx}");
        handles.push(tokio::spawn(run_worker_loop(
            http.clone(),
            dash_url.to_string(),
            api_key.to_string(),
            worker_id,
        )));
    }
    for handle in handles {
        let _ = handle.await;
    }
    Ok(())
}

/// Scans a single image for CI/CD gating: returns `0` if clean, `2` if Critical/High CVEs exist, `1` on error.
async fn run_standalone_scan(image_url: &str) -> ExitCode {
    let parsed_ref = match ImageRef::parse(image_url) {
        Ok(r) => r,
        Err(err) => {
            tracing::error!(error = %err, "invalid image URL");
            return ExitCode::from(1);
        }
    };

    match run_trivy_image_scan(&parsed_ref.full_reference(), &HashMap::new()).await {
        Ok(scan) => {
            println!(
                "Scanned {}: critical={} high={} medium={} low={} negligible={}",
                parsed_ref.full_reference(),
                scan.critical_count,
                scan.high_count,
                scan.medium_count,
                scan.low_count,
                scan.negligible_count
            );
            if scan.critical_count > 0 || scan.high_count > 0 {
                ExitCode::from(2)
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(err) => {
            tracing::error!(error = %err, "standalone scan failed");
            ExitCode::from(1)
        }
    }
}

/// Runs `trivy k8s` across the cluster and uploads the normalized report to `POST /api/cluster-pentest/{cluster_id}`.
async fn run_k8s_scan(
    http: &reqwest::Client,
    dash_url: &str,
    api_key: &str,
    cluster_id: i64,
) -> ExitCode {
    let raw_json = match run_trivy_k8s_scan().await {
        Ok(out) => out,
        Err(err) => {
            tracing::error!(error = %err, "trivy k8s scan failed");
            return ExitCode::from(1);
        }
    };
    let base = dash_url.trim_end_matches('/');
    match http
        .post(format!("{base}/api/cluster-pentest/{cluster_id}"))
        .header("x-api-key", api_key)
        .header("content-type", "application/json")
        .body(raw_json)
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => {
            tracing::info!(cluster_id, "uploaded trivy k8s posture report");
            ExitCode::SUCCESS
        }
        Ok(r) => {
            tracing::error!(status = %r.status(), "failed to upload trivy k8s report");
            ExitCode::from(1)
        }
        Err(err) => {
            tracing::error!(error = %err, "HTTP error uploading trivy k8s report");
            ExitCode::from(1)
        }
    }
}

/// Resolves Tokio worker threads for `m9-trawler` (`TOKIO_WORKER_THREADS`, default `2`, clamped `1..=16`).
fn resolve_worker_threads(env_override: Option<&str>) -> usize {
    env_override
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(2)
        .clamp(1, 16)
}

fn main() -> ExitCode {
    let workers = resolve_worker_threads(std::env::var("TOKIO_WORKER_THREADS").ok().as_deref());
    let Ok(runtime) = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(workers)
        .enable_all()
        .build()
    else {
        return ExitCode::from(1);
    };
    runtime.block_on(async_main())
}

async fn async_main() -> ExitCode {
    let debug = std::env::var("DEBUG").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    let default_level = if debug {
        LevelFilter::DEBUG
    } else {
        LevelFilter::INFO
    };
    let level = std::env::var("RUST_LOG")
        .ok()
        .and_then(|raw| {
            raw.split(',')
                .filter_map(|d| {
                    let s = d.rsplit_once('=').map_or(d, |(_, l)| l).trim();
                    match s.to_ascii_lowercase().as_str() {
                        "off" => Some(LevelFilter::OFF),
                        "error" => Some(LevelFilter::ERROR),
                        "warn" => Some(LevelFilter::WARN),
                        "info" => Some(LevelFilter::INFO),
                        "debug" => Some(LevelFilter::DEBUG),
                        "trace" => Some(LevelFilter::TRACE),
                        _ => None,
                    }
                })
                .max()
        })
        .unwrap_or(default_level);
    fmt().with_max_level(level).json().init();

    let Ok(http) = reqwest::Client::builder()
        .user_agent(format!("m9-trawler/{}", m9_shared::APP_VERSION))
        .build()
    else {
        return ExitCode::from(1);
    };

    let dash_url = std::env::var("M9SWEEPER_URL")
        .or_else(|_| std::env::var("M9_DASH_URL"))
        .unwrap_or_else(|_| "http://localhost:3000".to_string());
    let api_key = std::env::var("M9SWEEPER_API_KEY")
        .or_else(|_| std::env::var("M9_API_KEY"))
        .unwrap_or_default();

    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("listen") | None => {
            let parallel: usize = std::env::var("TRAWLER_PARALLEL_SCANNERS")
                .or_else(|_| std::env::var("M9_PARALLEL_SCANNERS"))
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(1);
            if let Err(err) = run_listen_mode(&http, &dash_url, &api_key, parallel).await {
                tracing::error!(error = %err, "listen mode exited with error");
                return ExitCode::from(1);
            }
            ExitCode::SUCCESS
        }
        Some("scan") => {
            let Some(img) = args
                .next()
                .or_else(|| std::env::var("DOCKER_IMAGE_URL").ok())
            else {
                tracing::error!("image URL argument or DOCKER_IMAGE_URL required");
                return ExitCode::from(1);
            };
            run_standalone_scan(&img).await
        }
        Some("k8s-scan") => {
            let cluster_id: i64 = std::env::var("CLUSTER_ID")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(1);
            run_k8s_scan(&http, &dash_url, &api_key, cluster_id).await
        }
        Some("healthcheck") => match run_trivy_healthcheck().await {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                tracing::error!(error = %err, "m9-trawler healthcheck failed");
                ExitCode::from(1)
            }
        },
        Some("--help" | "-h" | "help") => {
            println!("Usage: m9-trawler [listen | scan <image_url> | k8s-scan | healthcheck]");
            ExitCode::SUCCESS
        }
        Some(other) => {
            tracing::error!(command = other, "unknown subcommand");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trawler_worker_threads_defaults_and_clamps() {
        assert_eq!(resolve_worker_threads(None), 2);
        assert_eq!(resolve_worker_threads(Some("0")), 1);
        assert_eq!(resolve_worker_threads(Some("4")), 4);
        assert_eq!(resolve_worker_threads(Some("99")), 16);
    }
}
