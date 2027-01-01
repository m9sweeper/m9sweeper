//! Zero-shell `trivy` subprocess execution helpers hardened for Kubernetes
//! Pod Security Standards `restricted` (`readOnlyRootFilesystem: true`).
//!
//! Security & operational invariants:
//! - Always invokes `Command::new("trivy")` directly with argument arrays (never `sh -c`).
//! - Directs `current_dir`, `TMPDIR`, and `HOME` to the writable `/tmp/trivy-cache` volume
//!   so Trivy never fails attempting to write `trivy.yaml` or temp layers onto a read-only rootfs.
//! - Skips redundant Trivy vulnerability DB downloads while the cached DB is fresher than
//!   `M9_TRIVY_DB_TTL_HOURS` (default 6h).

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use m9_shared::{
    sbom::parse_cyclonedx_json,
    trivy::{ParsedTrivyImageScan, parse_trivy_image_json},
};
use serde_json::{Value, json};
use tokio::process::Command;

/// Resolves the writable Trivy cache directory (`TRIVY_CACHE_DIR` / `M9_TRIVY_CACHE_DIR`, default `/tmp/trivy-cache`).
pub fn resolve_cache_dir() -> String {
    let dir = std::env::var("TRIVY_CACHE_DIR")
        .or_else(|_| std::env::var("M9_TRIVY_CACHE_DIR"))
        .unwrap_or_else(|_| "/tmp/trivy-cache".to_string());
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Checks whether the local Trivy vulnerability DB metadata is fresher than `ttl_hours`.
pub fn should_skip_db_update(cache_dir: &str, ttl_hours: u64) -> bool {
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

/// Creates a `trivy` [`Command`] rooted in the writable cache directory so PSS `restricted` pods succeed,
/// and applies container-aware Go runtime caps (`GOMEMLIMIT`, `GOMAXPROCS`) so Trivy avoids OOMKills
/// and CFS CPU throttling inside Kubernetes pods.
fn new_trivy_cmd(cache_dir: &str, extra_env: &HashMap<String, String>) -> Command {
    let mut cmd = Command::new("trivy");
    cmd.current_dir(cache_dir)
        .env("TMPDIR", cache_dir)
        .env("HOME", cache_dir);
    if let Some(limit) = std::env::var("GOMEMLIMIT")
        .ok()
        .filter(|v| !v.trim().is_empty())
    {
        cmd.env("GOMEMLIMIT", limit.trim());
    }
    let max_procs = std::env::var("GOMAXPROCS")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "1".to_string());
    cmd.env("GOMAXPROCS", max_procs.trim());
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    cmd
}

/// Parses a boolean environment variable (`1`, `true`, `yes` case-insensitively).
fn env_flag_enabled(name: &str) -> bool {
    std::env::var(name)
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

/// Computes recursive directory size in bytes (bounded cleanly without following symlinks).
pub fn dir_size_bytes(path: &std::path::Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    let mut total: u64 = 0;
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            total = total.saturating_add(dir_size_bytes(&entry.path()));
        } else {
            total = total.saturating_add(meta.len());
        }
    }
    total
}

/// Prunes Trivy's layer/artifact cache (`<cache_dir>/fanal`) when it exceeds `max_bytes`,
/// preserving `<cache_dir>/db` so vulnerability DB TTL caching stays intact and `emptyDir`
/// never fills up and triggers kubelet pod eviction.
pub fn prune_fanal_cache_if_exceeds(cache_dir: &str, max_bytes: u64) -> bool {
    let fanal_dir = PathBuf::from(cache_dir).join("fanal");
    if !fanal_dir.exists() {
        return false;
    }
    let size = dir_size_bytes(&fanal_dir);
    if size <= max_bytes {
        return false;
    }
    tracing::info!(
        size_mb = size / (1024 * 1024),
        limit_mb = max_bytes / (1024 * 1024),
        "pruning oversized trivy fanal scan cache"
    );
    let _ = std::fs::remove_dir_all(&fanal_dir);
    true
}

/// Checks `M9_TRIVY_MAX_SCAN_CACHE_MB` (default `512` MiB) and prunes the Trivy layer cache if exceeded.
pub async fn prune_scan_cache_if_needed() {
    let cache_dir = resolve_cache_dir();
    let max_mb: u64 = std::env::var("M9_TRIVY_MAX_SCAN_CACHE_MB")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(512);
    let max_bytes = max_mb.saturating_mul(1024 * 1024);
    let _ =
        tokio::task::spawn_blocking(move || prune_fanal_cache_if_exceeds(&cache_dir, max_bytes))
            .await;
}

