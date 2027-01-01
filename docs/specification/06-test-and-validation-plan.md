# 06 — Comprehensive Test, Validation & K8s Matrix Plan

> **Scope:** Exhaustive 6-layer automated test strategy, exact test catalogs (Rust unit/proptest, `sqlx::test` RBAC integration, Vitest, `kubeconform`, 36 Playwright E2E specs), local Docker/Podman `k3d`/`kind` multi-version Kubernetes matrix (`1.34`–`1.38`), and quantitative security/performance acceptance criteria.

---

## 1. Testing Philosophy & Local Prerequisites

Every PR and release is validated across **6 independent layers** — catching logic bugs, RBAC regressions, SQL mistakes, K8s API incompatibilities, container CVEs, and UI regressions automatically.

### Developer Machine Prerequisites
- **Container Engine:** Either **Docker** (Docker Desktop / Docker Engine) or **Podman** (with rootless socket enabled; `KIND_EXPERIMENTAL_PROVIDER=podman` or `DOCKER_HOST` exported for `k3d`).
- **Tooling:** Rust (`1.100.x`), Node (`22 LTS` for Vite/Vitest/Playwright), `helm` (`3.16+`), `kubectl`, `kubeconform`, `trivy`, `cargo-audit`, `cargo-deny`, and `k3d` + `kind`.

---

## 2. Layer 1 — Rust Unit & Property-Based Tests (`cargo test --lib`)

Runs in **< 3 seconds** with zero external containers.

| Crate / Module | Required Test Suites & `proptest` Invariants |
|---|---|
| `m9-shared::compliance` | **All v1 `policy.compliance.spec.ts` cases ported + expanded:**<br>• Disabled policy / no scanners / disabled scanner → always compliant.<br>• `enforcement=true` requires `all()` required scanners pass; ignores non-required scanners.<br>• `enforcement=false` passes if `any()` enabled scanner passes.<br>• Exact boundary test: `count == limit` → compliant; `count == limit + 1` → non-compliant (verifying fix of v1 `>=` bug).<br>• **`Override` exception (`alt_severity`):** re-classifying a `CRITICAL` CVE to `LOW` removes it from critical bucket and counts it in low bucket.<br>• All 5 exception precedence levels (`override` → global generic → scanner generic → scanner+CVE → global+CVE).<br>• **Automatic temporary exceptions:** newly failing CVE on running image generates temp exception with `end_date = today + temp_exception_days`.<br>• **`proptest` invariant:** Adding an active `policy` exception can *never* turn a compliant image non-compliant; lowering a limit can *never* turn a non-compliant image compliant. |
| `m9-dash::k8s::version_compat` | **K8s-Version-Parameterized Unit Tests (1.34–1.38 fixtures):**<br>• Deserialization tests against golden API server JSON snapshots captured from **K8s 1.34, 1.35, 1.36, 1.37, and 1.38** (`Pod` including K8s 1.38 pod-level resource budgets / in-place resize status fields, `Namespace`, `Deployment`, `Event`, `APIService`, `AdmissionReview v1`, `TokenRequest v1`, `ValidatingAdmissionPolicy v1`, Gatekeeper `v1` & `v1beta1` `ConstraintTemplate`).<br>• Dynamic K8s REST API discovery tests proving graceful selection of `templates.gatekeeper.sh/v1` vs `v1beta1` across cluster versions.<br>• `ADMISSION_CONTROLLER_DEFAULT_ACTION` (`deny` vs `allow`) fallback unit tests. |
| `m9-shared::image_ref` | Parses `nginx`, `nginx:1.27`, `library/nginx:latest`, `ghcr.io/org/app:v1`, `localhost:5000/a/b:tag`, `registry.io/img@sha256:...`, `registry.io/img:tag@sha256:...`, registry aliases (`index.docker.io` → `docker.io`). **`proptest`:** arbitrary valid OCI refs never panic and round-trip cleanly. |
| `m9-shared::kubesec` | Golden scoring tests for `Pod`, `Deployment`, `DaemonSet`, `StatefulSet`, `CronJob`, and multi-document YAML: privileged pod (`-30`), hostNetwork/PID/IPC (`-9` each), docker.sock mount (`-9`), `CAP_SYS_ADMIN` (`-30`), hardened PSS `restricted` pod (`score > 0`), malformed YAML returns `valid: false` cleanly. |
| `m9-dash::auth::crypto` | Argon2id hash/verify, legacy bcrypt transparent verification + rehash signal, XChaCha20-Poly1305 AEAD encrypt/decrypt + tamper rejection + wrong-key rejection, API key constant-time verification. |
| `m9-dash::k8s::gatekeeper` | In-memory Rego exception block splicing with malicious exception titles/patterns (`"`, `\n`, `}`, Rego injection payloads) proving safe escaping and idempotent repeated patching. |
| `m9-trawler::trivy` | Parses real Trivy v0.74+ JSON fixtures (empty vulnerabilities, mixed severities, missing `RepoDigests`, missing `FixedVersion`, `UNKNOWN` severity skipped, multi-target OS + language packages). |
| `m9-trawler::aws_sigv4` | Official AWS Signature Version 4 test vectors verifying canonical request, string-to-sign, and `Authorization` header match byte-for-byte. |

