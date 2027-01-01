# m9sweeper v2 (Rust + Pure Svelte 5 + DaisyUI v5)

A minimal-dependency, high-performance Kubernetes security platform rewritten in **Rust** (`m9-dash`, `m9-trawler`, `m9-shared`) and **Pure Svelte 5 + Tailwind CSS v4 + DaisyUI v5**, targeting the **last 8 Kubernetes versions (`1.31`–`1.38`)** under **Pod Security Standards (`restricted`)**.

![m9sweeper v2 Walkthrough](docs/assets/m9sweeper-v2-demo.gif)

---

## Highlights

- **Ultra-Lean Supply Chain:**
  - **Backend:** Pure Rust (`unsafe_code = "forbid"`, **179 total normal crates** — down 24.5% after replacing `ldap3`, `lettre`, `serde_yaml_ng`/`unsafe-libyaml`, `rustls-pemfile`, `chacha20poly1305`, `rand`, `tracing-subscriber/env-filter`, and the umbrella `sqlx` crate with lean in-house safe-Rust LDAPv3 BER, async SMTP, YAML 1.2, `ring`-consolidated crypto, and direct `sqlx-core` + `sqlx-postgres`; zero OpenSSL, zero RabbitMQ, zero external Kubesec sidecar, banned-crate enforcement in [`deny.toml`](deny.toml)).
  - **Frontend & Docs:** Pure Svelte 5 + Vite + Tailwind CSS v4 + DaisyUI v5 with **zero runtime npm dependencies** (`"dependencies": {}`), pre-compressed with Brotli-11 & Gzip-9 (`73 kB` gzip JS including the 6-provider AI Copilot) and embedded directly inside `m9-dash`.
  - **Container Footprint & Zero-CVE Supply Chain:** Both `ghcr.io/m9sweeper/dash` (**~6 MB** layers, `5.9 MiB` static binary) and `ghcr.io/m9sweeper/trawler` (`2.9 MiB` static binary + digest-pinned 0-CVE Trivy) run on pure **`FROM scratch`** (0 OS packages, 0 shell, UID/GID `10050`, `readOnlyRootFilesystem: true`, native shell-free `HEALTHCHECK` subcommands, native `tokio-rustls` HTTPS) with **0 Trivy vulnerabilities across ALL severities** on both container images, **0 Cargo.lock / npm lockfile CVEs**, **0 secrets**, and **0 Trivy misconfigurations** across Dockerfiles and Helm templates.
- **Full Kubernetes Security Suite:**
  - **In-Browser AI Security Copilot (Human-in-the-Loop):** Right-docked, resizable AI analyst and remediation planner running **100% in-browser** (zero backend proxy, settings/keys in `localStorage`) supporting **WebLLM** (`Qwen3.5 4B` & `9B` via WebGPU), **OpenRouter** (`openrouter/free` default + live `:free` discovery), **Ollama**, **Google Gemini**, **Anthropic Claude**, and **OpenAI**. Tier-1 read tools run automatically; Tier-2 mutating actions require explicit **Plan → Approve → Execute** human approval with per-step toggles, RBAC pre-flight, and immutable `audit_logs`.
  - **Trivy Image Scanning, CycloneDX SBOM Inventory & "Where is Package X Running?" Search** (`m9-trawler` tri-mode `listen` / `scan` / `k8s-scan`, PostgreSQL `FOR UPDATE SKIP LOCKED` job queue, bulk `Scan All`, persisted CVE tables + CSV export, CycloneDX SBOM capture + cross-cluster version-aware package search `/api/sbom/search?package=openssl&ltVersion=3.0.15` + per-image CycloneDX JSON export, PSS-`restricted` `/tmp/trivy-cache`, pure-Rust AWS ECR SigV4 / GCR / AZCR / Basic auth).
  - **Kubernetes RBAC & Pod Security Admission (PSA) Posture Audit** (`cluster:sync` flags `ClusterRoleBinding`s granting `cluster-admin` or wildcard `*` permissions and namespaces missing `pod-security.kubernetes.io/enforce=restricted`, surfaced in Cluster Summary, `/api/clusters/{id}/posture-audit`, and AI Copilot `get_posture_audit`).
  - **Validating Admission Webhook (`AdmissionReview v1` over Native Rustls HTTPS `:443 -> :8443`)** inspecting `containers`, `initContainers`, and `ephemeralContainers`, blocking both unscanned and scanned non-compliant images with HTTP `403` and recording `cluster_events`.
  - **Policies & 5-Tier Exceptions** (including `Override` severity reclassification via `altSeverity`, `READ_ONLY` review workflow, comments, and Automatic Temporary Exceptions).
  - **OPA Gatekeeper v3 (`templates.gatekeeper.sh/v1`)** with embedded Rego v1 `targets[].code` blueprints, live cluster status discovery, one-click template deploy, `dryrun`/`warn`/`deny` enforcement actions, and full Template/Constraint CRUD.
  - **Native Pure-Rust Kubesec** scoring in-process (zero external sidecar).
  - **Project Falco Runtime Security & Bulkhead** (`dash.falco.bulkhead=true` → `M9_SERVER_MODE=falco-only`), scoped `ignore`/`silence` rules, throttled SMTP alerts, related anomaly occurrences, **kube-bench CIS**, **Cluster Pentest (`trivy k8s` + legacy `kube-hunter` compat)**.
  - **Multi-Cluster Live Drift, SARIF 2.1.0 & 5-Section Printable Security Audit Report**, **6-Component Live Health Probes + One-Click Install Guides**, **24 v1-compatible Prometheus gauges**, **OAuth2/OIDC PKCE**, **14-field LDAP**, and **zero-seqscan verified PostgreSQL 19 indexes** (`0002_query_indexes.sql` + `0003_sbom_and_posture.sql`, 28 `EXPLAIN`-verified queries).
  - **Embedded Documentation** at `/docs/` (24 searchable guides) and **OpenAPI 3.1** at `/api/openapi.json` & `/doc/`.

