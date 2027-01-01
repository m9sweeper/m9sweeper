---
id: image-scanning
order: 4
category: "Image Scanning"
title: "Automated Trivy Image Scanning & CycloneDX SBOMs"
summary: "PostgreSQL SKIP LOCKED job queue, persistent Trivy DB TTL cache, bulk Scan All, CycloneDX SBOM capture, \"Where is Package X Running?\" search, and CVE CSV export."
---

m9-dash enqueues image scan jobs into PostgreSQL scan_jobs (eliminating RabbitMQ). m9-trawler listen claims jobs atomically with FOR UPDATE SKIP LOCKED, sends 30s lease heartbeats, and skips redundant Trivy DB downloads within M9_TRIVY_DB_TTL_HOURS.

Inside PSS-restricted pods (readOnlyRootFilesystem: true), m9-trawler executes Trivy with current_dir, TMPDIR, and HOME directed to the writable /tmp/trivy-cache emptyDir, capturing both vulnerability reports and a full CycloneDX SBOM ("trivy image --format cyclonedx") stored in image_sboms and indexed in image_sbom_components.

In the Cluster → Images tab:
- Search across all clusters for affected libraries ("Where is Package X Running?", e.g. openssl < 3.0.15) via GET /api/sbom/search?package=openssl&ltVersion=3.0.15 — returning matching clusters, images, installed versions, PURLs, licenses, and affected running pods.
- Export per-image CycloneDX SBOM JSON via GET /api/clusters/{clusterId}/images/{imageId}/sbom?download=1 (application/vnd.cyclonedx+json) from either the Images table badge or the Image Inspect modal.
- Queue single images (+ Queue Scan), rescan individual images, or trigger bulk "Scan All" (POST /api/clusters/{clusterId}/images/scan-all).
- Click "Inspect" on any image to view individual persisted CVEs (image_scan_results_issues) with package, installed version, fixed version, and one-click Export CVEs CSV (/api/images/scan/issues/{id}/download).
