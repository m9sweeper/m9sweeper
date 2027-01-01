# AGENTS.md — m9sweeper v2 (`/rewrite`) Engineering & Architecture Guide

This document is the authoritative operating manual for all human and AI contributors building m9sweeper v2 inside `/rewrite`.

Before starting any work package, consult the modular specification in [`./specification/README.md`](./specification/README.md):
- Architecture, Stack, K8s Matrix & Optimizations → [`01-architecture-and-stack.md`](./specification/01-architecture-and-stack.md)
- PostgreSQL DDL & Queue Mechanics → [`02-database-schema.md`](./specification/02-database-schema.md)
- REST APIs, Compliance Engine, Webhook & Tools → [`03-api-and-domain-logic.md`](./specification/03-api-and-domain-logic.md)
- Svelte 5 + DaisyUI Frontend & Automated `/docs` → [`04-frontend-and-docs.md`](./specification/04-frontend-and-docs.md)
- Phased Build Plan (42 Work Packages) → [`05-build-plan.md`](./specification/05-build-plan.md)
- 6-Layer Test & Local K8s Matrix Plan → [`06-test-and-validation-plan.md`](./specification/06-test-and-validation-plan.md)

---

## 1. System Architecture Summary

- **`crates/m9-shared`**: Pure-Rust domain library (zero web/DB frameworks). Contains shared DTOs, RBAC enums, OCI image reference parser, CVE/policy/exception compliance engine, and native pure-Rust Kubesec scoring engine.
- **`crates/m9-dash`**: Single static Rust binary (`axum 0.8` + `tokio` + direct `sqlx-core`/`sqlx-postgres 0.9` + `reqwest`/`rustls`/`ring`). Serves the REST API + static OpenAPI 3.1, Kubernetes `AdmissionReview` `v1` webhook, in-house K8s REST client (zero `kube`/`k8s-openapi`), in-house safe-Rust YAML 1.2 parser (zero `unsafe-libyaml`), in-house RFC 4511/4515 LDAPv3 client (zero `ldap3`), in-house async SMTP client (zero `lettre`), pre-compressed embedded Svelte 5 SPA & `/docs` (`build.rs` `include_bytes!`), opaque revocable DB sessions, Prometheus text metrics, advisory-locked in-process cron scheduler, and `m9-dash cli` commands.
- **`crates/m9-trawler`**: Lightweight static Rust binary supporting **three modes**: cluster worker (`m9-trawler listen`, PostgreSQL `SKIP LOCKED` — **no RabbitMQ**), standalone CI/CD (`m9-trawler scan`, exit code `0`/`2`/`1`), and cluster posture/pentest (`m9-trawler k8s-scan` via `charts/trivy-k8s`, replacing archived `kube-hunter`), executing SHA256-pinned `trivy` with **zero shell** and persistent DB caching.
- **`frontend/`**: Pure **Svelte 5** (Runes) + **Vite** + **Tailwind CSS v4** + **DaisyUI v5** SPA with **zero runtime npm dependencies** (no SvelteKit framework layer).
- **`docs/`**: Pure Svelte 5 + Vite static documentation site embedded at `/docs` (`build.rs` `include_bytes!`) with Playwright screenshot capture & AI walkthrough drift verification.
- **`charts/`**: Helm charts supporting **Kubernetes 1.34, 1.35, 1.36, 1.37, and 1.38** under Pod Security Standard `restricted`.

---

## 2. Non-Negotiable Security, Dependency & Performance Rules

### Rust (`Cargo.toml` / `deny.toml`)
1. **Pure-Rust TLS & Minimal Supply Chain:** Use `rustls` + `ring` everywhere (`sqlx-core`, `reqwest`, `tls`, `smtp`, `ldap_client`). **`openssl`, `openssl-sys`, `native-tls`, `lettre`, `ldap3`, `serde_yaml_ng`, `unsafe-libyaml`, `rustls-pemfile`, `chacha20poly1305`, and umbrella `sqlx`/`sqlx-mysql`/`sqlx-sqlite`/`sqlx-macros` are strictly banned** in `deny.toml`.
2. **No Monolithic Cloud SDKs:** Do not add `aws-sdk-*`, GCP, or Azure SDK bundles. Use our lightweight pure-Rust SigV4 signer + `reqwest` for ECR and S3.
3. **Zero-Shell Subprocesses:** Never call `sh -c`, `bash -c`, or `cmd /C`. Always invoke binaries (e.g., `trivy`) via `tokio::process::Command::new("trivy").args([...]).env(...)`.
4. **No `.unwrap()` / `.expect()` / `panic!()` in non-test code:** Return typed `AppError` results everywhere.
5. **Memory & CPU Discipline:**
   - **Stream** all CSV/report exports directly from `sqlx::query(...).fetch(&pool)` into `axum::body::Body::from_stream(...)` — never buffer large result sets into `Vec`.
   - **Paginate** all K8s REST cluster `LIST` calls (`?limit=500&continue=<token>`).
   - **Respect container CPU limits:** Configure Tokio worker threads via `TOKIO_WORKER_THREADS` / cgroup v2 quota detection.
   - **Trivy caching:** Never run `trivy image --clear-cache` on every scan; preserve `/var/cache/trivy` and pass `--skip-db-update` within `TRIVY_DB_TTL_HOURS`.
6. **Secrets & Cryptography:**
   - Hash passwords with **Argon2id** (transparently upgrading legacy bcrypt hashes if enabled).
   - Hash API keys with SHA-256 + constant-time verification; never store or re-expose plaintext API keys.
   - Encrypt `kube_config`, registry credentials, and external auth configs at rest with **HKDF-SHA256 + ChaCha20-Poly1305** via `ring` (`M9_ENCRYPTION_KEY`).
   - Never log tokens, passwords, kubeconfigs, or Authorization headers.

