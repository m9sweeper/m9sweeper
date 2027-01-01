# 01 — Architecture, Stack, Kubernetes Matrix & Resource Optimization

> **Target Directory:** `/rewrite`  
> **Scope:** System architecture, strict minimal dependency policy, Kubernetes 1.34–1.38 compatibility specification, security hardening, and CPU/RAM footprint optimization.

---

## 1. Architectural Vision & Core Constraints

m9sweeper v2 replaces the legacy 3-runtime stack (Node.js/NestJS + Angular 17 + Java 17/GraalVM + RabbitMQ + Kubesec sidecar + Hugo) with a tightly integrated, low-footprint monorepo in `/rewrite`:

1. **Two static Rust binaries (`m9-dash` and `m9-trawler`)** built from a single Cargo workspace sharing a pure-Rust domain crate (`m9-shared`).
2. **One zero-runtime-dependency Svelte 5 + Tailwind CSS v4 + DaisyUI v5 SPA** compiled to static assets, pre-compressed at build time, and embedded directly inside `m9-dash`.
3. **One relational database (PostgreSQL 15–19)** that stores all operational/historical state *and* serves as the transactional scan job queue (`SELECT ... FOR UPDATE SKIP LOCKED`), eliminating RabbitMQ entirely.
4. **Native pure-Rust Kubesec scoring** inside `m9-shared`, eliminating the external Kubesec Go sidecar container.
5. **Full compatibility across the latest 5 Kubernetes minor versions: `1.34`, `1.35`, `1.36`, `1.37`, and `1.38`** (as of December 2026).

---

## 2. System Topology

```mermaid
flowchart TB
    subgraph Client["User / Admin / CI"]
        Browser["Browser (Svelte 5 + DaisyUI SPA)"]
        Prom["Prometheus / Grafana"]
    end

    subgraph ControlPlane["m9sweeper-system Namespace (PSS: restricted)"]
        Dash["m9-dash (Single Static Rust Binary)\n• Axum REST API + OpenAPI 3.1\n• AdmissionReview v1 Webhook\n• Embedded SPA + Embedded /docs\n• Native Rust Kubesec Engine\n• In-Process Cron (PG Advisory Locks)\n• Prometheus Metrics Exporter"]
        Trawler["m9-trawler (Rust Worker Binary)\n• Claims jobs via HTTPS\n• Zero-shell Trivy CLI exec\n• Persistent Trivy DB Cache / Server mode"]
        PG[("PostgreSQL 15–19\n• Operational + History Tables\n• scan_jobs Queue (SKIP LOCKED)\n• Advisory Locks")]
    end

    subgraph TargetClusters["Managed Kubernetes Clusters (v1.34–v1.38)"]
        K8sAPI["kube-apiserver\n(ValidatingWebhook v1 / REST Discovery)"]
        GK["OPA Gatekeeper v3.24+\n(templates.gatekeeper.sh/v1)"]
        Falco["Falco v0.45+\n(Modern eBPF → HTTP Webhook)"]
        Bench["kube-bench v0.17+\n(CronJob → POST JSON)"]
    end

    Browser -->|HTTPS + HttpOnly Cookie| Dash
    Prom -->|Scrape /api/v1/metrics & /api/metrics/environment| Dash
    Dash <-->|SQLx + rustls| PG
    Trawler <-->|HTTPS + X-API-Key| Dash
    K8sAPI -->|POST /api/clusters/:id/validation| Dash
    Dash <-->|In-House K8s REST Client + rustls + Paginated LIST| K8sAPI
    Dash <-->|Gatekeeper v1 CRDs| GK
    Falco -->|POST /api/falco/:id/create| Dash
    Bench -->|POST /api/kube-bench/:id| Dash
```

---

## 3. Target Technology & Version Matrix (December 2026)