---

## 3. Layer 2 — Rust Backend & Real-PostgreSQL Integration Tests (`sqlx::test`)

Uses real ephemeral PostgreSQL databases (spun up via `docker/compose.yaml` with Docker or Podman) and in-process `axum::Router` via `tower::ServiceExt::oneshot`, plus `wiremock` for external HTTP calls (OAuth2, SendGrid, AWS ECR).

### 3.1 Mandatory Full-RBAC Matrix Suite (`crates/m9-dash/tests/rbac_matrix.rs`)
A parameterized test table asserts **every single one of the 130+ endpoints** against **6 identities**:
1. `Unauthenticated` → `401` (except explicit `PUB` routes)
2. `READ_ONLY` → `200` on all read/download/exception-request/comment routes; **`403` on all write/admin routes** (specifically verifying fixes for v1 bugs: RO *can* access `/images/{id}/scanners/{scannerId}`, `/falco/download`, `/reports/security-audit-report`; RO *cannot* POST Gatekeeper constraints or approve exceptions)
3. `ADMIN` → `200` on cluster/policy/exception/user writes; **`403` on `SUPER_ADMIN`-only routes** (API keys, SSO providers, Audit logs, Site settings, kube-bench delete, elevating a user to `SUPER_ADMIN`)
4. `SUPER_ADMIN` → `200` across all admin/user routes
5. `TRAWLER` API key → `200` strictly on `/api/trawler/jobs/*` & cluster/image/policy/registry read routes; `403` everywhere else
6. `FALCO` / `KUBE_BENCH` / `KUBE_HUNTER` service keys → `200` strictly on their respective ingest routes; `403` everywhere else

### 3.2 Domain Integration Suites (`crates/m9-dash/tests/`)
- **`auth_and_sso.rs`**: Local login, cookie `HttpOnly`/`SameSite` flags, CSRF Origin rejection on cross-origin POST, login rate limiting (`429`), password reset single-use expiry, activation flow, OAuth2 PKCE + `state` mismatch + **`allowedUserDomains` allowlist & `READ_ONLY` auto-provisioning** (`wiremock`), **live OpenLDAP container test** (all 14 fields: Alice=`SUPER_ADMIN`, Bob=`ADMIN`, Charlie=`READ_ONLY`, Dave with `defaultUserAuthority=None` → `403`, group override lower than default), and API key create-once + revoke.
- **`webhook_validation.rs`**: Real Kubernetes `AdmissionReview` `v1` payloads testing:
  - Enforcement disabled → `allowed: true`.
  - Unscanned image in `containers`, **`initContainers`**, and **`ephemeralContainers`** → `allowed: false` + enqueues priority-10 `scan_jobs` row.
  - Unscanned image covered by active cluster+namespace unscanned exception → `allowed: true`.
  - Scanned non-compliant image → `allowed: false` with clear `status.message` + `cluster_events` row.
  - Scanned image made compliant via active `policy` CVE exception OR **`override` (`alt_severity`)** exception → `allowed: true`.
  - Expired exception → `allowed: false`.
  - `ADMISSION_CONTROLLER_DEFAULT_ACTION=allow` vs `deny` under simulated internal failure.
  - **Latency assertion:** 100 sequential evaluations complete with **p99 < 50 ms**.
