# 03 — Complete REST API & Domain Logic Specification

> **Scope:** Authoritative REST API contracts, RBAC permission matrix, Policy/Exception Compliance Engine, Kubernetes Admission Webhook `v1`, `m9-trawler` protocol, Native Rust Kubesec engine, OPA Gatekeeper `v1` integration, Falco IDS ingestion, kube-bench/kube-hunter parsers, 8 Report specs, Prometheus metrics, and CLI/Cron behaviors.

---

## 1. HTTP Conventions, Auth & Error Contracts

### 1.1 Transport & Content Negotiation
- **JSON Envelope:** Successful payloads return typed DTOs serialized with `serde_json` (`camelCase` JSON keys matching frontend & static OpenAPI 3.1 contract verified in CI at `GET /api/openapi.json` with an embedded interactive API explorer at `GET /doc/`).
- **Server Runtime Modes:** `m9-dash serve --mode=full` (default) runs all routes; `m9-dash serve --mode=falco-only` runs strictly `/api/falco/*` and `/api/health` + `/api/v1/metrics` for optional **Falco Bulkhead Deployment** isolation.
- **Standard Error Body:**
  ```json
  {
    "error": {
      "code": "FORBIDDEN",
      "message": "Insufficient authority for this action",
      "requestId": "0194b8c0-...",
      "details": []
    }
  }
  ```
- **HTTP Status Mapping:** `400 Bad Request` (malformed syntax), `401 Unauthorized` (missing/expired/invalid auth), `403 Forbidden` (authenticated but insufficient role), `404 Not Found`, `409 Conflict` (duplicate name/unique constraint), `422 Unprocessable Entity` (validation failures with field-level `details`), `429 Too Many Requests` (login rate limit), `500 Internal Server Error`.
- **Pagination & Sorting:** Standard query params `?page=0&limit=25&sortBy=createdAt&sortDir=desc`. `limit` capped server-side at `200` for JSON lists; CSV exports stream unbounded with `Content-Type: text/csv; charset=utf-8` and `Content-Disposition: attachment; filename="..."`.

### 1.2 Authentication Extractors & RBAC Matrix
Every route uses an Axum extractor (`AuthPrincipal`) backed by:
1. **Browser Cookie:** `m9_session` (`HttpOnly; Secure; SameSite=Lax; Path=/`), containing a 256-bit random opaque token verified via SHA-256 hash lookup in PostgreSQL `sessions` (instant server-side revocation on logout/password change/role change, zero JWT library CVEs) + Origin/Referer CSRF check on `POST`/`PUT`/`PATCH`/`DELETE`.
2. **Bearer / API Key:** `Authorization: Bearer <jwt_or_key>` or `X-API-Key: <prefix>.<secret>` (or `?key=<key>` strictly on legacy webhook ingest endpoints `/api/kube-bench/{clusterId}`, `/api/kubehunter/hunter/{clusterId}`, `/api/falco/{clusterId}/create`).

**Role Shorthand:** `PUB` (Unauthenticated), `RO` (`READ_ONLY`), `ADM` (`ADMIN`), `SA` (`SUPER_ADMIN`), `TRW` (`TRAWLER`), `FLC` (`FALCO`), `KB` (`KUBE_BENCH`), `KH` (`KUBE_HUNTER`).

---

## 2. Complete Endpoint Specification