/// Runs `trivy image --scanners vuln --format json` and parses the vulnerability report.
pub async fn run_trivy_image_scan(
    image_ref: &str,
    extra_env: &HashMap<String, String>,
) -> Result<ParsedTrivyImageScan, String> {
    let cache_dir = resolve_cache_dir();
    let ttl_hours: u64 = std::env::var("TRIVY_DB_TTL_HOURS")
        .or_else(|_| std::env::var("M9_TRIVY_DB_TTL_HOURS"))
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(6);

    let mut cmd = new_trivy_cmd(&cache_dir, extra_env);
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
    } else {
        if should_skip_db_update(&cache_dir, ttl_hours) {
            cmd.arg("--skip-db-update");
        }
        if env_flag_enabled("M9_TRIVY_SKIP_JAVA_DB") {
            cmd.arg("--skip-java-db-update");
        }
    }

    cmd.arg(image_ref);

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

/// Captures a CycloneDX SBOM JSON document via `trivy image --format cyclonedx`,
/// reusing the cached image layers & DB populated during [`run_trivy_image_scan`].
pub async fn run_trivy_sbom_scan(
    image_ref: &str,
    extra_env: &HashMap<String, String>,
) -> Option<Value> {
    let cache_dir = resolve_cache_dir();
    let mut cmd = new_trivy_cmd(&cache_dir, extra_env);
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
        "--skip-java-db-update",
        image_ref,
    ]);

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

/// Runs `trivy k8s` rooted in the writable `/tmp/trivy-cache` directory so PSS-`restricted`
/// `CronJob` pods (`readOnlyRootFilesystem: true`) succeed without writing to `/`.
pub async fn run_trivy_k8s_scan() -> Result<String, String> {
    let cache_dir = resolve_cache_dir();
    let mut cmd = new_trivy_cmd(&cache_dir, &HashMap::new());
    cmd.args([
        "k8s",
        "--report",
        "all",
        "--scanners",
        "misconfig,rbac,vuln",
        "--format",
        "json",
        "--cache-dir",
        &cache_dir,
        "--quiet",
    ]);
    if let Ok(server_url) =
        std::env::var("TRIVY_SERVER_URL").or_else(|_| std::env::var("M9_TRIVY_SERVER_URL"))
        && !server_url.trim().is_empty()
    {
        cmd.args(["--server", server_url.trim()]);
    } else if env_flag_enabled("M9_TRIVY_SKIP_JAVA_DB") {
        cmd.arg("--skip-java-db-update");
    }

    let output = cmd
        .output()
        .await
        .map_err(|e| format!("failed to invoke trivy k8s: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "trivy k8s exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

/// Shell-free container readiness check (`m9-trawler healthcheck`) for `FROM scratch` images:
/// verifies the bundled `trivy` binary is executable and the cache directory is writable.
pub async fn run_trivy_healthcheck() -> Result<(), String> {
    let cache_dir = resolve_cache_dir();
    let probe_path = PathBuf::from(&cache_dir).join(".m9-healthcheck");
    std::fs::write(&probe_path, b"ok")
        .map_err(|e| format!("trivy cache dir {cache_dir} is not writable: {e}"))?;
    let _ = std::fs::remove_file(&probe_path);

    let mut cmd = new_trivy_cmd(&cache_dir, &HashMap::new());
    cmd.arg("--version");
    let output = cmd
        .output()
        .await
        .map_err(|e| format!("failed to execute trivy --version: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!("trivy --version exited with {}", output.status))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_trivy_cache_does_not_skip_db_update() {
        assert!(!should_skip_db_update("/nonexistent/trivy/cache/path", 6));
    }

    #[test]
    fn fanal_cache_prunes_only_when_exceeding_threshold_and_preserves_db() {
        let base = std::env::temp_dir().join(format!("m9-trivy-prune-{}", uuid::Uuid::new_v4()));
        let fanal = base.join("fanal");
        let db = base.join("db");
        assert!(std::fs::create_dir_all(&fanal).is_ok());
        assert!(std::fs::create_dir_all(&db).is_ok());
        assert!(std::fs::write(fanal.join("blob.bin"), vec![0u8; 2048]).is_ok());
        assert!(std::fs::write(db.join("metadata.json"), b"{}").is_ok());

        let base_str = base.to_string_lossy().to_string();
        assert!(!prune_fanal_cache_if_exceeds(&base_str, 4096));
        assert!(fanal.exists());

        assert!(prune_fanal_cache_if_exceeds(&base_str, 1024));
        assert!(!fanal.exists(), "oversized fanal cache should be pruned");
        assert!(
            db.join("metadata.json").exists(),
            "trivy db must remain intact"
        );

        let _ = std::fs::remove_dir_all(&base);
    }
}
