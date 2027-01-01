---
id: testing-matrix
order: 24
category: "Contributing"
title: "Local WSL2 & Kubernetes 1.31–1.38 (8-Version) Test Matrix"
summary: "Automated Rust unit, PostgreSQL 19 EXPLAIN index, Playwright E2E, Helm kubeconform (1.31–1.38), and live k3d full-cluster verification."
---

## 1. Standalone Live Stack (PostgreSQL 19 + Mailpit + OpenLDAP + Chromium)

```bash
bash scripts/run-live-e2e.sh
```

Runs the 28-query PostgreSQL 19 `EXPLAIN` index verification test and the full Playwright E2E suite (including CycloneDX SBOM search/export, RBAC/PSA posture audit, and AI Copilot HITL).

## 2. 8-Version Kubernetes Schema & Helm Matrix (`1.31`–`1.38`)

```bash
TIERS=unit VERSIONS=1.31,1.32,1.33,1.34,1.35,1.36,1.37,1.38 bash tests/k8s-matrix/run-matrix.sh
```

Runs `helm lint --strict` (both default `values.yaml` and `values-ci.yaml`) and `kubeconform -strict` across all 8 latest Kubernetes releases (`1.31.0` through `1.38.0`).

## 3. Live Multi-Version Kubernetes Cluster Matrix (`k3d` / `rancher/k3s` `1.31`–`1.38`) & GitHub Free-Tier CI

```bash
VERSIONS=1.31,1.32,1.33,1.34,1.35,1.36,1.37,1.38 bash scripts/run-k3s-e2e-matrix.sh
```

The GitHub Actions workflow (`.github/workflows/ci.yaml`) runs **100% on standard free-tier `ubuntu-latest` runners** (2 vCPU / 7 GiB RAM / 14 GiB disk) by isolating unit/lint, PostgreSQL/SMTP/LDAP + UI E2E, `FROM scratch` musl image packaging (~90 MB compressed artifact), and per-K8s-version `k3d` E2E jobs (stripped k3s without traefik/servicelb/metrics-server/local-storage, `charts/m9sweeper/values-ci.yaml`, single-replica Gatekeeper with `256Mi` limits, and single-worker Chromium with `--disable-dev-shm-usage` — peaking at **~1.5–2.2 GiB RAM per job**).

For each Kubernetes version, the harness creates a fresh PSS-`restricted` cluster, installs the Helm chart, and verifies:
- Live in-cluster `cluster:sync` with RBAC (`cluster-admin` / wildcard `*`) and PSA `restricted` posture audit findings
- Real `kube-apiserver` `ValidatingWebhookConfiguration` over native Rustls HTTPS blocking `kubectl run`
- Real in-cluster `m9-trawler` Trivy CVE + CycloneDX SBOM scan of `alpine:3.21` and live `/api/sbom/search` verification
- Real Falco Bulkhead isolation (`404` on `/api/clusters`) and `?key=` event ingestion
- Real OPA Gatekeeper Helm install, CRD discovery, Rego v1 `ConstraintTemplate` deploy, and `Constraint` CRUD
- Full Playwright Chromium E2E suite (`--workers=1`) against the live in-cluster service

## 4. Zero-Framework Markdown Docs Compiler

```bash
node docs/build.mjs --check   # Validate Markdown frontmatter & content
node docs/build.mjs           # Build pre-compressed embedded docs/dist/
node docs/build.mjs --site    # Build standalone GitHub Pages site in docs/site/
```