### 2.1 Auth, SSO & Account Management (`/auth`)
| Method | Path | Roles | Request / Response & Behavior |
|---|---|---|---|
| `GET` | `/auth/validate` | `SA, ADM, RO` | Returns `200 OK` + `{ user }` if session valid, else `401`. |
| `GET` | `/auth/check-status` | `PUB` | Returns `{ loggedIn: bool, user?: UserProfile }`. Never returns `401`. |
| `GET` | `/auth/available-providers` | `PUB` | Returns enabled `{ id, authName, authType, providerType, isRedirectable }[]` (never leaks client secrets/LDAP bind passwords). |
| `GET` | `/auth/authorities` | `SA, ADM` | Returns `authority_levels` list. |
| `POST` | `/auth/logout` | `SA, ADM, RO` | Expires `m9_session` cookie (`Max-Age=0`). |
| `POST` | `/auth/non-redirectable-login/local` | `PUB` | Body `{ email, password }`. Rate-limited (10 req/min/IP). Verifies Argon2id (or legacy bcrypt + transparent Argon2id rehash). Sets `m9_session` cookie + returns `{ user }`. |
| `POST` | `/auth/non-redirectable-login/ldap/{providerId}` | `PUB` | Body `{ username, password }`. Connects via `ldap3` over `rustls` (LDAPS/StartTLS) using all 14 config fields (`url`, `userSearchBase`, `usernameAttribute`, `adminDn`, `adminPassword`, `defaultUserAuthority`, `groupSearchBase`, `groupClass`, `groupMemberAttribute`, `groupMemberUserAttribute`, `groupAuthLevelAttribute`, `groupAuthViewOnlyValue`, `groupAuthAdminValue`, `groupAuthSuperAdminValue`). **Rule:** Matched LDAP group permissions override `defaultUserAuthority` even if lower; if no group matches and `defaultUserAuthority == None`, return `403 Access Denied`. |
| `GET` | `/auth/redirectable-login/oauth2/{providerId}` | `PUB` | Generates CSRF `state` + PKCE `code_verifier` (stored in short-lived signed cookie), returns `302` redirect to Google / Microsoft Entra ID (Azure AD) / Generic OIDC authorize URL. |
| `GET` | `/auth/redirectable-login/oauth2-callback` | `PUB` | Validates `state`, exchanges `code` + PKCE verifier via `reqwest`, verifies ID token/userinfo, enforces `allowedUserDomains` email domain allowlist (`403 Access Denied` if unlisted), auto-provisions first-time users as `READ_ONLY`, sets `m9_session`, redirects to `/private/dashboard` (or `/public/login-error`). |
| `POST` | `/auth/redirectable-login/oauth2-callback` | `PUB` | Form-post variant for Azure AD (`response_mode=form_post`). |
| `POST` | `/auth/account/change-password` | `SA, ADM, RO` | Body `{ currentPassword, newPassword }`. Rejects non-local users; requires min 12 chars. |
| `POST` | `/auth/account/reset-password` | `PUB` | Body `{ email }`. Always returns `200 { sent: true }` (prevents user enumeration); emails single-use 1h reset link if active local user exists. |
| `POST` | `/auth/account/activate-user` | `PUB` | Body `{ token, password }`. Validates unused unexpired `activate` token, sets Argon2id hash, activates user. |
| `POST` | `/auth/account/reset-password/post` | `PUB` | Body `{ token, password }`. Validates unused unexpired `reset` token, updates password, marks token used. |
| `GET` | `/auth/sign-on-method/providers` | `SA` | Lists all `external_auth_config` rows with secrets redacted (`"********"`). |
| `POST` | `/auth/sign-on-method/providers` | `SA` | Encrypts `authConfig` via XChaCha20-Poly1305, inserts, writes `audit_logs`. |
| `PUT` | `/auth/sign-on-method/providers/{authId}` | `SA` | Updates provider (preserves existing secret fields if placeholder `"********"` submitted), writes `audit_logs`. |
| `DELETE` | `/auth/sign-on-method/providers/{authId}` | `SA` | Soft-deletes provider, writes `audit_logs`. |

### 2.2 Users, API Keys, Audit Logs, Settings & Files
| Method | Path | Roles | Behavior |
|---|---|---|---|
| `GET` | `/api/users` | `SA, ADM` | Paginated users + roles. |
| `GET` | `/api/users/load-all-active-users` | `SA, ADM` | Active user list for pickers. |
| `GET` | `/api/users/{userId}` | `SA, ADM` | Single user detail. |
| `POST` | `/api/users` | `SA, ADM` | Creates user (ADM cannot grant `SUPER_ADMIN`), creates activation token, sends activation email, writes `audit_logs`. |
| `PUT` | `/api/users/{userId}` | `SA, ADM` | Updates user details/roles (ADM cannot escalate to or modify `SUPER_ADMIN`), writes `audit_logs`. |
| `GET` | `/api/users/profile/setting` | `SA, ADM, RO` | Current user's own profile. |
| `PUT` | `/api/users/profile/setting` | `SA, ADM, RO` | Updates own name/phone/avatar (cannot self-escalate roles). |
| `GET` | `/api/api-key` | `SA` | Paginated API keys (`id, name, keyPrefix, userId, isActive, lastUsedAt`). |
| `POST` | `/api/api-key` | `SA` | Generates cryptographically random `m9s_<8hex>.<32hex>`, stores SHA-256 hash, returns plaintext **once** in response, writes `audit_logs`. |
| `GET` | `/api/api-key/{id}` | `SA` | Metadata only (no secret). |
| `PUT` | `/api/api-key/{id}` | `SA` | Update name/active/user, writes `audit_logs`. |
| `DELETE` | `/api/api-key/{id}` | `SA` | Soft-delete/revoke key, writes `audit_logs`. |
| `GET` | `/api/audit-logs` | `SA` | Paginated audit logs. |
| `GET` | `/api/audit-logs/get-entity-types` | `SA` | Distinct `entity_type` list. |
| `GET` | `/api/audit-logs/filter-audit-logs` | `SA` | Filter by `entityType`, `entityId`, `userId`, `startDate`, `endDate`. |
| `GET` | `/api/audit-logs/download` | `SA` | **Streaming CSV** of filtered audit logs. |
| `GET/POST/PUT` | `/api/settings/site` | `SA` | Get/create/update `app_settings` key-value array, writes `audit_logs`. |
| `GET` | `/api/settings/site/title` | `PUB` | Returns site title string (default `"m9sweeper"`). |
| `GET` | `/api/settings/site/logo` | `PUB` | Streams configured logo image or default embedded SVG logo. |
| `GET` | `/common/get-config` | `SA, ADM, RO` | Returns `{ baseUrl, version, features: { ldap, smtp, s3 } }`. |
| `POST` | `/common/file-management/upload` | `SA, ADM, RO` | Multipart upload (MIME allowlist: PNG/JPEG/WEBP/SVG-sanitized/YAML, max 10 MB), stores to local PVC or S3 (SigV4). |
| `GET` | `/common/file-management/{fileId}` | `SA, ADM, RO` | Streams file with `Content-Type` and `X-Content-Type-Options: nosniff`. |