### Frontend (`frontend/package.json`)
1. **Zero Runtime Dependencies:** Keep `"dependencies": {}` empty.
2. **Use the Web Platform First:** Native `fetch`, `Intl.DateTimeFormat`/`RelativeTimeFormat`/`NumberFormat`, `<dialog>`, `IntersectionObserver`, `@media print`, reactive Svelte `<svg>` charts (`SvgChart.svelte`), and inline SVG icons (`Icon.svelte`).
3. **Svelte 5 Runes Only:** Use `$state`, `$derived`, `$effect`, `$props()` — never mix legacy Svelte 4 `$:` or `export let`.
4. **No 403 Retry Loops:** `api/client.ts` must never retry `403 Forbidden` responses; UI components must render clean permission notices or hide unavailable actions via `RoleGate.svelte`.
5. **Pre-Compress Assets:** Build outputs in `frontend/build/` and `docs/build/` must emit `.br` and `.gz` sidecars for zero-CPU static serving by `m9-dash`.

---

## 3. Backend, Kubernetes & Helm Standards

- **Axum 0.8 Routing:** Use `/{param}` syntax. Every protected route MUST extract an explicit RBAC principal (`SuperAdmin`, `AdminOrAbove`, `AnyUser`, `Trawler`, `ServiceKey`).
- **Audit Trail:** Every mutating user/admin write MUST record an `audit_logs` entry inside the same PostgreSQL transaction.
- **Admission Webhook (`v1`):** Must inspect **`containers`, `initContainers`, and `ephemeralContainers`**, execute in **< 50 ms p99**, and return `AdmissionReview` `v1`.
- **Gatekeeper (`v1`):** Use K8s REST discovery (`GET /apis/templates.gatekeeper.sh`, preferring `v1`, fallback `v1beta1`), keep blueprints embedded via `build.rs` `include_bytes!`, and patch Rego exception blocks **in memory** with strict JSON string escaping (zero disk writes).
- **Kubernetes 1.34–1.38 Charts:**
  - **Banned APIs:** `policy/v1beta1` (`PodSecurityPolicy`), `batch/v1beta1`, `extensions/v1beta1`, `networking.k8s.io/v1beta1`, `admissionregistration.k8s.io/v1beta1`, legacy `kubernetes.io/ingress.class` annotations, and removed commercial `licenseKey`/`instanceKey` values.
  - **Webhook TLS:** Support zero-config Helm `genSelfSignedCert` + `lookup` (default, no cert churn on upgrade) AND optional `cert-manager` (`cert-manager.io/v1` `Certificate` + `inject-ca-from`).
  - **PSS `restricted`:** `runAsNonRoot: true`, UID/GID `10050` (`> 10000`), `readOnlyRootFilesystem: true`, `allowPrivilegeEscalation: false`, `capabilities.drop: ["ALL"]`, `seccompProfile.type: RuntimeDefault`.
  - **Immutable Pinning:** Pin base container images and Trivy binary downloads by exact SHA256 digest.

---

## 4. Definition of Done (Mandatory Verification Gates)

Before marking any work package complete, verify all applicable gates pass:

1. **Rust Quality & Security:**
   - `cargo fmt --all -- --check`
   - `cargo clippy --workspace --all-targets -- -D warnings`
   - `cargo deny check` & `cargo audit`
   - `cargo test --workspace` (unit, `proptest`, and `sqlx::test` including RBAC matrix for any new/modified endpoint)
2. **Frontend Quality:**
   - Confirm `frontend/package.json` `"dependencies"` is `{}`
   - `npm --prefix frontend run check` (`svelte-check`)
   - `npm --prefix frontend test` (`vitest`)
   - `npm --prefix frontend run build` (including `.br`/`.gz` pre-compression)
3. **Helm, Containers & K8s Matrix:**
   - `helm lint charts/m9sweeper --strict`
   - `kubeconform -strict` passes against **Kubernetes 1.34, 1.35, 1.36, 1.37, and 1.38**
   - `cargo test -p m9-dash --test k8s_integration -- --ignored` passes against live target K8s versions (`1.34`–`1.38`)
   - `trivy image --exit-code 1 --severity HIGH,CRITICAL` passes with **0 CVEs** on built `dash` and `trawler` images
   - Relevant Playwright E2E specs (`tests/e2e/`, 38 specs) pass against local Docker/Podman or `k3d`/`kind` cluster
   - Documentation site (`/docs`) preserves 100% parity with legacy `docs/content/en/` and passes automated Playwright screenshot capture

---

## 5. Local Dev & Test Commands (Docker or Podman)

```bash
# Start local Postgres 19 + Mailpit + OCI Registry (auto-detects docker or podman)
docker compose -f docker/compose.yaml up -d   # or: podman compose -f docker/compose.yaml up -d

# Run DB migrations + backend API + trawler worker
cargo run -p m9-dash -- cli database:migrate
cargo run -p m9-dash -- serve
cargo run -p m9-trawler

# Run frontend dev server
npm --prefix frontend run dev

# Fast test suite (Rust unit + SQLx Postgres integration + Frontend Vitest)
cargo test --workspace && npm --prefix frontend test

# Local multi-version Kubernetes matrix (1.34–1.38 via k3d / kind on Docker or Podman)
./tests/k8s-matrix/run-matrix.sh --versions "1.34,1.35,1.36,1.37,1.38"
```
