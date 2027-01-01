//! m9-trawler: Zero-shell Rust Trivy scanner supporting:
//! - `listen`: Cluster worker claiming PostgreSQL SKIP LOCKED jobs from `m9-dash` over HTTPS
//! - `scan`: Standalone CI/CD pipeline scanner (exit 0 compliant, 2 non-compliant, 1 error)
//! - `k8s-scan`: Cluster posture/pentest scanner via `trivy k8s` (replaces archived kube-hunter)

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, SystemTime};

use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use m9_shared::{
    image_ref::ImageRef,
    sbom::parse_cyclonedx_json,
    sigv4::{SigV4Input, sign_request},
    trivy::{ParsedTrivyImageScan, parse_trivy_image_json},
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::process::Command;
use tracing_subscriber::{EnvFilter, fmt};
use uuid::Uuid;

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

/// Checks if the local Trivy vulnerability DB is fresher than `ttl_hours` to avoid redundant downloads.
fn should_skip_db_update(cache_dir: &str, ttl_hours: u64) -> bool {
    let db_meta = PathBuf::from(cache_dir).join("db").join("metadata.json");
    let Ok(meta) = std::fs::metadata(db_meta) else {
        return false;
    };
    let Ok(modified) = meta.modified() else {
        return false;
    };
    let Ok(elapsed) = SystemTime::now().duration_since(modified) else {
        return false;
    };
    elapsed < Duration::from_secs(ttl_hours * 3600)
}

/// Fetches a short-lived AWS ECR authorization password using pure-Rust SigV4 (zero AWS SDK).
#[allow(dead_code)]
async fn fetch_ecr_password(
    http: &reqwest::Client,
    region: &str,
    access_key: &str,
    secret_key: &str,
) -> Result<String, String> {
    let host = format!("api.ecr.{region}.amazonaws.com");
    let body = b"{}";
    let sig = sign_request(&SigV4Input {
        method: "POST",
        host: &host,
        canonical_uri: "/",
        canonical_query: "",
        region,
        service: "ecr",
        access_key,
        secret_key,
        payload: body,
        extra_headers: &[
            ("content-type", "application/x-amz-json-1.1"),
            (
                "x-amz-target",
                "AmazonEC2ContainerRegistry_V20150921.GetAuthorizationToken",
            ),
        ],
        timestamp: chrono::Utc::now(),
    });

    let resp = http
        .post(format!("https://{host}/"))
        .header("content-type", "application/x-amz-json-1.1")
        .header(
            "x-amz-target",
            "AmazonEC2ContainerRegistry_V20150921.GetAuthorizationToken",
        )
        .header("x-amz-date", sig.x_amz_date)
        .header("x-amz-content-sha256", sig.x_amz_content_sha256)
        .header("authorization", sig.authorization)
        .body(body.as_slice())
        .send()
        .await
        .map_err(|e| format!("ECR request failed: {e}"))?;

    let v: Value = resp
        .json()
        .await
        .map_err(|e| format!("ECR JSON decode failed: {e}"))?;
    let b64_token = v
        .pointer("/authorizationData/0/authorizationToken")
        .and_then(Value::as_str)
        .ok_or("ECR response missing authorizationToken")?;
    let decoded = B64
        .decode(b64_token)
        .map_err(|_| "invalid base64 ECR token")?;
    let text = String::from_utf8(decoded).map_err(|_| "non-utf8 ECR token")?;
    Ok(text.strip_prefix("AWS:").unwrap_or(&text).to_string())
}

/// Runs `trivy image` directly with `Command::new("trivy")` (ZERO shell invocation!).
async fn run_trivy_image_scan(
    image_ref: &str,
    extra_env: &HashMap<String, String>,
) -> Result<ParsedTrivyImageScan, String> {
    let cache_dir = std::env::var("TRIVY_CACHE_DIR")
        .or_else(|_| std::env::var("M9_TRIVY_CACHE_DIR"))
        .unwrap_or_else(|_| "/tmp/trivy-cache".to_string());
    let _ = std::fs::create_dir_all(&cache_dir);
    let ttl_hours: u64 = std::env::var("TRIVY_DB_TTL_HOURS")
        .or_else(|_| std::env::var("M9_TRIVY_DB_TTL_HOURS"))
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(6);

    let mut cmd = Command::new("trivy");
    cmd.current_dir(&cache_dir)
        .env("TMPDIR", &cache_dir)
        .env("HOME", &cache_dir);
    cmd.args([
        "image",
        "--quiet",
        "--timeout",
        "30m",
        "--scanners",
        "vuln",
        "--format",
        "json",
        "--cache-dir",
        &cache_dir,
    ]);

    if let Ok(server_url) =
        std::env::var("TRIVY_SERVER_URL").or_else(|_| std::env::var("M9_TRIVY_SERVER_URL"))
        && !server_url.trim().is_empty()
    {
        cmd.args(["--server", server_url.trim()]);
    } else if should_skip_db_update(&cache_dir, ttl_hours) {
        cmd.arg("--skip-db-update");
    }

    cmd.arg(image_ref);
    for (k, v) in extra_env {
        cmd.env(k, v);
    }

    let output = cmd
        .output()
        .await
        .map_err(|e| format!("failed to execute trivy binary: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("trivy exited with {}: {stderr}", output.status));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_trivy_image_json(&stdout)
}

/// Captures a CycloneDX SBOM JSON document via `trivy image --format cyclonedx`
/// reusing the cached image layers & DB populated during the CVE scan.
async fn run_trivy_sbom_scan(
    image_ref: &str,
    extra_env: &HashMap<String, String>,
) -> Option<Value> {
    let cache_dir = std::env::var("TRIVY_CACHE_DIR")
        .or_else(|_| std::env::var("M9_TRIVY_CACHE_DIR"))
        .unwrap_or_else(|_| "/tmp/trivy-cache".to_string());
    let _ = std::fs::create_dir_all(&cache_dir);

    let mut cmd = Command::new("trivy");
    cmd.current_dir(&cache_dir)
        .env("TMPDIR", &cache_dir)
        .env("HOME", &cache_dir);
    cmd.args([
        "image",
        "--quiet",
        "--timeout",
        "15m",
        "--format",
        "cyclonedx",
        "--cache-dir",
        &cache_dir,
        "--skip-db-update",
        image_ref,
    ]);
    for (k, v) in extra_env {
        cmd.env(k, v);
    }

    let output = cmd.output().await.ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed = parse_cyclonedx_json(&stdout).ok()?;
    let raw_sbom: Value = serde_json::from_str(&stdout).unwrap_or_else(|_| json!({}));
    Some(json!({
        "format": "cyclonedx",
        "specVersion": parsed.spec_version,
        "components": parsed.components,
        "rawSbom": raw_sbom,
    }))
}

async fn run_listen_mode(
    http: &reqwest::Client,
    dash_url: &str,
    api_key: &str,
    parallel_scans: usize,
) -> Result<(), String> {
    let worker_id = format!("trawler-{}", Uuid::new_v4());
    let base = dash_url.trim_end_matches('/');
    tracing::info!(%worker_id, parallel_scans, dash_url = base, "m9-trawler listen mode started");

    loop {
        let resp = http
            .post(format!("{base}/api/trawler/jobs/claim"))
            .header("x-api-key", api_key)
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
            tracing::warn!(status = %r.status(), "failed to claim scan job");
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

        // Spawn 30s lease heartbeat task
        let hb_http = http.clone();
        let hb_url = format!("{base}/api/trawler/jobs/{}/heartbeat", job.id);
        let hb_key = api_key.to_string();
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
                    .header("x-api-key", api_key)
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
                tracing::error!(job_id = %job.id, %image_ref, error = %err, "trivy scan failed");
                let _ = http
                    .post(format!("{base}/api/trawler/jobs/{}/fail", job.id))
                    .header("x-api-key", api_key)
                    .json(&json!({ "workerId": worker_id, "error": err }))
                    .send()
                    .await;
            }
        }
    }
}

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
                ExitCode::from(2) // Non-compliant: fails CI/CD pipeline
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

async fn run_k8s_scan(
    http: &reqwest::Client,
    dash_url: &str,
    api_key: &str,
    cluster_id: i64,
) -> ExitCode {
    let output = match Command::new("trivy")
        .args([
            "k8s",
            "--report",
            "all",
            "--scanners",
            "misconfig,rbac,vuln",
            "--format",
            "json",
            "--quiet",
        ])
        .output()
        .await
    {
        Ok(o) if o.status.success() => o,
        Ok(o) => {
            tracing::error!(status = %o.status, stderr = %String::from_utf8_lossy(&o.stderr), "trivy k8s failed");
            return ExitCode::from(1);
        }
        Err(err) => {
            tracing::error!(error = %err, "failed to invoke trivy k8s");
            return ExitCode::from(1);
        }
    };

    let raw_json = String::from_utf8_lossy(&output.stdout).to_string();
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

#[tokio::main]
async fn main() -> ExitCode {
    let debug = std::env::var("DEBUG").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    let default_level = if debug { "debug" } else { "info" };
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(default_level));
    fmt().with_env_filter(filter).json().init();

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
                .unwrap_or(2);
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
        Some("--help" | "-h" | "help") => {
            println!("Usage: m9-trawler [listen | scan <image_url> | k8s-scan]");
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
    fn missing_trivy_cache_does_not_skip_db_update() {
        assert!(!should_skip_db_update("/nonexistent/trivy/cache/path", 6));
    }
}