### 2.3 Clusters, Groups, Events, Workloads & Admission Webhook
| Method | Path | Roles | Behavior |
|---|---|---|---|
| `GET/POST` | `/api/cluster-groups` | `GET: All` / `POST: SA,ADM` | List / create cluster group. |
| `GET/PUT/DELETE` | `/api/cluster-groups/{groupId}` | `GET: All` / `Write: SA,ADM` | Get / update / soft-delete (reject `409` if non-empty). |
| `GET` | `/api/clusters` | `SA, ADM, RO` | All active clusters (never returns `kube_config_encrypted`). |
| `GET` | `/api/clusters/{clusterId}` | `SA, ADM, RO, TRW` | Single cluster details + webhook/enforcement status. |
| `GET` | `/api/clusters/by-name/{clusterName}` | `SA, ADM, TRW` | Lookup by name. |
| `GET` | `/api/clusters/group-by/{groupId}` | `SA, ADM, RO` | Clusters in group (with summary counts). |
| `GET` | `/api/clusters/search-by-group/{groupId}` | `SA, ADM, RO` | Search clusters by name/tag. |
| `POST` | `/api/clusters/test-service-account` | `SA, ADM` | Tests `{ server, token, caData?, context }` via in-house K8s REST client (`GET /version` + `SelfSubjectAccessReview`), returns `{ valid, k8sVersion, missingPermissions[], encodedConfig }`. |
| `POST` | `/api/clusters` | `SA, ADM` | Encrypts kubeconfig, inserts cluster, optionally installs `ValidatingWebhookConfiguration` `v1`, triggers async initial scrape, writes `audit_logs`. |
| `PUT` | `/api/clusters/{clusterId}` | `SA, ADM` | Updates cluster config & kubeconfig, writes `audit_logs`. |
| `DELETE` | `/api/clusters/{clusterId}` | `SA, ADM` | Soft-deletes cluster, writes `audit_logs`. |
| `PUT` | `/api/clusters/{clusterId}/activate-webhook` | `SA, ADM` | Creates or removes `ValidatingWebhookConfiguration` (`v1`) in target cluster and toggles `is_enforcement_enabled`. |
| `PUT` | `/api/clusters/{clusterId}/activate-image-scanning-enforcement` | `SA, ADM` | Toggles `is_image_scanning_enforcement_enabled`. |
| `GET/POST` | `/api/clusters/{clusterId}/events` | `GET: All` / `POST: SA,ADM` | List paginated cluster events / record event. |
| `POST` | `/api/clusters/{clusterId}/validation` | `K8s API` | **AdmissionReview `v1` Webhook** (detailed in §3.2). |
| `GET` | `/api/namespaces` / `/current` / `/history` / `/{clusterId}/count` / `/{clusterId}/history/count` | `SA, ADM, RO` | Current & historical namespace queries (`?clusterId=&date=`). |
| `GET` | `/api/deployments` / `/history` / `/count` / `/history/count` / `/summary` | `SA, ADM, RO` | Current & historical deployment queries & compliance summary. |
| `GET` | `/api/k8s-pods` / `/count` / `/history` / `/history/count` / `/search` / `/summary` / `/{podIdentifier}` / `/{podIdentifier}/history` | `SA, ADM, RO` | Current & historical pod drill-downs + container/image lists. |
| `GET` | `/api/k8s-images` / `/history` / `/count` / `/history/count` | `SA, ADM, RO` | Current & historical running images per cluster/namespace/deployment. |

