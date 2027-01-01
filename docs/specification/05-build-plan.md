# 05 — Detailed Build Plan & Execution Order

> **Scope:** Step-by-step execution roadmap for building `/rewrite` from zero to production release, decomposed into 10 phases and 42 concrete work packages (WPs) with file targets, parallelism guidance, and mandatory verification gates.

---

## 1. Execution Dependency Graph

```mermaid
flowchart TD
    P0["Phase 0: Workspace, Tooling & Dev Stack"] --> P1["Phase 1: Schema, Crypto, Auth, RBAC & Org Core"]
    P1 --> P2["Phase 2: Clusters, K8s Discovery & Workloads"]
    P1 --> P3["Phase 3: Compliance Engine, Policies, Exceptions & Webhook"]
    P2 --> P3
    P3 --> P4["Phase 4: Scan Queue & m9-trawler Worker"]
    P2 --> P5["Phase 5: Gatekeeper v1, Native Kubesec, Falco & kube-bench"]
    P3 --> P6["Phase 6: All 8 Reports, Audit Export & Prometheus Metrics"]
    P5 --> P6
    P1 --> P7A["Phase 7A: Svelte 5 Shell, Components & Auth/Org Pages"]
    P6 --> P7B["Phase 7B: Svelte 5 Cluster, Tool & Report Pages + build.rs embed"]
    P7A --> P7B
    P4 --> P8["Phase 8: Distroless Dockerfiles, Helm Charts (1.34–1.38) & Playwright E2E"]
    P7B --> P8
    P8 --> P9["Phase 9: K8s 1.34–1.38 Matrix Certification & Automated Docs"]
```

*Note:* Once **Phase 1** completes, **Phase 7A** (Frontend shell, component library, Auth/Org screens) can run in parallel with **Phases 2–6** (Backend domain & integrations), and **Phase 4** (`m9-trawler`) can run in parallel with **Phase 5** (Security tools).

---

## 2. Granular Work Packages & Phase Exit Gates

### Phase 0 — Workspace Bootstrap, Security Guardrails & Local Dev Stack
- **WP-0.1 — Cargo Workspace & Toolchain:** Create `/rewrite/Cargo.toml`, `rust-toolchain.toml` (`1.100.x`), `deny.toml` (banning `openssl-sys`, `native-tls`, `aws-sdk-*`), `.cargo/config.toml`, and empty crate skeletons (`crates/m9-shared`, `crates/m9-dash`, `crates/m9-trawler`) with release profile (`lto = "thin"`, `strip = "symbols"`, `opt-level = "s"`).
- **WP-0.2 — Pure Svelte 5 + Vite + Tailwind v4 + DaisyUI v5 Scaffold:** Initialize `/rewrite/frontend/` (zero SvelteKit, zero runtime `"dependencies": {}`, ~25-line Runes History API router, `svelte-check`, `vitest`, build-time `.br`/`.gz` pre-compression script).
- **WP-0.3 — Docker / Podman Local Dev & Test Stack:** Create `/rewrite/docker/compose.yaml` (PostgreSQL 19 + Mailpit SMTP sink + OpenLDAP test container seeded with `example.ldif` + local OCI registry) plus root helper scripts (`scripts/dev-env.sh` / `.ps1`) auto-detecting `docker` or `podman`.
- **WP-0.4 — GitHub Actions CI & Multi-K8s Test Matrix Skeleton:** Upgrade workflows to `actions/checkout@v4`, `upload-artifact@v4`, `cargo fmt`, `cargo clippy -- -D warnings`, `cargo deny check`, `cargo audit`, `svelte-check`, and matrix scaffolding for automated **unit, integration, and E2E testing across K8s 1.34, 1.35, 1.36, 1.37, and 1.38**.
- **Exit Gate 0:** `cargo check --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo deny check`, `npm --prefix frontend run build && npm --prefix frontend run check` all pass cleanly.

---