| Layer | Technology | Target Version | Rationale |
|---|---|---|---|
| **Kubernetes Matrix** | Upstream K8s / k3s / kind | **1.34, 1.35, 1.36, 1.37, 1.38** | Covers active upstream window (1.36–1.38) + extended managed-cluster window (1.34–1.35) |
| **Rust Toolchain** | `rustc` / `cargo` | `1.100.x` (Edition 2024) | Pinned via `rust-toolchain.toml` |
| **HTTP Server** | `axum` + `tokio` + `tower-http` | `axum 0.8.x` | Native `/{param}` routes, zero-copy streaming responses, tiny footprint |
| **TLS Stack** | `rustls` + `webpki-roots` | `rustls 0.23+` | Pure Rust; **zero OpenSSL CVEs**; enables `FROM scratch` / `distroless` static binaries |
| **Database Driver** | `sqlx` | `0.9.x` | Compile-time checked PostgreSQL SQL, native migrations, `rustls` TLS |
| **Kubernetes Client** | In-house typed REST client over `reqwest` (`rustls`) | ~250 lines covering the ~12 K8s REST endpoints (`1.34`–`1.38+`); eliminates `kube` + `k8s-openapi` (~100+ crates) and avoids `k8s-openapi` version lock-in |
| **Database** | PostgreSQL | `15`–`19` (default chart: `19.x`) | Also backs `scan_jobs` queue, opaque revocable `sessions`, and advisory-locked cron |
| **Frontend Framework** | Pure **Svelte 5** + Vite | `Svelte 5.61+`, `Vite 6+` | Runes reactivity + ~60-line History API router (drops SvelteKit overhead) |
| **Styling & UI** | Tailwind CSS + DaisyUI | `Tailwind 4.3+`, `DaisyUI 5.8+` | Pure CSS Oxide engine, CSS-first `@theme`, semantic components, 0 runtime JS |
| **CVE Scanner** | Trivy CLI | `v0.74.0+` (SHA256-pinned) | Managed by `m9-trawler` with persistent DB caching |
| **Policy Engine** | OPA Gatekeeper | `v3.24.0+` (OPA v1.23+) | `templates.gatekeeper.sh/v1` + Rego v1 compatible |
| **Runtime IDS** | Falco | `v0.45.2+` | Modern eBPF driver + HTTP JSON webhook ingestion |
| **CIS Benchmark** | `kube-bench` | `v0.17.0+` | Latest CIS Kubernetes Benchmarks |
| **Manifest Scoring** | Built-in `m9-shared::kubesec` | Native Rust | Replaces external Kubesec Go sidecar completely |
| **E2E Testing** | Playwright | `1.66+` | Replaces WebdriverIO + Selenium + ChromeDriver |
| **Docs Site** | Pure **Svelte 5** + Vite + DaisyUI v5 | Embedded at `/docs` (`build.rs` `include_bytes!`) | Zero SvelteKit/Hugo overhead; shares frontend stack |

---

## 4. Strict Minimal-Dependency Policy

Security patching is only effortless when the dependency graph is small, flat, and audited. Every crate and npm package is governed by `deny.toml` (`cargo-deny`) and CI checks.

### 4.1 Approved Rust Workspace Dependencies

| Category | Crates | Feature Constraints |
|---|---|---|
| Async / HTTP | `tokio`, `axum`, `tower`, `tower-http`, `reqwest` | `default-features = false`; `rustls-tls` only — **ban `openssl-sys` and `native-tls` in `deny.toml`** |
| Database | `sqlx` | `default-features = false`, `features = ["runtime-tokio", "tls-rustls-webpki-roots", "postgres", "chrono", "uuid", "json", "migrate", "macros"]` |
| Serialization | `serde`, `serde_json`, `serde_yaml_ng` (or `saphyr`), `chrono`, `uuid` | Standard; single YAML parser |
| Crypto / Auth | `argon2`, `bcrypt` *(optional `legacy-bcrypt`)*, `chacha20poly1305`, `hmac`, `sha2`, `base64`, `rand`, `subtle` | Opaque DB-backed revocable sessions (no `jsonwebtoken`), AEAD secrets at rest, constant-time API key checks |
| Optional Auth / Mail | `ldap3` *(feature `ldap`)*, `lettre` *(feature `smtp`, `tokio1-rustls-tls`)* | Feature-flagged so minimal builds strip them completely |
| Observability | `tracing`, `tracing-subscriber` | Structured JSON logs |
| Allocator (Linux `musl`) | `mimalloc` *(optional `mimalloc` feature)* | Eliminates `musl` malloc multi-thread contention & RSS bloat |
| Dev / Test Only | `proptest`, `wiremock`, `insta` | Never compiled into release binaries |
| **Zero-Crate In-House Modules** | K8s REST client (`reqwest`), CLI arg parser (`std::env`), `build.rs` `include_bytes!` asset embedding, Prometheus text formatter, 5-field cron matcher, `std::error::Error` | Eliminates `kube`, `k8s-openapi`, `clap`, `rust-embed`, `prometheus-client`, `utoipa`, `jsonwebtoken`, `thiserror`, `croner` (~150–200 transitive crates saved!) |

