---
id: reports
order: 16
category: "Reporting & Audit"
title: "Vulnerability Reports, Multi-Cluster Drift Diffs, SARIF 2.1.0 & Security Audit Report"
summary: "Streaming CSV exports, worst images, historical trends, added/fixed remediation diffs, SARIF 2.1.0, and printable executive Security Audit Report."
---

All reports are available under /api/reports/* and the Cluster Workspace → Reports tab, including:
- Vulnerability Export (+ CSV download)
- Running Vulnerabilities (+ CSV download)
- Historical Vulnerabilities Trend
- Worst Images Ranking
- Multi-Cluster Live Drift & Remediation Diff (GET /api/reports/vulnerability-difference) — compares earliest vs latest scans per image to list newly added vs remediated/fixed CVEs plus multi-cluster posture drift comparison.
- SARIF 2.1.0 Export (GET /api/reports/sarif?clusterId={id}) — ready for direct upload to GitHub Code Scanning and GitLab Security Dashboards.
- 5-Section Printable Security Audit Report (GET /api/reports/security-audit-report?clusterId={id} for @media print HTML, or &format=json for machine-readable JSON).