### Phase 1 — Database Schema, Crypto, Auth, RBAC & Organization Core
- **WP-1.1 — Baseline SQLx Migration & DB Pool:** Author `crates/m9-dash/migrations/0001_initial_schema.sql` (all 45 tables + indexes from Doc 02), `crates/m9-dash/src/db/pool.rs`, cgroup-aware Tokio thread setup, and `m9-dash cli database:{wait,check,migrate}`.
- **WP-1.2 — Crypto & Secrets Layer:** Implement `crates/m9-dash/src/auth/crypto.rs`: Argon2id password hashing (+ optional `legacy-bcrypt` auto-upgrade), XChaCha20-Poly1305 AEAD encrypt/decrypt for DB secrets (`M9_ENCRYPTION_KEY`), constant-time SHA-256 API key hashing (`m9s_<prefix>.<secret>`).
- **WP-1.3 — Axum Foundation, Error Handling, Static OpenAPI & Audit Middleware:** Implement `AppState`, typed `AppError` (`std::error::Error`), static OpenAPI 3.1 contract at `/api/openapi.json` + `/doc/`, structured `tracing` JSON logs, CSRF Origin check, login rate limiter, and transactional `audit_logs` helper.
- **WP-1.4 — Auth, Opaque DB Sessions, RBAC Extractors & Account Flows:** Implement `AuthPrincipal` + role extractors (`SuperAdmin`, `AdminOrAbove`, `AnyUser`, `Trawler`, `ServiceKey`), `HttpOnly` opaque revocable DB `sessions` cookies, local login, logout (instant DB revocation), change password, reset password, account activation, `m9-dash cli users:init`.
- **WP-1.5 — External SSO (OAuth2/OIDC + 14-Field LDAP):** Implement PKCE OAuth2/OIDC flows (Google, Microsoft Entra ID form-post & query, Generic OIDC, `allowedUserDomains` + `READ_ONLY` auto-provisioning), feature-flagged `ldap3` (`rustls`) bind + all 14 LDAP config fields with group-override precedence, and `/auth/sign-on-method/providers` CRUD.
- **WP-1.6 — Users, API Keys, Audit Logs, Site Settings, Email, File Storage & Interactive `/doc/`:** Implement `/api/users/*`, `/api/api-key/*`, `/api/audit-logs/*` (streaming CSV), `/api/settings/site/*`, `/common/get-config`, `/common/file-management/*` (local PVC + pure-Rust SigV4 S3), SMTP (`lettre` `rustls`) + SendGrid + system error email reporting, interactive OpenAPI UI at `/doc/`, and `--mode=falco-only` bulkhead server mode.
- **Exit Gate 1:** `sqlx::test` integration suite passes with **100% RBAC matrix coverage** (`Unauth`, `RO`, `ADM`, `SA`) across all Phase 1 endpoints + live OpenLDAP container group-mapping test + OAuth2 domain-allowlist test (`wiremock`) + encrypted-at-rest DB verification + streaming audit CSV test.

---

### Phase 2 — Clusters, Kubernetes Dynamic Client & Workload Discovery
- **WP-2.1 — Shared Image Reference Parser (`m9-shared`):** Implement canonical Docker/OCI reference parser (`host`, `path`, `name`, `tag`, `digest`, default `docker.io`/`library` normalization, registry alias resolution) with exhaustive unit + `proptest` coverage.
- **WP-2.2 — In-House Typed Kubernetes REST Client (`reqwest` + `rustls`):** Implement `crates/m9-dash/src/k8s/client.rs` (~250 lines, zero `kube`/`k8s-openapi` crates) supporting in-cluster SA token/CA, encrypted stored kubeconfig YAML, `POST /api/clusters/test-service-account` (`GET /version` + `SelfSubjectAccessReview`), and `ValidatingWebhookConfiguration` `v1` lifecycle (`activate-webhook`).
- **WP-2.3 — Cluster Groups, Clusters, Tags & Cluster Events APIs:** Implement `/api/cluster-groups/*`, `/api/clusters/*`, `/api/tags/*`, `/api/clusters/{id}/events`, and `m9-dash cli cluster:seed`.
- **WP-2.4 — Paginated Cluster Scraper, History Snapshots & Multi-K8s Integration Harness:** Implement `cluster:sync` using paginated K8s REST `?limit=500&continue=` scraping Namespaces, Deployments, Pods (`containers` + `initContainers` + `ephemeralContainers`), and Running Images; implement `populate:kubernetes-history`, all `/api/namespaces/*`, `/api/deployments/*`, `/api/k8s-pods/*`, `/api/k8s-images/*` endpoints, and **K8s-version-parameterized Rust integration tests** (`crates/m9-dash/tests/k8s_integration.rs`).
- **Exit Gate 2:** Automated unit tests (K8s 1.34–1.38 resource/discovery fixtures) AND live Rust integration tests (`k8s_integration.rs`) pass against real local `k3d`/`kind` clusters across **oldest (1.34) and latest (1.38)** K8s versions verifying `TokenRequest` auth, `SelfSubjectAccessReview`, paginated scrape, and historical snapshots.

---