- **`trawler_modes.rs`**: Tests all three modes: **`m9-trawler listen`** (concurrent `SKIP LOCKED` claims across 10 workers, zero double-claims, heartbeat extension, stale-lock recovery, retry backoff, dead-letter), **`m9-trawler scan`** (standalone CI/CD mode against local OCI registry asserting exit code `0` for compliant image, exit code `2` for non-compliant image, and exit code `1` on unreachable registry/auth failure), and **`m9-trawler k8s-scan`** (fixture `trivy k8s` JSON normalization & ingestion into `/api/cluster-pentest/{id}`).
- **`k8s_integration.rs` (Multi-Version Live Kubernetes API Integration Suite — K8s 1.34–1.38):**
  Automated Rust integration tests (`cargo test -p m9-dash --test k8s_integration -- --ignored`) executed against **every Kubernetes minor version (`1.34`, `1.35`, `1.36`, `1.37`, `1.38`)** via `k3d`/`kind`:
  1. `test_service_account_and_token_request`: Creates scoped SA + ClusterRole, issues short-lived token via `authentication.k8s.io/v1` `TokenRequest`, calls `POST /api/clusters/test-service-account`, asserts `valid: true`, exact server K8s version (`1.34`..`1.38`), and `missingPermissions: []`.
  2. `test_paginated_cluster_scrape_and_history`: Deploys test namespaces, deployments, pods with `containers` + `initContainers` + `ephemeralContainers`, runs `cluster:sync` (with pagination `limit=2` forced in test) and `populate:kubernetes-history`, verifies exact DB rows in `kubernetes_*` and `history_kubernetes_*`.
  3. `test_validating_webhook_v1_install_and_enforce`: Calls `PUT /api/clusters/{id}/activate-webhook`, verifies `ValidatingWebhookConfiguration` `v1` exists in live cluster, applies compliant & non-compliant pods via the in-house K8s REST client, asserts live K8s API admission decision matches m9sweeper policy.
  4. `test_gatekeeper_v1_discovery_crud_and_rego_sync`: Verifies K8s REST API discovery resolves `templates.gatekeeper.sh/v1` on Gatekeeper `v3.24`, deploys blueprint `ConstraintTemplate`, creates `Constraint`, creates violating pod, verifies violation appears, adds Gatekeeper exception, runs `sync:gatekeeper-exceptions`, asserts in-memory patched Rego updates live CR cleanly.
  5. `test_validating_admission_policy_discovery`: Creates a native K8s `ValidatingAdmissionPolicy` `v1`, verifies `m9-dash` discovers and returns it cleanly across K8s 1.34–1.38.
  6. `test_pss_restricted_pod_admission`: Labels `m9sweeper-system` with `pod-security.kubernetes.io/enforce: restricted`, dry-runs all rendered Helm `dash` & `trawler` Pod specs against the live K8s API server (`?dryRun=All`), proving zero PSS violations on every K8s version.
