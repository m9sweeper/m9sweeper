//! Pure-Rust CycloneDX SBOM parser & lightweight version comparison for
//! "Where is package X running?" cross-cluster queries (zero external deps).

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SbomComponent {
    pub name: String,
    pub version: String,
    pub purl: String,
    pub component_type: String,
    pub license: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedCycloneDx {
    pub spec_version: String,
    pub components: Vec<SbomComponent>,
}

/// Parses a CycloneDX 1.4/1.5/1.6 JSON document produced by `trivy image --format cyclonedx`.
pub fn parse_cyclonedx_json(raw: &str) -> Result<ParsedCycloneDx, String> {
    let val: Value =
        serde_json::from_str(raw).map_err(|e| format!("invalid CycloneDX JSON: {e}"))?;
    let spec_version = val
        .get("specVersion")
        .and_then(Value::as_str)
        .unwrap_or("1.5")
        .to_string();

    let mut components = Vec::new();
    if let Some(arr) = val.get("components").and_then(Value::as_array) {
        for item in arr.iter().take(5000) {
            let Some(name) = item
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let version = item
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let purl = item
                .get("purl")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let component_type = item
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("library")
                .trim()
                .to_string();
            let license = item
                .get("licenses")
                .and_then(Value::as_array)
                .and_then(|l| l.first())
                .and_then(|entry| {
                    entry
                        .pointer("/license/id")
                        .or_else(|| entry.pointer("/license/name"))
                        .or_else(|| entry.get("expression"))
                        .and_then(Value::as_str)
                })
                .unwrap_or("")
                .to_string();

            components.push(SbomComponent {
                name: name.to_string(),
                version,
                purl,
                component_type,
                license,
            });
        }
    }

    Ok(ParsedCycloneDx {
        spec_version,
        components,
    })
}

/// Lightweight semver/distro-version numeric comparison (`installed < threshold`).
/// Handles versions like `3.0.14-r0`, `v1.2.3`, `3.0.15`, `2.14.1-alpine`.
pub fn version_is_less_than(installed: &str, threshold: &str) -> bool {
    let parse_nums = |s: &str| -> Vec<u64> {
        let trimmed = s.trim().trim_start_matches(['v', 'V']);
        let core = trimmed.split(['-', '+', '~']).next().unwrap_or(trimmed);
        core.split('.')
            .filter_map(|part| {
                let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
                digits.parse::<u64>().ok()
            })
            .collect()
    };

    let a = parse_nums(installed);
    let b = parse_nums(threshold);
    if a.is_empty() || b.is_empty() {
        return installed < threshold;
    }
    let max_len = a.len().max(b.len());
    for i in 0..max_len {
        let av = *a.get(i).unwrap_or(&0);
        let bv = *b.get(i).unwrap_or(&0);
        if av != bv {
            return av < bv;
        }
    }
    false
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn parses_cyclonedx_components_and_licenses() {
        let sample = r#"{
            "bomFormat": "CycloneDX",
            "specVersion": "1.6",
            "components": [
                {
                    "type": "library",
                    "name": "openssl",
                    "version": "3.0.14-r0",
                    "purl": "pkg:apk/alpine/openssl@3.0.14-r0",
                    "licenses": [{"license": {"id": "Apache-2.0"}}]
                },
                {
                    "type": "library",
                    "name": "musl",
                    "version": "1.2.5",
                    "purl": "pkg:apk/alpine/musl@1.2.5"
                }
            ]
        }"#;
        let parsed = parse_cyclonedx_json(sample).unwrap();
        assert_eq!(parsed.spec_version, "1.6");
        assert_eq!(parsed.components.len(), 2);
        assert_eq!(parsed.components[0].name, "openssl");
        assert_eq!(parsed.components[0].license, "Apache-2.0");
    }

    #[test]
    fn compares_versions_accurately_for_affected_package_queries() {
        assert!(version_is_less_than("3.0.14-r0", "3.0.15"));
        assert!(version_is_less_than("3.0.9", "3.0.15"));
        assert!(!version_is_less_than("3.0.15", "3.0.15"));
        assert!(!version_is_less_than("3.1.0", "3.0.15"));
        assert!(version_is_less_than("1.2", "1.2.1"));
    }
}