### 4.2 Banned Dependencies (Enforced in `deny.toml` & CI)
- **Rust Banned:** `openssl`, `openssl-sys`, `native-tls`, `aws-sdk-*` (use ~120-line pure-Rust AWS SigV4 signer over `reqwest` for ECR `GetAuthorizationToken` and optional S3 PUT/GET), `lapin`/`amqprs` (RabbitMQ dropped), `actix-web` (single HTTP stack: `axum`), `diesel`/`sea-orm` (single DB layer: `sqlx`).
- **Frontend Banned:** Zero runtime packages in `frontend/package.json` `"dependencies": {}`. Specifically banned: Angular, Material, D3, Chart.js, ngx-charts, CodeMirror 5, FontAwesome, `date-fns`, `moment`, `lodash`, `jwt-decode`, `pdfmake`, `@ajsf`, `axios`.
  - **Use Web Platform + Svelte 5 instead:** `fetch`, `Intl.DateTimeFormat`, `Intl.RelativeTimeFormat`, `IntersectionObserver`, native `<dialog>`, CSS `@media print`, reactive Svelte `<svg>` charts, inline SVG icon components.

---

## 5. Runtime CPU, RAM & Container Optimization

### 5.1 Quantitative Footprint Targets

| Metric | Legacy v1 | v2 Target | How Achieved |
|---|---|---|---|
| `m9-dash` idle RSS | ~180–300 MB | **≤ 35 MB** | Static Rust binary, `mimalloc`, pre-compressed assets |
| `m9-dash` active RSS (1k pods) | ~350–600 MB | **≤ 120 MB** | Paginated K8s REST `LIST`, streaming CSV/SQLx responses |
| `m9-trawler` idle RSS | ~120–250 MB | **≤ 20 MB** | Static Rust worker; memory only rises during Trivy execution |
| RabbitMQ pod RSS | ~250–500 MB | **0 MB** | Replaced by PostgreSQL `SKIP LOCKED` `scan_jobs` table |
| Kubesec pod RSS | ~50–100 MB | **0 MB** | Replaced by pure-Rust scoring in `m9-shared::kubesec` |
| CronJob pod spikes | 4 separate K8s pods | **0 extra pods** | In-process `m9-dash` cron using `pg_try_advisory_lock` (optional K8s CronJob mode still supported) |
| `m9-dash` image size | ~450 MB (Node) | **≤ 25 MB** | Multi-stage `musl` static build + `gcr.io/distroless/static-debian12:nonroot` (or `scratch`) |
| `m9-dash` OS CVEs | Dozens | **0** | No libc/shell/package manager in final container |