### 2.4 Images, Scan Queue (`m9-trawler`), Registries, Policies, Scanners, Exceptions, Comments & Tags
- **Images:** All 24 endpoints under `/api/clusters/{clusterId}/images/*`, `/api/clusters/images/*`, and `/api/images/scan/issues/{imageResultsId}` (+ streaming CSV `/download`) preserve full v1 semantics with one critical bugfix: `GET /api/clusters/{clusterId}/images/{imageId}/scanners/{scannerId}` grants `READ_ONLY` access (preventing the infinite loop bug from v1 PR `#345`).
- **Trawler Worker Protocol (`/api/trawler/jobs/*`, Role: `TRW`):**
  - `POST /api/trawler/jobs/claim` — Body `{ workerId: string }`. Executes atomic `SKIP LOCKED` claim (§3.1 of Doc 02). Returns `200 { job: ClaimedScanJob }` (including decrypted ephemeral registry auth details for that single job + cluster policies/scanners) or `204 No Content`.
  - `POST /api/trawler/jobs/{jobId}/heartbeat` — Body `{ workerId }`. Extends `locked_until = NOW() + 5m`. Returns `409` if lease was lost.
  - `POST /api/trawler/jobs/{jobId}/complete` — Body `{ workerId, imageDigest, scanStartedAt, scanFinishedAt, policyResults[] }`. Saves `image_scan_results` + `image_scan_results_issues`, updates `images` summary counters & `last_scanned`, recalculates affected pod/namespace compliance, marks job `completed` in one DB transaction.
  - `POST /api/trawler/jobs/{jobId}/fail` — Body `{ workerId, error, retryable: bool }`. Schedules exponential retry or transitions to `dead_letter` + emits `cluster_events`.
- **Docker Registries (`/api/docker-registries`):** Full CRUD (`GET`: `SA,ADM,RO,TRW`; `Write`: `SA,ADM`). Secrets (`password`, `authDetails`) encrypted at rest and redacted on UI `GET`; Trawler receives per-job creds via `jobs/claim`. Supports `NONE`, `BASIC`, `ACR` (AWS ECR), `GCR`, `AZCR` + `aliases[]`.
- **Policies (`/api/policies`) & Scanners (`/api/scanners`):** Full CRUD (`GET`: All; `Write`: `SA,ADM`; `/by-cluster/{id}`: `SA,ADM,TRW`). Creating/updating a policy with scanners runs in a single transaction + writes `audit_logs`.
- **Exceptions (`/api/exceptions`):**
  - `GET /api/exceptions`, `GET /api/exceptions/{id}`: `SA, ADM, RO`.
  - `POST /api/exceptions/create`: `SA, ADM, RO` — **If caller is `READ_ONLY`, server forces `status = 'review'` regardless of payload!**
  - `PUT /api/exceptions/{id}`, `DELETE /api/exceptions/{id}`: `SA, ADM` (approving/activating/deleting).
- **Comments (`/api/comments`):** `GET /exception/{id}` (All); `POST` (All); `DELETE /{id}` (`SA, ADM` or original `RO` author).
- **Tags (`/api/tags`):** `GET` (All); `POST` / `DELETE /{tagId}/{clusterId}` (`SA, ADM`).

### 2.5 Security Tools (Gatekeeper, Falco, Kubesec, kube-bench, kube-hunter)
- **OPA Gatekeeper (`/api/clusters/{clusterId}/gatekeeper/*`):**
  - `GET /` (All): Uses K8s REST API discovery (`GET /apis/templates.gatekeeper.sh`) to detect `v1` (fallback `v1beta1`) availability + lists templates with constraint/violation counts + optional K8s-native `ValidatingAdmissionPolicy` list.
  - `GET /constraint-template-blueprints` (All): Returns embedded Gatekeeper v3 / Rego v1 blueprint templates compiled via `build.rs` `include_bytes!`.
  - `GET/POST /constraint-templates`, `GET/PUT/DELETE /constraint-templates/{templateName}`: `GET` All; `Write` `SA, ADM`.
  - `GET/POST /constraint-templates/{templateName}/constraints`, `PUT/DELETE .../constraints/{constraintName}`: `GET` All; `Write` **`SA, ADM` only** (fixes v1 security bug where `READ_ONLY` could POST constraints!).