- **`falco_and_bench.rs`**: Falco webhook ingest, SHA-256 signature calculation, `ignore` rule drop, `silence` rule suppresses email, alert throttling within `anomaly_frequency_days` (asserting generated email link uses configured `base_url`!), 14-day signature histogram, kube-bench v0.17+ JSON ingest & summary, kube-hunter ingest with AuthGuard enforced.
- **`reports_and_metrics.rs`**: Golden snapshot tests (`insta`) for all 8 reports, **streaming CSV export test on 50,000 synthetic CVE rows** (verifying streaming chunks + bounded memory), Security Audit Report HTML validity, and **all 24 exact Prometheus metric names & labels** at `/api/metrics/environment`.
- **`audit_and_encryption.rs`**: Verifies every mutating endpoint inserts an `audit_logs` entry; inspects raw Postgres columns directly (`SELECT kube_config_encrypted, password_encrypted, key_hash ...`) proving zero plaintext secrets exist in the database.

---

## 4. Layer 3 — Frontend Unit & Component Tests (`vitest`)

Runs via `npm --prefix frontend test` in **< 5 seconds**:
- `client.test.ts`: Handles `401` redirect once (no loop), handles `403` cleanly without infinite retries (regression test for v1 `#345`), parses typed `ApiError`.
- `DataTable.test.ts`: Sorting, pagination events, skeleton loading, empty state.
- `JsonSchemaForm.test.ts`: Renders nested objects, arrays, enums, booleans, numbers from real OPA Gatekeeper ConstraintTemplate schemas and emits valid JSON values.
- `SvgChart.test.ts`: Renders valid `<svg>` paths/bars/arcs across `donut`, `bar`, `stacked-bar`, `line`, handles empty datasets and zero totals without `NaN` attributes.
- `RoleGate.test.ts`: Hides admin actions for `READ_ONLY` users and shows them for `ADMIN`/`SUPER_ADMIN`.
- `format.test.ts`: `Intl` date/number formatting stability.

---

## 5. Layer 4 — Helm & Multi-Version K8s Schema Validation

Runs on every PR with zero cluster required (~10s):
```bash
helm lint charts/m9sweeper --strict
for ver in 1.34.0 1.35.0 1.36.0 1.37.0 1.38.0; do
  helm template m9sweeper charts/m9sweeper \
    --kube-version "$ver" \
    --set dash.ingress.k8sIngress.enabled=true \
    --set dash.validatingWebhook.enabled=true \
    --set dash.prometheusOperator.enabled=true \
    --set kubeBench.enabled=true | \
  kubeconform -strict -kubernetes-version "$ver" -ignore-missing-schemas -summary
done
```
- Also validates `charts/m9sweeper/values.schema.json` against valid and intentionally invalid values files.
- Asserts **zero** occurrences of banned API versions (`policy/v1beta1`, `batch/v1beta1`, `extensions/v1beta1`, `networking.k8s.io/v1beta1`, `admissionregistration.k8s.io/v1beta1`).

---

## 6. Layer 5 — Playwright E2E Suite (`tests/e2e/`, 38 Specs)

Replaces all 22 legacy WebdriverIO/Selenium specs and adds 16 new end-to-end specs targeting real deployed `m9-dash` + `m9-trawler` + Kubernetes cluster.

### 6.1 Migrated Core Specs (22 Specs — Full Parity with Legacy `selenium-testing/`)
- **Smoke (2):** `smoke/login-logout.spec.ts`, `smoke/navigation.spec.ts`
- **User (2):** `user/update-profile.spec.ts`, `user/change-password.spec.ts`
- **Organization (8):** `org/users.spec.ts`, `org/sign-on-methods.spec.ts`, `org/policies.spec.ts`, `org/exceptions.spec.ts`, `org/docker-registries.spec.ts`, `org/falco-settings.spec.ts`, `org/api-key-management.spec.ts`, `org/audit-logs.spec.ts`
- **Cluster (10):** `cluster/summary.spec.ts`, `cluster/cluster-info.spec.ts`, `cluster/workloads.spec.ts`, `cluster/images.spec.ts`, `cluster/gatekeeper.spec.ts`, `cluster/kubesec.spec.ts`, `cluster/falco.spec.ts`, `cluster/kube-bench.spec.ts`, `cluster/kube-hunter.spec.ts`, `cluster/reports.spec.ts`

