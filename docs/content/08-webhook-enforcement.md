---
id: webhook-enforcement
order: 8
category: "Image Scanning"
title: "Validating Admission Webhook (v1 over Native Rustls HTTPS)"
summary: "Inspect containers, initContainers, and ephemeralContainers at Pod admission time and block unscanned or non-compliant workloads."
---

POST /api/clusters/{clusterId}/validation (served over native Rustls HTTPS on Service port 443 -> container port 8443) evaluates Kubernetes AdmissionReview v1 in under 50ms p99 without blocking on Trivy.

When enforcement is enabled for a cluster (Cluster → Info → Validating Admission Webhook):
- Unscanned images are queued at priority 10 and blocked with HTTP 403 ("Blocked by m9sweeper: ... unscanned image(s)").
- Scanned non-compliant images (critical_issues > 0 without an active policy exception) are blocked with HTTP 403 ("Blocked by m9sweeper: ... non-compliant image(s)").
- Every block is automatically recorded in cluster_events (type: admission_deny) and visible on the Cluster Summary tab.
- Set ADMISSION_CONTROLLER_DEFAULT_ACTION=allow or deny to control fail-open vs fail-closed behavior if cluster lookup fails.