- **Falco (`/api/falco/*`):**
  - `POST /{clusterId}/create` (`FLC` API key): Ingests Falco JSON webhook (§3.5).
  - `GET /`, `GET /count`, `GET /download` (streaming CSV), `GET /{eventId}`: `SA, ADM, RO` (fixes v1 RO download 403 bug `#344`).
  - `GET /apiKey`, `GET /{clusterId}/findsetting`, `POST /{clusterId}/settings`: `SA, ADM`.
  - `GET /rules` (All); `POST /rules`, `PUT /rules/{ruleId}`, `DELETE /rules/{ruleId}` (`SA, ADM`).
- **Kubesec (`/api/kubesec/*`):**
  - `GET /listnamespaces?cluster={id}`, `GET /listpods?cluster={id}&namespaces[]={ns}` (`SA, ADM, RO`).
  - `POST /{clusterId}` (live pod via in-house K8s REST client) and `POST /` (uploaded YAML/JSON manifest) (`SA, ADM, RO`): Scored **natively in-process** by `m9_shared::kubesec::score_manifest()` (§3.4) — zero external sidecar!
- **kube-bench (`/api/kube-bench/*`):**
  - `POST /{clusterId}` (`KB` key): Parses kube-bench JSON (both array and `{ Controls, Totals }` v0.17+ format), computes `results_summary`, persists.
  - `GET /apiKey` (`SA, ADM`); `GET /{id}`, `GET /cluster/{clusterId}`, `GET /cluster/last/report/{clusterId}`, `GET /config/get-options`, `GET /config/get-options/{option}` (`SA, ADM, RO`); `DELETE /{id}` (`SA`).
- **Cluster Pentest (`trivy k8s` + legacy `kube-hunter`) (`/api/kubehunter/*` & `/api/cluster-pentest/*`):**
  - `POST /api/kubehunter/hunter/{clusterId}` & `POST /api/cluster-pentest/{clusterId}` (`KH` key): Auto-detects and ingests either **`trivy k8s --format json`** (primary, shipped via `charts/trivy-k8s` reusing the `m9-trawler` image) OR legacy `kube-hunter` JSON reports, normalizing findings into `{ nodes, services, vulnerabilities }` and updating the 4 Prometheus cluster vulnerability gauges.
  - `GET /api/kubehunter/apiKey` (`SA, ADM`); `GET /{id}`, `GET /cluster/{clusterId}`, `GET /cluster/{clusterId}/recent`: **`SA, ADM, RO` (fixes missing AuthGuard vulnerability from v1!)**.
  - `GET /api/cluster-pentest/config/manifest` (`SA, ADM, RO`): Generates ready-to-apply `batch/v1` `trivy k8s` Job/CronJob Helm command & YAML for the cluster.

### 2.6 Reports, Health, Info & Prometheus Metrics
- **Reports (`/api/reports/*`, all `SA, ADM, RO`):**
  1. `GET /vulnerability-export` + `/download` (streaming CSV)
  2. `GET /running-vulnerabilities` + `/download` (streaming CSV)
  3. `GET /historical-vulnerabilities` + `/download` (streaming CSV)
  4. `GET /worst-images` (top-N worst images ranked by critical → major → medium → low)
  5. `GET /vulnerability-difference` + `/download` (Date A vs Date B added/fixed/persisted CVEs)
  6. `GET /security-audit-report` (aggregates Cluster Summary + Trivy CVEs + Native Kubesec Pod Scores + Latest kube-bench + Latest Cluster Pentest into JSON or semantic `@media print` HTML report — fixes v1 RO download bug `#343`).
- **Health & Info (`PUB`):** `GET /api/health` (runs `SELECT 1` with 2s timeout → `200 { postgres: "ok", status: "healthy" }` or `503`); `GET /api/info` (`{ appname, version, gitSha, buildDate, gitTag }`).
- **Prometheus Metrics (`MetricsGuard` — bearer token or internal cluster CIDR):**
  - `GET /api/v1/metrics`: Standard Rust/HTTP metrics (`http_requests_total`, `http_request_duration_seconds`, `scan_jobs_queue_depth`, `webhook_evaluations_total`).
  - `GET /api/metrics/environment`: Preserves **all 24 exact metric names & labels** from v1 (cached 30s) so existing Grafana dashboards & alerts work seamlessly:
    - Cluster-labeled (`cluster`): `num_images_running`, `num_images_with_vulnerabilities`, `total_cves`, `num_critical_cves`, `num_fixable_critical_cves`, `num_major_cves`, `num_fixable_major_cves`, `num_medium_cves`, `num_fixable_medium_cves`, `num_low_cves`, `num_fixable_low_cves`, `num_negligible_cves`, `num_fixable_negligible_cves`, `kube_bench_passed_tests`, `kube_bench_failed_tests`, `kube_bench_tests_with_warnings`, `kube_bench_tests_with_info_alerts`, `kube_hunter_num_low_vulnerabilities`, `kube_hunter_num_medium_vulnerabilities`, `kube_hunter_num_high_vulnerabilities`, `kube_hunter_num_unknown_vulnerabilities`.
    - Namespace+Cluster-labeled (`namespace`, `cluster`): `num_pods_compliant`, `num_pods_noncompliant`, `current_pod_compliance_percentage`.

