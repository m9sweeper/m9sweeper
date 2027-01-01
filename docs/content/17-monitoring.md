---
id: monitoring
order: 17
category: "Monitoring & Alerting"
title: "Prometheus Metrics & Live Component Health Probes"
summary: "All 24 v1 Prometheus gauges (30s TTL cache) plus real-time 6-component cluster setup health probes."
---

GET /api/metrics/environment exposes all 24 exact v1 gauges (num_images_running, total_cves, num_critical_cves, kube_bench_passed_tests, kube_hunter_num_high_vulnerabilities, current_pod_compliance_percentage, etc.) backed by a 30-second in-memory TTL cache to prevent DB scraping storms.

GET /api/v1/metrics exposes Rust process metrics and PostgreSQL scan_jobs queue depth gauges.

GET /api/clusters/{clusterId}/health-probes (shown in Cluster → Info) runs real-time readiness checks across Kubernetes API connectivity, Admission Webhook Rustls TLS, Trawler worker queue & last scan, OPA Gatekeeper CRD discovery, Project Falco 24h events, and CIS kube-bench / trivy-k8s freshness — alongside one-click copyable Helm install commands.