### Phase 3 — Compliance Engine, Policies, Scanners, Exceptions & Admission Webhook
- **WP-3.1 — Pure-Rust Compliance Engine (`m9-shared::compliance`):** Implement `evaluate_image_compliance()` and `ComplianceResultMap` per §3.1 of Doc 03 (consistent `count <= limit` boundary, enforcement `all()` vs non-enforced `any()`, **`Override` `alt_severity` re-classification**, 5-tier exception precedence, and **automatic temporary exception creation + admin email on nightly rescans**). Port and expand all test cases from v1's `policy.compliance.spec.ts` + add `proptest` invariants.
- **WP-3.2 — Docker Registries, Policies, Scanners, Exceptions & Comments APIs:** Implement `/api/docker-registries/*` (+ `registries:init`), `/api/policies/*` (`temp_exception_enabled` + `temp_exception_days`), `/api/scanners/*`, `/api/exceptions/*` (`policy` / `override` / `gatekeeper` types, forcing `review` status for `RO` creators + `exceptions:init` + `sync:exception-status`), and `/api/comments/*`.
- **WP-3.3 — Image Inventory & Scan Results APIs:** Implement all `/api/clusters/{id}/images/*` endpoints and `/api/images/scan/issues/{id}` (+ streaming CSV `/download`), ensuring `RO` can view scanner details & download CSVs cleanly.
- **WP-3.4 — Kubernetes Admission Webhook `v1`:** Implement `POST /api/clusters/{clusterId}/validation` inspecting `containers`, `initContainers`, and `ephemeralContainers`, resolving registry aliases, queuing high-priority scan jobs for unscanned images, applying unscanned & `override` exceptions, respecting `ADMISSION_CONTROLLER_DEFAULT_ACTION` (`deny` | `allow`), evaluating pod compliance, and returning `AdmissionReview` `v1` in <50ms p99.
- **Exit Gate 3:** `proptest` compliance engine (covering `Override` `alt_severity` & temp exceptions) + full webhook allow/deny/exception/initContainer/ephemeralContainer integration tests + live K8s `1.34` & `1.38` `ValidatingWebhookConfiguration` `v1` integration tests + RBAC tests all pass.

---

### Phase 4 — Transactional Scan Queue & Dual-Mode `m9-trawler` Rust Worker
- **WP-4.1 — PostgreSQL `scan_jobs` Queue API:** Implement atomic `SKIP LOCKED` job enqueue/dedupe, `/api/trawler/jobs/claim`, `/heartbeat`, `/complete`, `/fail` (exponential backoff & dead-letter), and stale-lock recovery.
- **WP-4.2 — Pure-Rust AWS SigV4 & Registry Auth (`m9-trawler`):** Implement lightweight SigV4 signer + AWS ECR `GetAuthorizationToken` client, GCR RAII `TempCredFile` (`0600` + zero-on-drop), Azure ACR env mapping, and Basic auth.
- **WP-4.3 — Zero-Shell Trivy Runner, Persistent Cache & Tri-Mode CLI (`listen` + `scan` + `k8s-scan`):** Implement `tokio::process::Command::new("trivy")` runner (no shell), DB TTL caching (`--skip-db-update` within `TRIVY_DB_TTL_HOURS`), optional `--server` mode, **`m9-trawler listen`** (concurrent worker + 30s heartbeat + graceful `SIGTERM`), **`m9-trawler scan`** (standalone CI/CD mode with exit codes `0` compliant / `2` non-compliant / `1` error), **`m9-trawler k8s-scan`** (cluster misconfig/RBAC/pentest scanner replacing archived `kube-hunter`), and safe JSON parsers.
- **WP-4.4 — In-Process Advisory-Locked Cron Scheduler:** Implement `crates/m9-dash/src/cron/` using an in-house ~80-line 5-field cron matcher over `tokio::time::interval` + PostgreSQL `pg_try_advisory_lock` for all 5 scheduled jobs (`cluster:sync`, `populate:kubernetes-history`, `sync:exception-status`, `sync:gatekeeper-exceptions`, `retention:prune`), toggleable via `M9_CRON_ENABLED=true`.
- **Exit Gate 4:** Multi-worker concurrency test proves zero double-claims under parallel workers; end-to-end test scans a real image from a local Docker/Podman OCI registry in **both** `m9-trawler listen` and `m9-trawler scan` (asserting exit code `0` vs `2` on policy pass/fail) and verifies automatic temporary exception creation on newly failing rescans.

---