---

## 3. Core Domain Algorithms (`m9-shared` & `m9-dash`)

### 3.1 Policy & Exception Compliance Engine (`m9_shared::compliance`)
Pure, side-effect-free Rust function `evaluate_image_compliance(policy_results, global_exceptions) -> ComplianceReport`:
1. If `policy_results.is_empty()` → **Non-Compliant** (`"No scan results"`).
2. If any policy result has `encountered_error == true` → **Non-Compliant** (`"Scanner error encountered"`).
3. For each `policy_result`:
   - If `!policy.enabled` → **Compliant**.
   - If `scanners.is_empty()` → **Compliant**.
   - Determine evaluated scanners:
     - If `policy.enforcement == true`: filter to `scanner.required == true`.
     - If `policy.enforcement == false`: all scanners.
   - For each evaluated scanner:
     - If `!scanner.enabled` → **Compliant**.
     - Combine `global_exceptions` + `policy_result.exceptions` (only `status == 'active'`, today within `[start_date, end_date]`, matching cluster/namespace/image pattern).
     - **Apply Exceptions in strict precedence order:**
       1. **`override` exceptions (`exception_type == 'override'` with `alt_severity`):** Any issue whose `cve` matches `issue_identifier` (and optional `scanner_id`) is **re-classified** to `alt_severity` (e.g., `CRITICAL` → `LOW`) before threshold bucketing, recording an audit note in `ComplianceReport`.
       2. **Scanner-less `policy` exception** (`scanner_id == None`) AND empty `issue_identifier` → exempts **all** issues.
       3. **Scanner-specific `policy` exception** (`scanner_id == Some(s.id)`) AND empty `issue_identifier` → exempts **all** issues for scanner `s`.
       4. **Scanner-specific `policy` exception** matching `issue_identifier.trim().eq_ignore_ascii_case(&issue.cve)` → exempts that CVE for scanner `s`.
       5. **Scanner-less `policy` exception** matching `issue_identifier.trim().eq_ignore_ascii_case(&issue.cve)` → exempts that CVE across all scanners.
     - Group remaining non-exempt issues by effective `IssueSeverity` (`CRITICAL`, `HIGH`, `MEDIUM`, `LOW`, `NEGLIGIBLE`) and partition into `fixable` vs `unfixable`.
     - Compare against scanner limits (`fixable_*`, `unFixable_*`):
       - **Strictly consistent boundary (fixes v1 `>=` vs `<=` mismatch):** A bucket is compliant iff `count <= limit`. If `count > limit`, mark bucket issues non-compliant in `ComplianceReport` and scanner compliant = `false`.
   - Combine scanner outcomes:
     - If `policy.enforcement == true`: `all()` evaluated scanners must be compliant.
     - If `policy.enforcement == false`: `any()` evaluated scanner compliant (or `true` if 0 evaluated scanners).
4. Overall image compliance: `all()` evaluated policies must be compliant.
5. **Automatic Temporary Exceptions on Nightly Rescan:** When a scheduled rescan of a running image (`running_in_cluster == true`) detects a *newly non-compliant* CVE under a policy with `temp_exception_enabled == true`, `m9-dash` automatically inserts an `active` temporary exception (`is_temp_exception = true`, `start_date = TODAY`, `end_date = TODAY + temp_exception_days`, scoped to cluster + image + CVE) and emails all cluster admins to review it.

### 3.2 Kubernetes Validating Admission Webhook (`POST /api/clusters/{clusterId}/validation`)
1. Parse `AdmissionReview` `v1` (`apiVersion: "admission.k8s.io/v1"`, `kind: "AdmissionReview"`). Always echo back `request.uid`.
2. Load cluster. If `!cluster.is_enforcement_enabled` → return `allowed: true`.
3. Extract **every container image** from:
   - `pod.spec.containers[*].image`
   - `pod.spec.initContainers[*].image`
   - `pod.spec.ephemeralContainers[*].image`
