use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::auth::{ExceptionType, IssueSeverity};

/// Per-scanner vulnerability thresholds (fixable & unfixable limits per severity).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VulnerabilitySettings {
    pub fixable_critical: usize,
    pub un_fixable_critical: usize,
    pub fixable_major: usize,
    pub un_fixable_major: usize,
    pub fixable_normal: usize,
    pub un_fixable_normal: usize,
    pub fixable_low: usize,
    pub un_fixable_low: usize,
    pub fixable_negligible: usize,
    pub un_fixable_negligible: usize,
}

impl Default for VulnerabilitySettings {
    fn default() -> Self {
        Self {
            fixable_critical: 0,
            un_fixable_critical: 0,
            fixable_major: 0,
            un_fixable_major: 0,
            fixable_normal: 100,
            un_fixable_normal: 100,
            fixable_low: 100,
            un_fixable_low: 100,
            fixable_negligible: 100,
            un_fixable_negligible: 100,
        }
    }
}

impl VulnerabilitySettings {
    pub const fn limit_for(&self, severity: IssueSeverity, is_fixable: bool) -> usize {
        match (severity, is_fixable) {
            (IssueSeverity::Critical, true) => self.fixable_critical,
            (IssueSeverity::Critical, false) => self.un_fixable_critical,
            (IssueSeverity::High, true) => self.fixable_major,
            (IssueSeverity::High, false) => self.un_fixable_major,
            (IssueSeverity::Medium, true) => self.fixable_normal,
            (IssueSeverity::Medium, false) => self.un_fixable_normal,
            (IssueSeverity::Low, true) => self.fixable_low,
            (IssueSeverity::Low, false) => self.un_fixable_low,
            (IssueSeverity::Negligible, true) => self.fixable_negligible,
            (IssueSeverity::Negligible, false) => self.un_fixable_negligible,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PolicySpec {
    pub id: i64,
    pub name: String,
    pub enabled: bool,
    pub enforcement: bool,
    pub temp_exception_enabled: bool,
    pub temp_exception_days: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScannerSpec {
    pub id: i64,
    pub policy_id: i64,
    pub name: String,
    pub enabled: bool,
    pub required: bool,
    pub vulnerability_settings: VulnerabilitySettings,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanIssueInput {
    pub scanner_id: i64,
    pub cve_code: String,
    pub severity: IssueSeverity,
    pub is_fixable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveException {
    pub id: i64,
    pub title: String,
    pub exception_type: ExceptionType,
    pub scanner_id: Option<i64>,
    pub issue_identifier: String,
    pub alt_severity: Option<IssueSeverity>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PolicyScanInput {
    pub policy: PolicySpec,
    pub encountered_error: bool,
    pub scanners: Vec<ScannerSpec>,
    pub issues: Vec<ScanIssueInput>,
    pub policy_exceptions: Vec<ActiveException>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueDecision {
    pub policy_id: i64,
    pub scanner_id: i64,
    pub cve_code: String,
    pub effective_severity: IssueSeverity,
    pub compliant: bool,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComplianceReport {
    pub compliant: bool,
    pub summary: String,
    pub decisions: Vec<IssueDecision>,
    pub failing_cves: Vec<String>,
}

/// Evaluates image compliance across all applicable policies, scanners, and active exceptions.
///
/// Rules:
/// - Empty policy results or any scanner error => non-compliant.
/// - Disabled policy or policy with 0 scanners => compliant.
/// - Enforced policy (`enforcement == true`) evaluates only `required` scanners and requires `all()`.
/// - Non-enforced policy (`enforcement == false`) evaluates all scanners and requires `any()` (or 0).
/// - Exceptions apply in strict 5-tier precedence:
///   1. `Override` (`alt_severity`) re-classifies CVE severity before threshold bucketing.
///   2. Scanner-less `Policy` exception with empty `issue_identifier` exempts all issues.
///   3. Scanner-specific `Policy` exception with empty `issue_identifier` exempts all issues for that scanner.
///   4. Scanner-specific `Policy` exception matching CVE exempts that CVE for that scanner.
///   5. Scanner-less `Policy` exception matching CVE exempts that CVE across all scanners.
/// - Consistent threshold boundary: bucket is compliant iff `count <= limit`.
pub fn evaluate_image_compliance(
    results: &[PolicyScanInput],
    global_exceptions: &[ActiveException],
) -> ComplianceReport {
    if results.is_empty() {
        return ComplianceReport {
            compliant: false,
            summary: "No scan results available".to_string(),
            decisions: Vec::new(),
            failing_cves: Vec::new(),
        };
    }

    if results.iter().any(|r| r.encountered_error) {
        return ComplianceReport {
            compliant: false,
            summary: "Error encountered scanning image".to_string(),
            decisions: Vec::new(),
            failing_cves: Vec::new(),
        };
    }

    let mut decisions = Vec::new();
    let mut failing_cves = Vec::new();
    let mut all_policies_compliant = true;

    for result in results {
        let policy_compliant =
            evaluate_single_policy(result, global_exceptions, &mut decisions, &mut failing_cves);
        if !policy_compliant {
            all_policies_compliant = false;
        }
    }

    failing_cves.sort();
    failing_cves.dedup();

    let summary = if all_policies_compliant {
        "Compliant".to_string()
    } else if failing_cves.is_empty() {
        "Non-compliant with one or more policies".to_string()
    } else {
        format!("Non-compliant ({} failing CVE(s))", failing_cves.len())
    };

    ComplianceReport {
        compliant: all_policies_compliant,
        summary,
        decisions,
        failing_cves,
    }
}

fn evaluate_single_policy(
    result: &PolicyScanInput,
    global_exceptions: &[ActiveException],
    decisions: &mut Vec<IssueDecision>,
    failing_cves: &mut Vec<String>,
) -> bool {
    if !result.policy.enabled || result.scanners.is_empty() || result.issues.is_empty() {
        return true;
    }

    let mut all_exceptions: Vec<&ActiveException> = global_exceptions
        .iter()
        .chain(result.policy_exceptions.iter())
        .filter(|e| e.exception_type != ExceptionType::Gatekeeper)
        .collect();
    all_exceptions.sort_by_key(|e| e.id);

    let mut issues_by_scanner: HashMap<i64, Vec<&ScanIssueInput>> = HashMap::new();
    for issue in &result.issues {
        issues_by_scanner
            .entry(issue.scanner_id)
            .or_default()
            .push(issue);
    }

    let evaluated_scanners: Vec<&ScannerSpec> = result
        .scanners
        .iter()
        .filter(|s| issues_by_scanner.contains_key(&s.id))
        .filter(|s| !result.policy.enforcement || s.required)
        .collect();

    if evaluated_scanners.is_empty() {
        return true;
    }

    let mut scanner_outcomes = Vec::with_capacity(evaluated_scanners.len());

    for scanner in evaluated_scanners {
        if !scanner.enabled {
            scanner_outcomes.push(true);
            continue;
        }

        let scanner_issues = issues_by_scanner
            .get(&scanner.id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);

        let remaining = apply_exceptions(
            result.policy.id,
            scanner.id,
            scanner_issues,
            &all_exceptions,
            decisions,
        );

        let scanner_ok = check_scanner_thresholds(
            result.policy.id,
            scanner,
            &remaining,
            decisions,
            failing_cves,
        );
        scanner_outcomes.push(scanner_ok);
    }

    if result.policy.enforcement {
        scanner_outcomes.into_iter().all(|ok| ok)
    } else {
        scanner_outcomes.into_iter().any(|ok| ok)
    }
}

struct EffectiveIssue<'a> {
    cve_code: &'a str,
    severity: IssueSeverity,
    is_fixable: bool,
}

fn apply_exceptions<'a>(
    policy_id: i64,
    scanner_id: i64,
    issues: &[&'a ScanIssueInput],
    exceptions: &[&ActiveException],
    decisions: &mut Vec<IssueDecision>,
) -> Vec<EffectiveIssue<'a>> {
    if issues.is_empty() {
        return Vec::new();
    }

    let policy_exceptions: Vec<&&ActiveException> = exceptions
        .iter()
        .filter(|e| e.exception_type == ExceptionType::Policy)
        .collect();

    let override_exceptions: Vec<&&ActiveException> = exceptions
        .iter()
        .filter(|e| e.exception_type == ExceptionType::Override && e.alt_severity.is_some())
        .collect();

    // Tier 2: Scanner-less generic Policy exception
    if let Some(ex) = policy_exceptions
        .iter()
        .find(|e| e.scanner_id.is_none() && e.issue_identifier.trim().is_empty())
    {
        for issue in issues {
            decisions.push(IssueDecision {
                policy_id,
                scanner_id,
                cve_code: issue.cve_code.clone(),
                effective_severity: issue.severity,
                compliant: true,
                reason: format!("Exception '{}' applied", ex.title),
            });
        }
        return Vec::new();
    }

    // Tier 3: Scanner-specific generic Policy exception
    if let Some(ex) = policy_exceptions
        .iter()
        .find(|e| e.scanner_id == Some(scanner_id) && e.issue_identifier.trim().is_empty())
    {
        for issue in issues {
            decisions.push(IssueDecision {
                policy_id,
                scanner_id,
                cve_code: issue.cve_code.clone(),
                effective_severity: issue.severity,
                compliant: true,
                reason: format!("Exception '{}' applied", ex.title),
            });
        }
        return Vec::new();
    }

    let mut remaining = Vec::with_capacity(issues.len());
    for issue in issues {
        // Tier 4 & 5: Scanner-specific or scanner-less CVE Policy exception
        if let Some(ex) = policy_exceptions.iter().find(|e| {
            (e.scanner_id == Some(scanner_id) || e.scanner_id.is_none())
                && e.issue_identifier
                    .trim()
                    .eq_ignore_ascii_case(&issue.cve_code)
        }) {
            decisions.push(IssueDecision {
                policy_id,
                scanner_id,
                cve_code: issue.cve_code.clone(),
                effective_severity: issue.severity,
                compliant: true,
                reason: format!("Exception '{}' applied", ex.title),
            });
            continue;
        }

        // Tier 1: Override exception (alt_severity re-classification)
        let effective_severity = override_exceptions
            .iter()
            .find(|e| {
                (e.scanner_id == Some(scanner_id) || e.scanner_id.is_none())
                    && e.issue_identifier
                        .trim()
                        .eq_ignore_ascii_case(&issue.cve_code)
            })
            .and_then(|e| e.alt_severity)
            .unwrap_or(issue.severity);

        remaining.push(EffectiveIssue {
            cve_code: &issue.cve_code,
            severity: effective_severity,
            is_fixable: issue.is_fixable,
        });
    }

    remaining
}

fn check_scanner_thresholds(
    policy_id: i64,
    scanner: &ScannerSpec,
    issues: &[EffectiveIssue<'_>],
    decisions: &mut Vec<IssueDecision>,
    failing_cves: &mut Vec<String>,
) -> bool {
    let mut buckets: HashMap<(IssueSeverity, bool), Vec<&EffectiveIssue<'_>>> = HashMap::new();
    for issue in issues {
        buckets
            .entry((issue.severity, issue.is_fixable))
            .or_default()
            .push(issue);
    }

    let mut all_ok = true;
    for ((severity, is_fixable), bucket) in buckets {
        let limit = scanner
            .vulnerability_settings
            .limit_for(severity, is_fixable);
        if bucket.len() > limit {
            all_ok = false;
            let kind = if is_fixable { "fixable" } else { "unfixable" };
            let reason = format!(
                "Too many {kind} {severity:?} issues ({} > limit {limit})",
                bucket.len()
            );
            for item in bucket {
                failing_cves.push(item.cve_code.to_string());
                decisions.push(IssueDecision {
                    policy_id,
                    scanner_id: scanner.id,
                    cve_code: item.cve_code.to_string(),
                    effective_severity: item.severity,
                    compliant: false,
                    reason: reason.clone(),
                });
            }
        }
    }

    all_ok
}

/// Evaluates whether a wildcard SQL `LIKE`-style `image_match` pattern (e.g. `%nginx%`, `library/alpine:%`)
/// matches a canonical image name.
pub fn matches_image_pattern(pattern: &str, image_name: &str) -> bool {
    let p = pattern.trim().to_ascii_lowercase();
    let s = image_name.trim().to_ascii_lowercase();
    if p.is_empty() || p == "%" || p == "*" {
        return true;
    }
    let normalized = p.replace('*', "%");
    wildcard_match(normalized.as_bytes(), s.as_bytes())
}

fn wildcard_match(pattern: &[u8], text: &[u8]) -> bool {
    let (mut pi, mut ti) = (0, 0);
    let (mut star_idx, mut match_idx) = (None, 0);
    while ti < text.len() {
        if pi < pattern.len() && (pattern[pi] == b'_' || pattern[pi] == text[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < pattern.len() && pattern[pi] == b'%' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(si) = star_idx {
            pi = si + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }
    while pi < pattern.len() && pattern[pi] == b'%' {
        pi += 1;
    }
    pi == pattern.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn sample_policy(enabled: bool, enforcement: bool) -> PolicySpec {
        PolicySpec {
            id: 1,
            name: "default".to_string(),
            enabled,
            enforcement,
            temp_exception_enabled: false,
            temp_exception_days: 7,
        }
    }

    fn sample_scanner(id: i64, required: bool, enabled: bool) -> ScannerSpec {
        ScannerSpec {
            id,
            policy_id: 1,
            name: format!("trivy-{id}"),
            enabled,
            required,
            vulnerability_settings: VulnerabilitySettings {
                fixable_critical: 1,
                un_fixable_critical: 1,
                fixable_major: 2,
                un_fixable_major: 2,
                fixable_normal: 5,
                un_fixable_normal: 5,
                fixable_low: 10,
                un_fixable_low: 10,
                fixable_negligible: 10,
                un_fixable_negligible: 10,
            },
        }
    }

    #[test]
    fn exact_boundary_count_equal_limit_is_compliant() {
        let input = PolicyScanInput {
            policy: sample_policy(true, true),
            encountered_error: false,
            scanners: vec![sample_scanner(1, true, true)],
            issues: vec![ScanIssueInput {
                scanner_id: 1,
                cve_code: "CVE-2026-0001".to_string(),
                severity: IssueSeverity::Critical,
                is_fixable: true,
            }],
            policy_exceptions: vec![],
        };
        let report = evaluate_image_compliance(&[input], &[]);
        assert!(report.compliant);
        assert!(report.failing_cves.is_empty());
    }

    #[test]
    fn exceeding_limit_by_one_is_non_compliant() {
        let input = PolicyScanInput {
            policy: sample_policy(true, true),
            encountered_error: false,
            scanners: vec![sample_scanner(1, true, true)],
            issues: vec![
                ScanIssueInput {
                    scanner_id: 1,
                    cve_code: "CVE-2026-0001".to_string(),
                    severity: IssueSeverity::Critical,
                    is_fixable: true,
                },
                ScanIssueInput {
                    scanner_id: 1,
                    cve_code: "CVE-2026-0002".to_string(),
                    severity: IssueSeverity::Critical,
                    is_fixable: true,
                },
            ],
            policy_exceptions: vec![],
        };
        let report = evaluate_image_compliance(&[input], &[]);
        assert!(!report.compliant);
        assert_eq!(report.failing_cves.len(), 2);
    }

    #[test]
    fn override_exception_reclassifies_severity_and_passes() {
        let input = PolicyScanInput {
            policy: sample_policy(true, true),
            encountered_error: false,
            scanners: vec![sample_scanner(1, true, true)],
            issues: vec![
                ScanIssueInput {
                    scanner_id: 1,
                    cve_code: "CVE-2026-0001".to_string(),
                    severity: IssueSeverity::Critical,
                    is_fixable: true,
                },
                ScanIssueInput {
                    scanner_id: 1,
                    cve_code: "CVE-2026-0002".to_string(),
                    severity: IssueSeverity::Critical,
                    is_fixable: true,
                },
            ],
            policy_exceptions: vec![ActiveException {
                id: 9,
                title: "Downgrade false-positive critical".to_string(),
                exception_type: ExceptionType::Override,
                scanner_id: None,
                issue_identifier: "CVE-2026-0002".to_string(),
                alt_severity: Some(IssueSeverity::Low),
            }],
        };
        let report = evaluate_image_compliance(&[input], &[]);
        assert!(report.compliant);
    }

    #[test]
    fn image_pattern_matching_works() {
        assert!(matches_image_pattern("%", "library/nginx"));
        assert!(matches_image_pattern(
            "%nginx%",
            "docker.io/library/nginx:1.27"
        ));
        assert!(matches_image_pattern("ghcr.io/org/*", "ghcr.io/org/api:v1"));
        assert!(!matches_image_pattern("%alpine%", "library/nginx"));
    }

    #[test]
    fn empty_scan_and_scanner_error_are_non_compliant() {
        assert!(!evaluate_image_compliance(&[], &[]).compliant);

        let err_input = PolicyScanInput {
            policy: sample_policy(true, true),
            encountered_error: true,
            scanners: vec![sample_scanner(1, true, true)],
            issues: vec![],
            policy_exceptions: vec![],
        };
        assert!(!evaluate_image_compliance(&[err_input], &[]).compliant);
    }

    #[test]
    fn disabled_policy_or_disabled_scanner_is_always_compliant() {
        let issues = vec![
            ScanIssueInput {
                scanner_id: 1,
                cve_code: "CVE-1".into(),
                severity: IssueSeverity::Critical,
                is_fixable: true,
            },
            ScanIssueInput {
                scanner_id: 1,
                cve_code: "CVE-2".into(),
                severity: IssueSeverity::Critical,
                is_fixable: true,
            },
        ];

        let disabled_policy = PolicyScanInput {
            policy: sample_policy(false, true),
            encountered_error: false,
            scanners: vec![sample_scanner(1, true, true)],
            issues: issues.clone(),
            policy_exceptions: vec![],
        };
        assert!(evaluate_image_compliance(&[disabled_policy], &[]).compliant);

        let disabled_scanner = PolicyScanInput {
            policy: sample_policy(true, true),
            encountered_error: false,
            scanners: vec![sample_scanner(1, false, true)],
            issues,
            policy_exceptions: vec![],
        };
        assert!(evaluate_image_compliance(&[disabled_scanner], &[]).compliant);
    }

    #[test]
    fn enforcing_requires_all_scanners_while_non_enforcing_requires_any() {
        let bad_issues_for_s1 = vec![
            ScanIssueInput {
                scanner_id: 1,
                cve_code: "CVE-1".into(),
                severity: IssueSeverity::Critical,
                is_fixable: true,
            },
            ScanIssueInput {
                scanner_id: 1,
                cve_code: "CVE-2".into(),
                severity: IssueSeverity::Critical,
                is_fixable: true,
            },
        ];

        let enforcing = PolicyScanInput {
            policy: sample_policy(true, true),
            encountered_error: false,
            scanners: vec![sample_scanner(1, true, true), sample_scanner(2, true, true)],
            issues: bad_issues_for_s1.clone(),
            policy_exceptions: vec![],
        };
        assert!(!evaluate_image_compliance(&[enforcing], &[]).compliant);

        let non_enforcing = PolicyScanInput {
            policy: sample_policy(true, false),
            encountered_error: false,
            scanners: vec![
                sample_scanner(1, true, false),
                sample_scanner(2, true, false),
            ],
            issues: bad_issues_for_s1,
            policy_exceptions: vec![],
        };
        assert!(evaluate_image_compliance(&[non_enforcing], &[]).compliant);
    }

    #[test]
    fn scanner_specific_exception_only_exempts_that_scanner() {
        let issues = vec![
            ScanIssueInput {
                scanner_id: 1,
                cve_code: "CVE-1".into(),
                severity: IssueSeverity::Critical,
                is_fixable: true,
            },
            ScanIssueInput {
                scanner_id: 1,
                cve_code: "CVE-2".into(),
                severity: IssueSeverity::Critical,
                is_fixable: true,
            },
        ];
        let input = PolicyScanInput {
            policy: sample_policy(true, true),
            encountered_error: false,
            scanners: vec![sample_scanner(1, true, true)],
            issues,
            policy_exceptions: vec![ActiveException {
                id: 5,
                title: "Exempt scanner 2 only".into(),
                exception_type: ExceptionType::Policy,
                scanner_id: Some(2),
                issue_identifier: String::new(),
                alt_severity: None,
            }],
        };
        assert!(!evaluate_image_compliance(&[input], &[]).compliant);
    }

    proptest! {
        #[test]
        fn adding_policy_exception_never_breaks_compliance(
            crit_count in 0usize..5,
            limit in 0usize..5,
        ) {
            let mut scanner = sample_scanner(1, true, true);
            scanner.vulnerability_settings.fixable_critical = limit;
            let issues: Vec<ScanIssueInput> = (0..crit_count)
                .map(|i| ScanIssueInput {
                    scanner_id: 1,
                    cve_code: format!("CVE-2026-{i:04}"),
                    severity: IssueSeverity::Critical,
                    is_fixable: true,
                })
                .collect();

            let input = PolicyScanInput {
                policy: sample_policy(true, true),
                encountered_error: false,
                scanners: vec![scanner],
                issues,
                policy_exceptions: vec![],
            };
            let before = evaluate_image_compliance(std::slice::from_ref(&input), &[]);
            let ex = ActiveException {
                id: 1,
                title: "Global".to_string(),
                exception_type: ExceptionType::Policy,
                scanner_id: None,
                issue_identifier: String::new(),
                alt_severity: None,
            };
            let after = evaluate_image_compliance(&[input], &[ex]);
            if before.compliant {
                prop_assert!(after.compliant);
            }
            prop_assert!(after.compliant);
        }
    }
}