### 6.2 New Bulletproof E2E Specs (16 Specs)
1. `security/readonly-user-walkthrough.spec.ts` — Logs in as `READ_ONLY`, visits every allowed page, downloads Falco CSV, CVE CSV, and Security Audit Report, opens image scanner details (asserts zero infinite loops/403s), requests an exception (verifies `review` status), and confirms admin mutations are absent/rejected.
2. `security/admission-webhook-enforcement.spec.ts` — Enables webhook enforcement on cluster, runs `kubectl apply` of a Pod with an unscanned image → asserts K8s API rejects it; triggers scan via `m9-trawler`; creates exception → asserts `kubectl apply` succeeds; repeats with vulnerable `initContainer`.
3. `security/trawler-private-registry.spec.ts` — Pushes test image to local authenticated `k3d`/Docker registry, configures registry credentials in UI, triggers scan, verifies `m9-trawler` authenticates and reports real Trivy CVEs.
4. `security/gatekeeper-v1-lifecycle.spec.ts` — Installs Gatekeeper `v3.24`, deploys blueprint ConstraintTemplate (`v1`), creates Constraint via `JsonSchemaForm`, deploys violating Pod, verifies violation count appears in UI, adds m9sweeper exception, runs `sync:gatekeeper-exceptions`, verifies violation clears.
5. `security/native-kubesec-scoring.spec.ts` — Uploads both a privileged Pod YAML (asserts negative score + `Critical` findings) and a hardened PSS `restricted` Pod YAML (asserts positive score + `Passed` checks), and scores a live cluster pod.
6. `security/falco-webhook-and-rules.spec.ts` — Posts realistic Falco v0.45 webhook JSON to `/api/falco/{id}/create`, verifies event + signature histogram appear in UI, creates `silence` and `ignore` rules, verifies subsequent events follow rules and Mailpit receives throttled email with valid `baseUrl`.
7. `reports/all-eight-reports.spec.ts` — Verifies every one of the 8 report views renders non-empty data/charts and downloads valid CSV / printable HTML.
8. `ops/cluster-group-lifecycle.spec.ts` — Create/rename/assign/delete cluster groups + cluster search/tags.
9. `ops/exception-comments-and-expiry.spec.ts` — Full exception lifecycle: `RO` requests → comments exchanged → `ADM` approves → `sync:exception-status` expires past-date exception.
10. `ops/service-account-wizard.spec.ts` — Tests Service Account Wizard live `Test Connection` against real `k3d` API server using `TokenRequest` token.
11. `ops/embedded-docs-and-openapi.spec.ts` — Verifies `/docs` renders with zero broken links/images and `/api/openapi.json` returns valid OpenAPI 3.1.
12. `ops/prometheus-metrics-scrape.spec.ts` — Scrapes `/api/v1/metrics` and `/api/metrics/environment`, verifies all 24 expected gauges reflect live cluster counts.
13. `ops/helm-upgrade-idempotency.spec.ts` — Runs `helm upgrade` on live cluster, verifies zero data loss and pods roll over cleanly under PSS `restricted`.
14. `ui/theme-and-responsive.spec.ts` — Toggles `m9light`/`m9dark` and tests desktop (`1440×900`) + mobile (`390×844`) viewports with zero console errors or horizontal overflow.
15. `security/override-and-temp-exceptions.spec.ts` — Creates an `Override` exception (`CRITICAL` → `LOW`) and verifies non-compliant image becomes compliant; enables `temp_exception_enabled` on a policy, simulates a rescan discovering a new CVE, verifies automatic temporary exception creation + Mailpit admin notification email.
16. `security/ldap-and-cicd-trawler.spec.ts` — Configures the 14-field LDAP provider against the local OpenLDAP container, verifies Alice (`SUPER_ADMIN`), Bob (`ADMIN`), Charlie (`READ_ONLY`), and Dave (`403 Access Denied`); runs `m9-trawler scan` standalone CI/CD binary against the live instance asserting exit code `2` before exception and `0` after exception.