4. For each image reference:
   - Parse `(host, repo_path, tag_or_digest)` via `m9_shared::image_ref::parse_image_ref()` (resolving registry aliases like `index.docker.io` → `docker.io`).
   - Lookup or insert image in `images`. If new or `last_scanned.is_none()`:
     - Enqueue high-priority (`priority = 10`) scan job into `scan_jobs` (`ON CONFLICT DO NOTHING`).
     - Check active cluster+namespace unscanned exceptions (`issue_identifier == ""` and `scanner_id == None`, matching `image_match` SQL `LIKE` / glob pattern).
     - If no exception covers it, add to `unscanned_images`.
   - Otherwise, add to `scanned_images`.
5. If `!unscanned_images.is_empty()` → return `allowed: false`, `status.code: 403`, `status.message: "Blocked by m9sweeper: pod contains unscanned image(s): ..."`.
6. Evaluate `evaluate_pod_compliance` across all `scanned_images` for `(cluster_id, namespace)`.
   - If non-compliant → return `allowed: false`, `status.code: 403`, `status.message: "Blocked by m9sweeper: non-compliant image(s): ..."`, and asynchronously record a `cluster_events` audit entry.
   - Else → return `allowed: true`.
7. **Fail-Open / Fail-Closed Fallback:** Controlled by `ADMISSION_CONTROLLER_DEFAULT_ACTION` (`deny` default \| `allow`) if an unexpected internal validation error occurs (DB timeout, malformed pod spec), plus Helm `failurePolicy: Ignore` (default) or `Fail` on the `ValidatingWebhookConfiguration`.
8. **Latency budget:** Target **< 50 ms p99** (pure SQL + in-memory compliance calculation; never blocks waiting for Trivy!).

### 3.3 `m9-trawler` Dual-Mode Worker & CI/CD Scanner + Pure-Rust Cloud Auth
Configuration precedence: Built-in defaults < Environment variables < optional `.env` file < CLI flags (`std::env::args()`).
1. **Two First-Class Modes:**
   - **`m9-trawler listen` (Default Cluster Worker Mode):** Polls `POST /api/trawler/jobs/claim` with configurable concurrency (`--parallel-scans` / `TRAWLER_PARALLEL_SCANNERS`, default `2`), sends 30s heartbeats, submits results to `/complete` or `/fail`, handles graceful `SIGTERM` drain.
   - **`m9-trawler scan` (Standalone CI/CD Pipeline Mode):** Invoked in CI/CD (`m9-trawler scan --url <url> --api-key <key> --cluster-name <name> --image-url <ref>` or via env vars `M9SWEEPER_URL`, `M9SWEEPER_API_KEY`, `CLUSTER_NAME`, `DOCKER_IMAGE_URL`). Fetches cluster policies & matching Docker registry credentials from `m9-dash`, runs Trivy locally, submits scan results to `m9-dash`, evaluates compliance locally/server-side, prints a concise vulnerability summary table, and exits **`0` (compliant)** or **`2` (non-compliant — fails CI/CD build)** / **`1` (runtime error)**.
   - **`m9-trawler k8s-scan` (Cluster Posture / Pentest Mode — replaces `kube-hunter`):** Invoked by `charts/trivy-k8s` CronJob (`m9-trawler k8s-scan --url <url> --api-key <key> --cluster-id <id>`). Executes `trivy k8s --report all --scanners misconfig,rbac,vuln --format json` (zero shell), normalizes cluster/node/RBAC/misconfiguration findings, and posts to `POST /api/cluster-pentest/{clusterId}`.
2. **Zero-Shell Invocation:** `Command::new("trivy").args(["image", "--quiet", "--timeout", "30m", "--scanners", "vuln", "--format", "json", ...])`.
3. **Cache Policy:** Uses `TRIVY_CACHE_DIR=/var/cache/trivy`. Checks DB metadata timestamp; passes `--skip-db-update` if fresher than `TRIVY_DB_TTL_HOURS` (default `6`). If `TRIVY_SERVER_URL` is configured, passes `--server <url>` instead of local DB.
4. **Cloud Auth (Zero Heavy SDKs):**
   - `BASIC`: `.env("TRIVY_USERNAME", u).env("TRIVY_PASSWORD", p)`
   - `ACR` (AWS ECR): Pure-Rust AWS SigV4 `POST https://api.ecr.{region}.amazonaws.com/` (`X-Amz-Target: AmazonEC2ContainerRegistry_V20150921.GetAuthorizationToken`), Base64-decode `AWS:<token>`, pass via `TRIVY_USERNAME=AWS` + `TRIVY_PASSWORD=<token>`.
   - `GCR`: Write `0600` temp JSON file via RAII `TempCredFile` (`Drop` zeroes & unlinks), pass `GOOGLE_APPLICATION_CREDENTIALS`.
   - `AZCR`: Pass `AZURE_CLIENT_ID`, `AZURE_CLIENT_SECRET`, `AZURE_TENANT_ID`.
