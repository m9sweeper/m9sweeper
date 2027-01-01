//! Pure-Rust Trivy JSON parsers (image vulnerability scans & `trivy k8s` cluster posture scans).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::auth::IssueSeverity;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedTrivyIssue {
    pub cve_id: String,
    pub title: String,
    pub description: String,
    pub severity: IssueSeverity,
    pub is_fixable: bool,
    pub package_name: String,
    pub installed_version: String,
    pub fixed_version: String,
    pub primary_url: String,
    pub extra_data: Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedTrivyImageScan {
    pub image_digest: Option<String>,
    pub issues: Vec<ParsedTrivyIssue>,
    pub critical_count: i32,
    pub high_count: i32,
    pub medium_count: i32,
    pub low_count: i32,
    pub negligible_count: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NormalizedClusterPentest {
    pub nodes: Vec<Value>,
    pub services: Vec<Value>,
    pub vulnerabilities: Vec<Value>,
}

fn map_severity(raw: &str) -> Option<IssueSeverity> {
    match raw.trim().to_ascii_uppercase().as_str() {
        "CRITICAL" => Some(IssueSeverity::Critical),
        "HIGH" | "MAJOR" => Some(IssueSeverity::High),
        "MEDIUM" | "NORMAL" => Some(IssueSeverity::Medium),
        "LOW" => Some(IssueSeverity::Low),
        "NEGLIGIBLE" => Some(IssueSeverity::Negligible),
        _ => None, // UNKNOWN skipped
    }
}

/// Parses raw `trivy image -f json` output safely without panicking on missing/null fields.
pub fn parse_trivy_image_json(raw: &str) -> Result<ParsedTrivyImageScan, String> {
    let root: Value = serde_json::from_str(raw).map_err(|e| format!("invalid Trivy JSON: {e}"))?;
    let mut out = ParsedTrivyImageScan::default();

    if let Some(digests) = root
        .pointer("/Metadata/RepoDigests")
        .and_then(Value::as_array)
        && let Some(first) = digests.first().and_then(Value::as_str)
    {
        out.image_digest = Some(
            first
                .split_once("sha256:")
                .map_or_else(|| first.to_string(), |(_, hash)| hash.to_string()),
        );
    }

    if let Some(results) = root.get("Results").and_then(Value::as_array) {
        for target in results {
            let Some(vulns) = target.get("Vulnerabilities").and_then(Value::as_array) else {
                continue;
            };
            for v in vulns {
                let Some(sev_str) = v.get("Severity").and_then(Value::as_str) else {
                    continue;
                };
                let Some(severity) = map_severity(sev_str) else {
                    continue;
                };

                match severity {
                    IssueSeverity::Critical => out.critical_count += 1,
                    IssueSeverity::High => out.high_count += 1,
                    IssueSeverity::Medium => out.medium_count += 1,
                    IssueSeverity::Low => out.low_count += 1,
                    IssueSeverity::Negligible => out.negligible_count += 1,
                }

                let fixed_version = v
                    .get("FixedVersion")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();

                out.issues.push(ParsedTrivyIssue {
                    cve_id: v
                        .get("VulnerabilityID")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    title: v
                        .get("Title")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    description: v
                        .get("Description")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    severity,
                    is_fixable: !fixed_version.is_empty(),
                    package_name: v
                        .get("PkgName")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    installed_version: v
                        .get("InstalledVersion")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    fixed_version,
                    primary_url: v
                        .get("PrimaryURL")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    extra_data: v.clone(),
                });
            }
        }
    }

    Ok(out)
}

/// Normalizes either `trivy k8s --format json` OR legacy `kube-hunter` JSON into a unified cluster pentest report.
pub fn parse_cluster_pentest_json(raw: &str) -> Result<NormalizedClusterPentest, String> {
    let root: Value = serde_json::from_str(raw).map_err(|e| format!("invalid report JSON: {e}"))?;

    // Legacy kube-hunter format
    if root.get("vulnerabilities").is_some() || root.get("nodes").is_some() {
        return Ok(NormalizedClusterPentest {
            nodes: root
                .get("nodes")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            services: root
                .get("services")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            vulnerabilities: root
                .get("vulnerabilities")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
        });
    }

    // Modern `trivy k8s --format json` format (`Resources[]`)
    let mut out = NormalizedClusterPentest::default();
    if let Some(resources) = root.get("Resources").and_then(Value::as_array) {
        for res in resources {
            let kind = res.get("Kind").and_then(Value::as_str).unwrap_or("");
            let name = res.get("Name").and_then(Value::as_str).unwrap_or("");
            let ns = res.get("Namespace").and_then(Value::as_str).unwrap_or("");
            if kind == "Node" {
                out.nodes
                    .push(serde_json::json!({ "name": name, "kind": kind }));
            } else if kind == "Service" {
                out.services
                    .push(serde_json::json!({ "name": name, "namespace": ns }));
            }

            if let Some(results) = res.get("Results").and_then(Value::as_array) {
                for r in results {
                    for m in r
                        .get("Misconfigurations")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                    {
                        if m.get("Status").and_then(Value::as_str) == Some("FAIL") {
                            out.vulnerabilities.push(serde_json::json!({
                                "id": m.get("ID").and_then(Value::as_str).unwrap_or(""),
                                "title": m.get("Title").and_then(Value::as_str).unwrap_or(""),
                                "description": m.get("Description").and_then(Value::as_str).unwrap_or(""),
                                "severity": m.get("Severity").and_then(Value::as_str).unwrap_or("unknown").to_ascii_lowercase(),
                                "location": format!("{kind}/{ns}/{name}"),
                                "source": "trivy-k8s"
                            }));
                        }
                    }
                }
            }
        }
    }

    Ok(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn parses_trivy_image_json_fixture() {
        let fixture = r#"{
            "Metadata": { "RepoDigests": ["nginx@sha256:deadbeef1234"] },
            "Results": [{
                "Target": "nginx (debian 12)",
                "Vulnerabilities": [
                    {
                        "VulnerabilityID": "CVE-2026-1111",
                        "PkgName": "openssl",
                        "InstalledVersion": "3.0.1",
                        "FixedVersion": "3.0.2",
                        "Severity": "CRITICAL",
                        "Title": "Critical bug",
                        "Description": "Desc",
                        "PrimaryURL": "https://avd.aquasec.com/nvd/cve-2026-1111"
                    },
                    {
                        "VulnerabilityID": "CVE-2026-9999",
                        "Severity": "UNKNOWN"
                    }
                ]
            }]
        }"#;
        let parsed = parse_trivy_image_json(fixture).unwrap();
        assert_eq!(parsed.image_digest.as_deref(), Some("deadbeef1234"));
        assert_eq!(parsed.issues.len(), 1);
        assert_eq!(parsed.critical_count, 1);
        assert!(parsed.issues[0].is_fixable);
    }

    #[test]
    fn parses_trivy_k8s_misconfigurations() {
        let fixture = r#"{
            "Resources": [{
                "Kind": "Deployment",
                "Namespace": "default",
                "Name": "web",
                "Results": [{
                    "Misconfigurations": [{
                        "ID": "KSV001",
                        "Title": "Process can elevate privileges",
                        "Severity": "HIGH",
                        "Status": "FAIL"
                    }]
                }]
            }]
        }"#;
        let norm = parse_cluster_pentest_json(fixture).unwrap();
        assert_eq!(norm.vulnerabilities.len(), 1);
        assert_eq!(norm.vulnerabilities[0]["severity"], "high");
    }
}