---

## 7. Layer 6 — Multi-Version Kubernetes Automated Test Matrix (Unit + Integration + E2E Across `1.34`–`1.38`)

### 7.1 How All Three Test Tiers Run Across Every Kubernetes Version

| Test Tier | What Runs Per K8s Version (`1.34`, `1.35`, `1.36`, `1.37`, `1.38`) | Cadence |
|---|---|---|
| **1. K8s-Version Unit & Schema Tests** | • `cargo test` K8s 1.34–1.38 resource/discovery golden fixture tests<br>• `helm lint --strict` + `helm template --kube-version 1.3X.0 \| kubeconform -strict -kubernetes-version 1.3X.0` (with Ingress, Gateway API, Istio, Falco Bulkhead, Webhook, ServiceMonitor toggled) | **Every PR** (~15s, no cluster required) |
| **2. K8s-Version Live Integration Tests** | • Boots `k3d` (k3s) or `kind` cluster for each target K8s version (`1.34`..`1.38`)<br>• Runs `cargo test -p m9-dash --test k8s_integration -- --ignored` directly against that version's live `kube-apiserver` (`TokenRequest`, `SelfSubjectAccessReview`, paginated `cluster:sync`, `ValidatingWebhookConfiguration v1`, Gatekeeper `v3.24` `v1` discovery/CRUD/Rego sync, `ValidatingAdmissionPolicy v1`, PSS `restricted` dry-run) | **Every PR:** `1.34` (oldest) + `1.38` (latest)<br>**Nightly & Release:** All 5 (`1.34`, `1.35`, `1.36`, `1.37`, `1.38`) |
| **3. K8s-Version Full E2E + Helm Matrix** | • Loads locally built `m9-dash` & `m9-trawler` images into each `k3d`/`kind` cluster<br>• Installs Helm chart under `pod-security.kubernetes.io/enforce: restricted` + tests `helm upgrade --wait`<br>• Runs **Playwright E2E suite (38 specs)** + `m9-trawler scan` CI/CD test across infrastructure permutations | **Every PR:** `1.34` + `1.38`<br>**Nightly & Release:** All 5 (`1.34`, `1.35`, `1.36`, `1.37`, `1.38`) |

### 7.2 Container Engine Portability (Docker & Podman)
`tests/k8s-matrix/run-matrix.sh` (and `run-matrix.ps1` for Windows PowerShell) detects the host container engine automatically:
- **Docker:** Uses `k3d` for k3s versions and `kind` for upstream K8s versions (`docker` CLI directly).
- **Podman:** Sets `KIND_EXPERIMENTAL_PROVIDER=podman` for `kind`, or exports `DOCKER_HOST="unix://$(podman info --format '{{.Host.RemoteSocket.Path}}')"` for `k3d` & `compose.yaml`.

### 7.3 Full Kubernetes Version & Permutation Matrix