### Phase 5 — Security Tool Integrations (Gatekeeper `v1`, Native Kubesec, Falco, kube-bench, Pentest)
- **WP-5.1 — Native Pure-Rust Kubesec Engine (`m9-shared::kubesec`):** Implement all critical/passed/advise PodSpec scoring rules (supporting Pod, Deployment, DaemonSet, StatefulSet, ReplicaSet, Job, CronJob, multi-doc YAML) + `/api/kubesec/*` handlers.
- **WP-5.2 — OPA Gatekeeper `v1` Integration:** Implement REST discovery (`GET /apis/templates.gatekeeper.sh`) for `v1` (fallback `v1beta1`), read-only `ValidatingAdmissionPolicy` discovery, embedded Rego v1 blueprint library (`build.rs` `include_bytes!`), ConstraintTemplate & Constraint CRUD (enforcing `SA, ADM` on Constraint writes!), and safe in-memory Rego exception block patching (`sync:gatekeeper-exceptions`).
- **WP-5.3 — Falco IDS Ingestion, Rules & Throttled Alerts:** Implement `POST /api/falco/{clusterId}/create`, SHA-256 signatures, `ignore`/`silence`/`email` rule cache, cluster notification settings, throttled email alerts using configured `base_url`, 14-day signature counts, and streaming CSV export.
- **WP-5.4 — kube-bench (`v0.17+`) & Cluster Pentest (`trivy k8s` + legacy `kube-hunter`):** Implement `/api/kube-bench/*` ingestion + modern `batch/v1` manifest template generator (zero PSPs!) and `/api/cluster-pentest/*` + `/api/kubehunter/*` (supporting both `trivy k8s` JSON and legacy `kube-hunter` JSON with full RBAC guards fixed).
- **Exit Gate 5:** Unit + `sqlx::test` + live `k3d` Gatekeeper `v3.24` CRUD & violation test + mocked Falco/kube-bench ingestion tests all pass.

---

### Phase 6 — Reports, Security Audit Report & Prometheus Metrics
- **WP-6.1 — Vulnerability Reports Engine:** Implement all 7 data/streaming-CSV report endpoints (`vulnerability-export`, `running-vulnerabilities`, `historical-vulnerabilities`, `worst-images`, `vulnerability-difference` + CSV streams).
- **WP-6.2 — Security Audit Report:** Implement `GET /api/reports/security-audit-report` aggregating Cluster Info + Trivy + Native Kubesec + kube-bench + Pentest into structured JSON and clean printable HTML (`@media print`).
- **WP-6.3 — Prometheus Metrics & Health/Info:** Implement `/api/health`, `/api/info`, `/api/v1/metrics`, and `/api/metrics/environment` with all 24 exact v1 metric names & 30s cache + `MetricsGuard`.
- **Exit Gate 6:** Golden snapshot (`insta`) tests verify exact CSV headers/rows, Security Audit HTML output, and all 24 Prometheus metric series + streaming memory check on 50k synthetic CVE rows.

---

### Phase 7 — Complete Svelte 5 + DaisyUI v5 Frontend & Binary Embedding
- **WP-7.1 — Core SPA Plumbing & Component Library:** Implement `api/client.ts`, Runes stores (`auth`, `toast`, `site`), `DataTable`, `Modal`, `ConfirmDialog`, `ToastHost`, `SvgChart`, `JsonSchemaForm`, `YamlEditor`, `DateRangePicker`, `RoleGate`, `SeverityBadge`, `Icon`, plus all 4 layouts.
- **WP-7.2 — Public & Organization Pages:** Build all 6 public auth pages, Dashboard + Cluster Groups, Profile/Change Password/About, Users, Single Sign-On, Policies/Scanners, Exceptions + Comments, Docker Registries, Falco Org Rules, API Keys (one-time reveal), Audit Logs, and Site Settings.
- **WP-7.3 — Cluster, Workload, Tool & Report Pages:** Build Cluster Summary/Info (including modern TokenRequest SA Wizard), Images + Scan Results + Scanner CVE Details, Namespaces → Pods → Pod Details, Gatekeeper (`JsonSchemaForm` + Rego `YamlEditor` + Violations modal), Kubesec, Falco Events/Details/Settings, kube-bench, Cluster Pentest, and all 8 Report views.
- **WP-7.4 — Pre-Compressed `build.rs` Asset Embedding:** Wire `frontend/dist/` into `m9-dash` via `build.rs` `include_bytes!` serving pre-compressed `.br`/`.gz` with SPA `index.html` fallback and strict CSP/security headers.
- **Exit Gate 7:** `svelte-check`, `vitest` component tests, zero runtime npm dependencies verified (`package.json`), bundle budget verified (<100 KB gzipped initial load), and manual/automated smoke check in light & dark themes.