### 5.2 Specific Low-Level Optimizations Built Into the Architecture
1. **Persistent Trivy DB Caching (Fixing v1's `--clear-cache` bug):**
   - v1 ran `trivy image --clear-cache` before *every single scan*, forcing ~80 MB DB re-downloads and complete layer re-extractions on every image.
   - v2 mounts a persistent `emptyDir` (or optional PVC) at `/var/cache/trivy`. `m9-trawler` checks DB age: if updated within `TRIVY_DB_TTL_HOURS` (default `6h`), it passes `--skip-db-update`; it only clears image layer cache (`trivy clean --scan-cache`) when disk usage exceeds a threshold (default 80%).
   - For multi-replica `m9-trawler` deployments, support `TRIVY_SERVER_URL` (`trivy image --server <url>`) so only one Trivy server holds the DB in memory/disk.
2. **O(1) Memory Streaming Exports & Paginated K8s Scrapes:**
   - All CSV downloads (`/api/reports/*/download`, `/api/falco/download`, `/api/audit-logs/download`, `/api/images/scan/issues/{id}/download`) stream directly from `sqlx::query(...).fetch(&pool)` into `axum::body::Body::from_stream(...)` — never buffering full result sets in memory.
   - All K8s REST cluster scrapes paginate with `?limit=500&continue=<token>` so large clusters never deserialize giant single JSON payloads.
3. **Build-Time Pre-Compressed Embedded Assets:**
   - `frontend/` and `docs/` build scripts emit `.br` (Brotli level 11) and `.gz` (Gzip level 9) sidecar files alongside static assets. `m9-dash` embeds them via a 25-line `build.rs` `include_bytes!` lookup table and serves matching `Content-Encoding` directly from memory with **zero runtime compression CPU** and `Cache-Control: public, max-age=31536000, immutable` on hashed bundles.
4. **Cgroup-Aware Tokio Runtime Sizing:**
   - In Kubernetes, a container with `limits.cpu: 500m` on a 64-core host causes Tokio's default `num_cpus` heuristic to spawn 64 worker threads (~128 MB wasted stack + CFS throttling).
   - `m9-dash` reads `TOKIO_WORKER_THREADS` (Helm default: `2`, or auto-derived from cgroup v2 `/sys/fs/cgroup/cpu.max`), keeping thread count matched to actual CPU quota.
5. **Release Compiler Profile (`Cargo.toml`):**
   ```toml
   [profile.release]
   lto = "thin"
   codegen-units = 1
   strip = "symbols"
   panic = "abort"
   opt-level = "s"
   ```
6. **Tuned Bundled PostgreSQL 19 Chart:**
   - Default bundled `postgres` chart ships sensible low-memory defaults (`shared_buffers=64MB`, `work_mem=4MB`, `max_connections=50`) with clean overrides for large multi-cluster deployments, keeping a full dev/homelab install under ~200 MB total RAM.
7. **Deployment Topologies, Falco Bulkhead & Native Multi-Arch (`arm64`):**
   - **Single-Cluster & Hub-and-Spoke:** Full support for both single-cluster deployments and hub-and-spoke multi-cluster topologies (one central `m9-dash` monitoring many remote spoke clusters).
   - **Optional Falco Bulkhead Deployment (`falco.bulkhead: true`):** Preserves v1's isolation mode by deploying a dedicated `m9-dash-falco` Deployment (`m9-dash serve --mode=falco-only`) + Service + ServiceMonitor + Ingress/HTTPRoute path routing for `/api/falco/*` so high-volume Falco bursts cannot saturate main UI or admission webhook latency.
   - **First-Class Multi-Arch (`linux/amd64` + `linux/arm64`):** Native Rust & Trivy `arm64` images eliminate v1's Apple Silicon Rosetta emulation requirement (`FAQ.md`).
   - **Pure Open-Source Configuration:** Legacy commercial `dash.init.licenseKey` and `dash.init.instanceKey` stubs are removed completely.
   - **Trivy K8s Replaces Archived `kube-hunter`:** `charts/trivy-k8s` runs `trivy k8s` using the **exact same SHA256-pinned Trivy image (`m9-trawler`)** with zero new dependencies to patch, while preserving legacy `kube-hunter` report viewing/ingestion compatibility.

---

## 6. Kubernetes Compatibility Specification (`v1.34` – `v1.38`)

### 6.1 Removed / Deprecated API Remediation

| Resource / Feature | Legacy v1 State | v2 Requirement (K8s 1.34–1.38) |
|---|---|---|
| `PodSecurityPolicy` (`policy/v1beta1`) | Present in `kube-bench` & `kube-hunter` charts (**removed in 1.25**) | **Completely removed.** Namespaces use Pod Security Admission labels (`pod-security.kubernetes.io/enforce: restricted` for `m9sweeper-system`). |
| `CronJob` (`batch/v1beta1`) | Fallback branches in `dash`, `kube-bench`, `kube-hunter` (**removed in 1.25**) | Strictly `batch/v1`. |
| `Ingress` (`extensions/v1beta1`, `networking.k8s.io/v1beta1`) | Fallback branches + deprecated `kubernetes.io/ingress.class` annotation | Strictly `networking.k8s.io/v1` with `spec.ingressClassName`, **plus optional Gateway API (`gateway.networking.k8s.io/v1` `HTTPRoute`) and optional Istio (`networking.istio.io/v1` `VirtualService`, `DestinationRule`, `Gateway`, `PeerAuthentication`)**. |
| `ValidatingWebhookConfiguration` | `admissionReviewVersions: ["v1", "v1beta1"]`, required public Ingress URL (broke on private AKS/GKE without nginx proxy script) | Strictly `admissionReviewVersions: ["v1"]`. Default uses **in-cluster `clientConfig.service`** with **two TLS modes**: (1) **Zero-config default:** Helm `genSelfSignedCert` guarded by `lookup` (no cert churn on `helm upgrade`), and (2) **Production `cert-manager` mode:** `cert-manager.io/v1` `Certificate` + `cert-manager.io/inject-ca-from` annotation. External `url` / hub-and-spoke proxy remains optional. Configurable `ADMISSION_CONTROLLER_DEFAULT_ACTION` (`deny` \| `allow`). |
| ServiceAccount Auth | Assumed auto-generated legacy SA Secret tokens (**disabled in 1.24+**) | Use `authentication.k8s.io/v1` `TokenRequest` API & projected ServiceAccount tokens. Service Account Wizard generates modern RBAC + `kubectl create token` / short-lived or explicitly bound Secret YAML. |
| OPA Gatekeeper CRDs | Hardcoded `v1beta1.templates.gatekeeper.sh` | Dynamic REST API discovery (`/apis/templates.gatekeeper.sh`) preferring `v1` (Gatekeeper v3.24+ / OPA v1.23+), `constraints.gatekeeper.sh/v1beta1`. In-memory Rego exception block patching (zero disk writes). |
| Native K8s Admission Policies | Not supported | Read-only discovery of `admissionregistration.k8s.io/v1` `ValidatingAdmissionPolicy` resources in Cluster Summary / Gatekeeper view. |
| `pod.metadata.selfLink` | Used in pod compliance DTOs (**removed in 1.20+**) | Removed completely; pods keyed by `(cluster_id, namespace, name, uid)`. |
| Webhook Container Coverage | Only checked `pod.spec.containers` | Must check **`containers`, `initContainers`, and `ephemeralContainers`**. |
| Pod Security Standard | Non-root UID 1050, writable rootfs | Strict **PSS `restricted`**: `runAsNonRoot: true`, `runAsUser: 1050`, `runAsGroup: 1050`, `readOnlyRootFilesystem: true`, `allowPrivilegeEscalation: false`, `capabilities.drop: ["ALL"]`, `seccompProfile.type: RuntimeDefault`. |
| Chart `kubeVersion` | `>=1.16.0-0` | `>=1.34.0-0` with `values.schema.json` enforced via Helm validation. |

### 6.2 Least-Privilege RBAC (`ClusterRole` for `m9-dash`)
```yaml
rules:
  - apiGroups: [""]
    resources: ["namespaces", "pods", "nodes"]
    verbs: ["get", "list", "watch"]
  - apiGroups: [""]
    resources: ["events"]
    verbs: ["get", "list", "watch", "create"]
  - apiGroups: ["apps"]
    resources: ["deployments", "daemonsets", "statefulsets", "replicasets"]
    verbs: ["get", "list", "watch"]
  - apiGroups: ["apiregistration.k8s.io"]
    resources: ["apiservices"]
    verbs: ["get", "list", "watch"]
  - apiGroups: ["templates.gatekeeper.sh"]
    resources: ["constrainttemplates", "constrainttemplates/status", "constrainttemplates/finalizers"]
    verbs: ["get", "list", "watch", "create", "update", "patch", "delete"]
  - apiGroups: ["constraints.gatekeeper.sh"]
    resources: ["*"]
    verbs: ["get", "list", "watch", "create", "update", "patch", "delete"]
  - apiGroups: ["admissionregistration.k8s.io"]
    resources: ["validatingwebhookconfigurations"]
    verbs: ["get", "list", "watch", "create", "update", "patch", "delete"]
  - apiGroups: ["admissionregistration.k8s.io"]
    resources: ["validatingadmissionpolicies", "validatingadmissionpolicybindings"]
    verbs: ["get", "list", "watch"]
```

---

## 7. Security & Cryptography Model

1. **Password Storage:** Argon2id (`argon2` crate, OWASP recommended parameters: `m=19456, t=2, p=1`). Optional `legacy-bcrypt` feature transparently verifies v1 `$2a$/$2b$` hashes on first login and upgrades them to Argon2id.
2. **Session Management:**
   - Browser sessions use `HttpOnly; Secure; SameSite=Lax` signed JWT cookies (short-lived access token + sliding refresh or configurable TTL, default 8h) plus CSRF Origin/Referer verification on state-changing requests.
   - API clients (`m9-trawler`, Falco, kube-bench, CI) authenticate via `X-API-Key` (or `Authorization: Bearer`) looked up by `key_prefix` and verified in constant time against Argon2id/SHA-256 `key_hash`. Plaintext API keys are **never stored** and shown only once upon creation.
3. **Secrets Encrypted at Rest (AEAD):**
   - `clusters.kube_config_encrypted`, `docker_registries.password_encrypted`, `docker_registries.auth_details_encrypted`, and `external_auth_config.auth_config_encrypted` are encrypted using **XChaCha20-Poly1305** with a 256-bit master key provided via `M9_ENCRYPTION_KEY` (Kubernetes Secret), with a version byte prefix (`v1:<nonce>:<ciphertext>`) supporting future key rotation.
4. **Zero-Shell Subprocess Execution:**
   - `m9-trawler` invokes `tokio::process::Command::new("trivy")` with explicit `.arg(...)` and `.env(...)`. No shell is installed in the container image, making command injection impossible by construction.
5. **Supply Chain & Build Integrity:**
   - Trivy binary downloaded in `Dockerfile.trawler` MUST be verified against an exact pinned SHA256 checksum.
   - Base images pinned by `@sha256:...` digest.
   - CI enforces `cargo audit`, `cargo deny check`, `cargo clippy -- -D warnings`, and `trivy image --exit-code 1 --severity HIGH,CRITICAL` on both built images.

---

## 8. Monorepo Directory Structure (`/rewrite`)

```text
rewrite/
├── AGENTS.md                           # Engineering rules, architecture, & AI agent guide
├── Cargo.toml                          # Workspace manifest (m9-shared, m9-dash, m9-trawler)
├── Cargo.lock
├── rust-toolchain.toml                 # Pinned Rust 1.100.x
├── deny.toml                           # cargo-deny advisories, licenses, & banned crates
├── specification/
│   ├── README.md                       # Specification index
│   ├── 01-architecture-and-stack.md    # This document
│   ├── 02-database-schema.md           # Full PostgreSQL DDL, indexes, & retention
│   ├── 03-api-and-domain-logic.md      # REST APIs, compliance engine, webhook, tools, CLI
│   ├── 04-frontend-and-docs.md         # Svelte 5 + DaisyUI UI & automated docs pipeline
│   ├── 05-build-plan.md                # Granular phased build plan & task graph
│   └── 06-test-and-validation-plan.md  # 6-layer test suite & Docker/Podman K8s matrix
├── crates/
│   ├── m9-shared/                      # Pure-Rust DTOs, compliance engine, Kubesec, image parser
│   ├── m9-dash/                        # Axum API, SQLx repos, K8s client, webhook, cron, CLI
│   │   ├── migrations/                 # Clean SQLx PostgreSQL migrations
│   │   └── blueprints/                 # Embedded OPA Gatekeeper ConstraintTemplate blueprints
│   └── m9-trawler/                     # Rust Trivy worker + pure-Rust ECR/GCR/ACR auth
├── frontend/                           # Pure Svelte 5 + Vite + Tailwind v4 + DaisyUI v5 (0 runtime JS deps)
├── docs/                               # Pure Svelte 5 + Vite static docs site + Playwright capture scripts
├── charts/
│   ├── m9sweeper/                      # Umbrella Helm chart + values.schema.json
│   ├── dash/                           # m9-dash Deployment, Webhook (lookup self-signed + cert-manager), RBAC, ServiceMonitor, Grafana
│   ├── trawler/                        # m9-trawler Deployment + Trivy cache emptyDir/PVC
│   ├── trivy-k8s/                      # Cluster security posture/pentest CronJob (replaces archived kube-hunter using m9-trawler image)
│   ├── kube-bench/                     # Updated CIS benchmark Jobs/CronJobs (no PSPs!)
│   └── postgres/                       # Optional tuned PostgreSQL 19 StatefulSet
├── docker/
│   ├── Dockerfile.dash                 # Multi-stage Rust musl + Svelte + distroless/scratch
│   ├── Dockerfile.trawler              # Multi-stage Rust musl + SHA256-pinned Trivy
│   └── compose.yaml                    # Local dev/test stack (Docker & Podman compatible)
└── tests/
    ├── e2e/                            # Playwright 1.66+ E2E suite (36+ specs)
    └── k8s-matrix/                     # Docker/Podman k3d + kind K8s 1.34–1.38 matrix scripts
```