| Matrix Axis | Values Tested | Runner |
|---|---|---|
| **Kubernetes Versions (Latest 5)** | **`v1.34`**, **`v1.35`**, **`v1.36`**, **`v1.37`**, **`v1.38`** | `k3d` (`rancher/k3s:v1.34..v1.37`) + `kind` (`kindest/node:v1.34..v1.38`) |
| **Ingress / Exposure** | (a) Traefik (`networking.k8s.io/v1`), (b) NGINX Ingress (`ingressClassName: nginx`), (c) Gateway API (`HTTPRoute`), (d) Istio (`VirtualService`/`PeerAuthentication`), (e) ClusterIP + port-forward | Permuted across matrix rows |
| **Pod Security Admission** | `m9sweeper-system` labeled `pod-security.kubernetes.io/enforce: restricted` | Enforced on **every** matrix run |
| **Database & Isolation Topology** | (a) Bundled tuned PostgreSQL 19 chart, (b) External PostgreSQL 15/19, (c) `falco.bulkhead: true` dedicated ingestion deployment | Permuted across matrix rows |
| **Security Add-Ons** | (a) OPA Gatekeeper `v3.24.0` + ValidatingWebhook `v1` (both zero-config `lookup` self-signed cert & `cert-manager` modes), (b) Core-only (no Gatekeeper), (c) `charts/kube-bench` (`v0.17.0`) & `charts/trivy-k8s` (`m9-trawler k8s-scan`) Job runs | Full suite on `1.34` & `1.38`; integration + smoke + webhook on `1.35`–`1.37` |
| **Registry & Auth** | Local authenticated OCI registry (`k3d registry` / Docker registry) + OpenLDAP test container | Verified on `1.34` & `1.38` |
| **Lifecycle** | Fresh `helm install --wait` + idempotent `helm upgrade --wait` (asserting webhook TLS cert/CA is preserved across upgrade via `lookup`, zero cert churn) | Every matrix run |

### 7.4 Local One-Command Execution Flow
```bash
# 1. Fast inner loop (Rust unit + SQLx Postgres + OpenLDAP integration + Frontend Vitest + kubeconform 1.34-1.38)
./scripts/test-fast.sh

# 2. Container build + CVE / Dependency security gates
./scripts/test-security.sh

# 3. Single local K8s cluster: K8s integration + full 38 Playwright E2E specs (default: K8s 1.38)
./tests/k8s-matrix/run-matrix.sh --versions "1.38" --tiers "unit,integration,e2e"

# 4. Full 5-version Kubernetes certification matrix (1.34, 1.35, 1.36, 1.37, 1.38 — all 3 tiers)
./tests/k8s-matrix/run-matrix.sh --versions "1.34,1.35,1.36,1.37,1.38" --tiers "unit,integration,e2e"
```

---

## 8. Release Acceptance Criteria (Hard Gates)

No release is signed off unless **every single criterion** passes:

| Gate | Pass Threshold |
|---|---|
| Rust lint & formatting | `cargo fmt --check` & `cargo clippy --workspace --all-targets -- -D warnings` = **0 warnings** |
| Dependency & Advisory Audit | `cargo audit` = **0 advisories**; `cargo deny check` = **0 banned crates/licenses**; `frontend/package.json` `"dependencies"` = **empty (`{}`)** |
| Container CVE Scan | `trivy image --severity HIGH,CRITICAL` on `m9sweeper/dash` & `m9sweeper/trawler` = **0 CVEs** |
| Backend Unit + Integration | `cargo test --workspace` = **100% pass**, **100% RBAC matrix pass** |
| Frontend Checks | `svelte-check` = **0 errors**, `vitest` = **100% pass**, gzipped initial JS+CSS **< 100 KB** |
| Helm & K8s Schemas | `helm lint --strict` + `kubeconform -strict` for **1.34, 1.35, 1.36, 1.37, 1.38** = **0 errors** |
| Playwright E2E + K8s Matrix | All **38 E2E specs green** + **unit, live K8s integration (`k8s_integration.rs`), and E2E matrix green across all 5 K8s versions (`1.34`–`1.38`)** under PSS `restricted` |
| Performance & Footprint | `m9-dash` idle RSS **≤ 35 MB**, container image **≤ 25 MB**, webhook **p99 < 50 ms**, 50k-row CSV export peak RSS delta **< 15 MB** |
| Documentation Sync | `/docs` achieves **100% page parity with legacy `docs/content/en/`** (plus completed Monitoring & Alerting & Reports guides), Playwright capture runs with **0 errors**, and `/doc/` OpenAPI UI + `/docs/search` work offline |