---

### Phase 8 — Hardened Containers, Modern Helm Charts (1.34–1.38) & Playwright E2E
- **WP-8.1 — Multi-Stage `distroless` Dockerfiles:** Author `docker/Dockerfile.dash` (Rust `musl` static + `frontend/build` + `docs/build` → `distroless/static:nonroot` UID 1050, ≤25 MB) and `docker/Dockerfile.trawler` (Rust `musl` static + SHA256-pinned Trivy v0.74+ → minimal non-root image).
- **WP-8.2 — Modern Helm Charts (`charts/`):** Author `m9sweeper`, `dash`, `trawler`, `trivy-k8s` (replacing archived `kube-hunter` using the `m9-trawler` image), `kube-bench`, and `postgres` (PostgreSQL 19 tuned) charts with `kubeVersion: ">=1.34.0-0"`, `values.schema.json` (legacy `licenseKey`/`instanceKey` removed), strict PSS `restricted` contexts, `networking.k8s.io/v1` Ingress + optional Gateway API `HTTPRoute` + optional Istio (`VirtualService`, `DestinationRule`, `Gateway`, `PeerAuthentication`), optional **Falco Bulkhead Deployment** (`falco.bulkhead: true`), in-cluster ValidatingWebhook `v1` supporting both **zero-config `lookup` self-signed TLS** and **optional `cert-manager` mode**, `ServiceMonitor`, fixed `PrometheusRule` alerts, and refreshed Grafana dashboard JSONs.
- **WP-8.3 — Playwright E2E Suite (`tests/e2e/`):** Rewrite all 22 legacy Selenium specs into Playwright 1.66+ using `data-testid` selectors + add 16 new bulletproof specs (total **38 E2E specs**, see Doc 06).
- **Exit Gate 8:** `helm lint --strict`, `kubeconform -strict` validation across K8s **1.34, 1.35, 1.36, 1.37, 1.38**, `trivy image --exit-code 1 --severity HIGH,CRITICAL` passes with **0 HIGH/CRITICAL CVEs** on both built images, and all 38 Playwright E2E specs pass.

---

### Phase 9 — Multi-Version K8s Certification (Unit + Integration + E2E), Automated Docs & Release
- **WP-9.1 — Full Automated Multi-Version K8s Test Matrix (1.34–1.38):** Author `tests/k8s-matrix/run-matrix.sh` & `.ps1` (Docker/Podman compatible) plus CI matrix workflow executing **all three automated test tiers across Kubernetes 1.34, 1.35, 1.36, 1.37, and 1.38**:
  1. K8s-version-parameterized **Unit & Schema Tests** (`cargo test` K8s 1.34–1.38 golden fixtures + `kubeconform` per K8s version),
  2. Live K8s-version **Integration Tests** (`crates/m9-dash/tests/k8s_integration.rs` against each live `k3d`/`kind` API server: `TokenRequest`, REST API discovery, scraping, Gatekeeper `v1`, `ValidatingAdmissionPolicy`, webhook `v1`, PSS `restricted`),
  3. Live K8s-version **End-to-End Tests** (full Helm install/upgrade + 38 Playwright E2E specs + `m9-trawler scan` + Ingress/Gateway/Istio/Bulkhead/External-Postgres permutations).
- **WP-9.2 — Complete Automated Documentation Website (`docs/`):** Build pure Svelte 5 + Vite static `/docs` site matching and surpassing **100% of legacy `docs/content/en/`** (including completed Monitoring & Alerting guides, client-side `/docs/search`, embedded `/doc/` OpenAPI UI, `m9-dash cli demo:seed`, auto-generated OpenAPI/Helm/CLI refs, Playwright light/dark screenshot capture `docs/scripts/capture-docs.ts`, and AI walkthrough drift audit). Embed `docs/dist/` into `m9-dash` at `/docs`.
- **WP-9.3 — Release & Supply-Chain Pipeline:** Multi-arch (`linux/amd64`, `linux/arm64`) builds (eliminating Apple Silicon Rosetta workarounds), SPDX SBOM generation, Cosign image signing, Helm chart OCI publishing, and v1→v2 migration verification (`m9-dash cli migrate:from-v1`).
- **Exit Gate 9:** **100% green unit, integration, and E2E matrix across all 5 K8s versions (`1.34`–`1.38`)**, `/docs` built & embedded with 100% legacy page parity + fresh screenshots, zero HIGH/CRITICAL CVEs, and memory/latency benchmarks within §5.1 of Doc 01 targets.
