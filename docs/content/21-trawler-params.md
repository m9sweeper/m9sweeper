---
id: trawler-params
order: 21
category: "Reference"
title: "m9-trawler Parameters & Cloud Registry Auth"
summary: "Zero-shell Trivy execution with GOMEMLIMIT/GOMAXPROCS controls, automatic layer-cache pruning, and pure-Rust AWS ECR SigV4, GCR, AZCR, and Basic auth."
---

Modes:
- m9-trawler listen — Cluster worker claiming PostgreSQL SKIP LOCKED scan jobs over HTTP/HTTPS
- m9-trawler scan — Standalone CI/CD pipeline scanner
- m9-trawler k8s-scan — Scheduled cluster posture/pentest scanner via trivy k8s

Environment Variables (both Helm M9_* and legacy M9SWEEPER_* names supported):
- M9_DASH_URL / M9SWEEPER_URL
- M9_API_KEY / M9SWEEPER_API_KEY
- M9_TRIVY_CACHE_DIR / TRIVY_CACHE_DIR (default /tmp/trivy-cache)
- M9_TRIVY_DB_TTL_HOURS / TRIVY_DB_TTL_HOURS (default 6)
- M9_TRIVY_MAX_SCAN_CACHE_MB (default 512; automatically prunes fanal layer cache while preserving the DB)
- M9_TRIVY_SKIP_JAVA_DB (default false; true in values-ci.yaml; always skipped for CycloneDX SBOM enumeration)
- M9_PARALLEL_SCANNERS / TRAWLER_PARALLEL_SCANNERS (default 1; scale replicas or raise limits.memory/GOMEMLIMIT before increasing)
- TOKIO_WORKER_THREADS (default 2), GOMEMLIMIT (Helm default 1200MiB), GOMAXPROCS (Helm default 1)
- M9_TRIVY_SERVER_URL / TRIVY_SERVER_URL (optional remote Trivy server)