---

## Quick Start (Kubernetes `1.31`–`1.38` via Helm 3)

```bash
kubectl create namespace m9sweeper-system
kubectl label namespace m9sweeper-system pod-security.kubernetes.io/enforce=restricted

helm upgrade --install m9sweeper ./charts/m9sweeper \
  --namespace m9sweeper-system \
  --set global.encryptionKey="$(openssl rand -hex 32)" \
  --set global.apiKey="m9s_trawler.$(openssl rand -hex 16)" \
  --set dash.validatingWebhook.enabled=true \
  --set dash.falco.bulkhead=true \
  --set trivyK8s.enabled=true
```

Then port-forward and open `http://localhost:3000`:

```bash
kubectl -n m9sweeper-system port-forward svc/m9sweeper-dash 3000:3000
```

---

## Local Development & Automated Testing (Linux / WSL 2)

1. **Bootstrap Linux / WSL 2 tooling** (Docker Engine CE, Rust `1.100.1`, Node 24, `kubectl`, `helm`, `k3d`, `kubeconform`, `trivy`):
   ```bash
   bash scripts/bootstrap-wsl.sh
   ```
2. **Run Rust unit, property & router tests + Clippy:**
   ```bash
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   ```
3. **Run Frontend & Docs checks, Vitest & production builds:**
   ```bash
   (cd frontend && npm run check && npm test && npm run build)
   (cd docs && npm run check && npm run build)
   ```
4. **Run live PostgreSQL 19 + `m9-dash` + Playwright E2E suite:**
   ```bash
   bash scripts/run-live-e2e.sh
   ```
5. **Run the 8-version Kubernetes Helm + `kubeconform` schema matrix (`1.31`–`1.38`) and live `k3d` full-cluster E2E matrix:**
   ```bash
   TIERS=unit bash tests/k8s-matrix/run-matrix.sh
   bash scripts/run-k3s-e2e-matrix.sh
   ```
   GitHub Actions CI ([`.github/workflows/rewrite-ci.yaml`](../.github/workflows/rewrite-ci.yaml)) runs the entire pipeline on standard free-tier `ubuntu-latest` runners (≤ 2.2 GiB peak RAM per job) using stripped `k3d`, [`charts/m9sweeper/values-ci.yaml`](charts/m9sweeper/values-ci.yaml), pre-built `FROM scratch` image artifacts, and single-worker Chromium (`--workers=1`).

---

## Architecture & Specifications

- Agent & Contributor Guidelines: [`AGENTS.md`](AGENTS.md)
- Complete 7-Part Technical Specification: [`specification/README.md`](specification/README.md)
- Embedded Documentation Source: [`docs/src/content/guides.ts`](docs/src/content/guides.ts)
- Helm Chart: [`charts/m9sweeper/`](charts/m9sweeper/)

## License

Apache License 2.0