5. **Parsing:** Deserialize `Metadata.RepoDigests` (extract `sha256:...` safely without panicking on missing prefix!) and `Results[*].Vulnerabilities[*]`, mapping `Severity` (`CRITICAL`, `HIGH`, `MEDIUM`, `LOW`, `NEGLIGIBLE`; ignoring `UNKNOWN`), `VulnerabilityID`, `Title`, `Description`, `PkgName`, `InstalledVersion`, `FixedVersion` (`is_fixable = !fixed.is_empty()`), `PrimaryURL`.

### 3.4 Native Pure-Rust Kubesec Scoring Engine (`m9_shared::kubesec`)
Replaces the external Go Kubesec sidecar while returning the exact `KubesecScanResults` contract (`{ object, valid, fileName, score, scoring: { critical, advise, passed } }`). Supports `Pod`, `Deployment`, `DaemonSet`, `StatefulSet`, `ReplicaSet`, `Job`, `CronJob` (multi-document YAML supported):
- **Critical rules (negative points):**
  - `Privileged` (`-30`): `securityContext.privileged == true`
  - `HostNetwork` (`-9`), `HostPID` (`-9`), `HostIPC` (`-9`)
  - `DockerSocketMounted` (`-9`): `hostPath.path` contains `docker.sock` / `containerd.sock` / `crio.sock`
  - `CapSysAdmin` (`-30`), `CapAll` (`-10`)
  - `AllowPrivilegeEscalation` (`-7`) when explicitly `true`
- **Passed rules (positive points) & Advise rules (remediation suggestions when missing):**
  - `RunAsNonRoot` (`+1`), `RunAsUserHighUID` (`+1` when `runAsUser > 10000`), `ReadOnlyRootFilesystem` (`+1`), `DropCapAll` (`+1`), `SeccompProfile` (`+1` `RuntimeDefault`/`Localhost`), `AppArmor` (`+3`), `ResourceLimitsCPU` (`+1`), `ResourceLimitsMemory` (`+1`), `ResourceRequestsCPU` (`+1`), `ResourceRequestsMemory` (`+1`), `ServiceAccountNoAutoMount` (`+1` `automountServiceAccountToken: false`), `NoDefaultServiceAccount` (`+1`), `VolumeClaimReadOnly` (`+1`).

### 3.5 Falco Webhook Ingestion, Signature & Alert Throttling
1. Parse Falco v0.45+ JSON payload (`rule`, `priority`, `output`, `output_fields["k8s.ns.name"]`, `output_fields["k8s.pod.name"]`, `output_fields["container.image.repository"]`, `output_fields["evt.time"]` nanoseconds → `DateTime<Utc>`, `tags`).
2. Compute deterministic signatures:
   - `anomaly_signature = sha256_hex(format!("{cluster_id}|{rule}|{namespace}|{image}"))`
   - `anomaly_signature_global = sha256_hex(format!("{rule}|{image}"))`
3. Evaluate cached `falco_rules` for `(cluster_id, namespace, rule, image)`:
   - If matching `ignore` rule → drop event (do not persist, return `200`).
   - If matching `silence` rule → persist event, set `skip_email = true`.
4. Persist into `project_falco_logs`.
5. If `!skip_email`, check `falco_settings` for `cluster_id`: if `send_notification_anomaly` is true, `priority` is in `severity_level`, and no `falco_email` row exists within `anomaly_frequency_days`, send alert email using configured `base_url` (fixing v1's hardcoded `dev-m9sweeper.intelletive.com` URL!) and record in `falco_email`.

### 3.6 OPA Gatekeeper `v1` Discovery & In-Memory Exception Sync
- **Discovery:** Query `GET /apis/templates.gatekeeper.sh` via the in-house K8s REST client — automatically binds to `v1` (Gatekeeper v3.24+) or falls back to `v1beta1`.
- **In-Memory Exception Block Patching (Zero Disk Writes):**
  - Fetch deployed `ConstraintTemplate` CRs directly from Kubernetes via the in-house K8s REST client.
  - If a template's Rego contains `# START M9S EXCEPTION BLOCK 1#` / `# END M9S EXCEPTION BLOCK 1#` (or block 2), regenerate the Rego clauses purely in memory with **strict Rego string literal escaping** (`serde_json::to_string(&val)` prevents Rego injection!), and apply a Server-Side Merge Patch (`PATCH` with `application/merge-patch+json`) only when the generated Rego diff is non-empty.
  - Bundled blueprints live inside `crates/m9-dash/blueprints/` (embedded via `build.rs` `include_bytes!`, updated for OPA Rego v1 `import rego.v1`).
