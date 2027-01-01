# 04 — Frontend (Svelte 5 + DaisyUI v5) & Automated Documentation Website

> **Scope:** Complete SPA architecture, zero-runtime-dependency component library, Svelte 5 Runes state management, layouts, every route/page/modal specification, `data-testid` contracts for Playwright, and the automated pure-Svelte `/docs` + Playwright/AI walkthrough pipeline.

---

## 1. Frontend Architecture & Build Setup

### 1.1 Stack & Output
- **Framework:** Pure **Svelte `5.61+`** (Runes mode: `$state`, `$derived`, `$effect`, `$props`) + **Vite `6+`** + ~60-line History API Runes router (`src/lib/router.svelte.ts`, central typed route table with RBAC guards — no SvelteKit runtime overhead).
- **Styling:** Tailwind CSS `4.3+` (`@tailwindcss/vite`) + DaisyUI `5.8+` (pure CSS, zero runtime JS) with `light`/`dark` semantic themes persisted in `localStorage` + `data-theme` on `<html>`.
- **Zero Runtime Dependencies:** `frontend/package.json` keeps `"dependencies": {}` completely empty.
- **Asset Pre-Compression:** Post-build Node script (`scripts/precompress.mjs` using built-in `node:zlib`) generates `.br` (Brotli-11) and `.gz` (Gzip-9) next to every file in `frontend/dist/`, which `m9-dash` embeds via a 25-line `build.rs` `include_bytes!` table.

### 1.2 Core Client Modules (`frontend/src/lib/`)
- **`api/client.ts`**: Typed `fetch` wrapper with:
  - `credentials: 'include'` (sends `HttpOnly` `m9_session` cookie automatically).
  - Centralized `ApiError` parsing (`{ error: { code, message, details } }`).
  - Automatic redirect to `/public/login` on `401 Unauthorized` (with guard against redirect loops).
  - Explicit non-retry on `403 Forbidden` (shows permission alert instead of looping — prevents v1 `#345` regression).
  - Streaming blob helper (`downloadFile(url, fallbackFilename)`) for CSV/HTML exports.
- **`stores/auth.svelte.ts`**: Reactive `$state` holding `{ user, loading, initialized }`, derived helpers `isSuperAdmin`, `isAdminOrAbove`, `isReadOnly`, `hasRole(roles[])`. Bootstrapped once via `GET /auth/check-status`.
- **`stores/toast.svelte.ts`**: Global toast notification queue (`success`, `error`, `warning`, `info`) auto-dismissing after 5s.
- **`stores/site.svelte.ts`**: Caches public site title & logo URL from `/api/settings/site/title` & `/logo`.
- **`utils/format.ts`**: Zero-dependency formatters using native `Intl.DateTimeFormat`, `Intl.RelativeTimeFormat`, and `Intl.NumberFormat`.

---

## 2. Zero-Dependency Reusable Component Library (`frontend/src/lib/components/`)

| Component | Implementation & Behavior |
|---|---|
| **`DataTable.svelte`** | Generic typed table (`columns`, `rows`, `total`, `page`, `limit`, `sortBy`, `sortDir`, `loading`). Renders DaisyUI `table table-zebra`, clickable sort headers, skeleton rows while loading, clean empty state, and `join` pagination bar. |
| **`Modal.svelte` & `ConfirmDialog.svelte`** | Native `<dialog class="modal">` with DaisyUI `modal-box`, `Escape` close, backdrop click close, accessible focus trap, and `confirmText`/`destructive` variants. |
| **`ToastHost.svelte`** | DaisyUI `toast toast-end toast-bottom` rendering active `toastStore` alerts. |
| **`SvgChart.svelte`** | Pure reactive Svelte 5 `<svg>` charting component supporting **4 modes**: `donut` (compliance gauges), `bar` (severity totals), `stacked-bar` (historical CVEs by severity), `line` (compliance & vulnerability trends over time). Responsive `viewBox`, hover crosshair tooltip (`$state`), DaisyUI theme CSS variables (`--color-error`, `--color-warning`, `--color-info`, `--color-success`), accessible `<title>` & `<desc>`. |
| **`JsonSchemaForm.svelte`** | ~150-line recursive Svelte 5 component rendering Gatekeeper `openAPIV3Schema` constraint parameter schemas (`object`, `array`, `string`, `integer`/`number`, `boolean`, `enum`) into DaisyUI inputs/toggles/tag arrays — replaces vendored `@ajsf`. |
| **`YamlEditor.svelte`** | Line-numbered monospace `<textarea>` with tab-key indentation, copy/download buttons, and inline server validation error highlighting — zero CodeMirror bloat. |
| **`DateRangePicker.svelte`** | Native `<input type="date">` inputs + quick preset buttons (`7d`, `30d`, `90d`, `Today`). |
| **`RoleGate.svelte`** | Wrapper `{#if auth.hasRole(allowed)}{@render children()}{/if}` for declarative UI gating (paired with server-side RBAC). |
| **`SeverityBadge.svelte`** | Semantic DaisyUI badges (`CRITICAL`→`badge-error`, `HIGH`→`badge-warning`, `MEDIUM`→`badge-info`, `LOW`→`badge-neutral`, `NEGLIGIBLE`→`badge-ghost`). |
| **`Icon.svelte`** | Tree-shaken inline `<svg>` path lookup (~40 crisp 24×24 icons) — zero icon font requests. |

---

## 3. Application Shells & Layouts

1. **Public Auth Layout (`routes/public/+layout.svelte`):**
   - Full-viewport centered layout, subtle gradient background, top-right Light/Dark theme toggle, centered DaisyUI `card bg-base-100 shadow-xl w-full max-w-md` displaying dynamic site logo & title.
2. **Private App Layout (`routes/private/+layout.svelte`):**
   - **Top Navbar (`h-16 border-b`):** Mobile drawer toggle, brand logo + title, global **Cluster Quick-Switcher** dropdown, **Docs (`/docs`)** link, Theme toggle, and User Avatar dropdown (`Profile`, `Change Password`, `About`, `Sign Out`).
   - **Primary Left Sidebar (`w-64` desktop / drawer mobile):**
     - `Dashboard` (`/private/dashboard`)
     - Active Cluster shortcut section (when inside a cluster)
     - `Organization` section (role-filtered): Policies, Exceptions, Docker Registries, Falco Rules, Users (`ADM+`), Single Sign-On (`SA`), API Keys (`SA`), Audit Logs (`SA`), Site Settings (`SA`).
3. **Cluster Workspace Layout (`routes/private/clusters/[id]/+layout.svelte`):**
   - Cluster header strip: Cluster Name, Group badge, Webhook status pill (`Enforced`/`Monitor`), Last Scraped timestamp, and responsive horizontal/side sub-navigation tabs:
     `Summary` | `Info` | `Images` | `Namespaces & Pods` | `Gatekeeper` | `Kubesec` | `Falco` | `kube-bench` | `Cluster Pentest` | `Reports`.
4. **Organization Layout (`routes/private/org/+layout.svelte`):**
   - Consistent header + tab/rail navigation across all organization-wide management screens.

---

## 4. Complete Page, Feature & Modal Specification

> **Playwright Selector Contract:** Every interactive element uses predictable `data-testid="<domain>-<element>"` attributes (e.g., `login-email`, `login-submit`, `cluster-card-{id}`, `policy-create-btn`, `exception-approve-btn`).

### 4.1 Public Pages (6 Routes)
1. **`/public/login`** (`login-page`):
   - Fetches `/auth/available-providers`.
   - Renders Local email/password form (`login-email`, `login-password`, `login-submit`), LDAP provider tabs/forms when configured, and OAuth2/OIDC redirect buttons (Google, Azure AD, Generic OIDC).
   - Links to `/public/reset-password`.
2. **`/public/login-error`**: Reuses Login view with dismissible DaisyUI `alert-error` banner displaying decoded error reason.
3. **`/public/external-auth/[code]`**: Displays DaisyUI `loading-spinner` while finalizing session bootstrap and redirecting to `/private/dashboard`.
4. **`/public/reset-password`**: Email input form posting to `POST /auth/account/reset-password`; displays neutral confirmation message.
5. **`/public/reset-password/[token]`**: New password + confirm password form (min 12 chars + strength bar) posting to `POST /auth/account/reset-password/post`.
6. **`/public/account-activation/[token]`**: Same password-set view posting to `POST /auth/account/activate-user`.

### 4.2 Dashboard & User Pages (4 Routes)
7. **`/private/dashboard` & `/private/dashboard/group/[groupId]`**:
   - Cluster Group tabs bar + "+ Group" button (`ADM+`, opens `ClusterGroupModal`: create/rename/delete group).
   - Search filter + "+ Add Cluster" button (`ADM+`, opens `AddClusterWizardModal`).
   - Responsive grid of **Cluster Cards**: Cluster name, tags, Compliance donut `SvgChart`, running pod count, Critical/High/Medium/Low CVE badges, last scan time, click navigates to `/private/clusters/{id}/summary`.
8. **`/private/profile`**: Edit own `firstName`, `lastName`, `phone`, avatar image upload (`/common/file-management/upload`).
9. **`/private/change-password`**: Current password + new password + confirm (`POST /auth/account/change-password`). Disabled notice for SSO/LDAP accounts.
10. **`/private/about`**: Displays build version, git SHA, build date (`/api/info`), Apache 2.0 license, and links to `/docs`.

### 4.3 Cluster Workspace Pages (22 Routes)
11. **`/private/clusters/[id]/summary`**:
    - Top 4 KPI `stat` cards: Running Images, Pod Compliance %, Total CVEs (Critical/High highlight), Active Policy Violations.
    - 2-column chart row: `SvgChart` (severity bar) + `SvgChart` (14-day compliance/CVE trend line).
    - Bottom table: Recent Cluster Events (`/api/clusters/{id}/events`) with level badge (`info`/`warn`/`error`).
12. **`/private/clusters/[id]/info`**:
    - Cluster metadata card (name, group, K8s server, tags, grace period).
    - Enforcement toggle switches (`ADM+`): **Validating Webhook Active** (`PUT /activate-webhook`) & **Image Scanning Enforcement** (`PUT /activate-image-scanning-enforcement`).
    - Actions (`ADM+`): `Edit Cluster` modal, `Service Account Wizard` modal (generates modern K8s 1.34–1.38 least-privilege RBAC + `kubectl create token` commands + live `Test Connection` button calling `POST /api/clusters/test-service-account`), `Delete Cluster` confirm dialog.
13. **`/private/clusters/[id]/images`**:
    - Filter bar: Search query, "Running Only" toggle, compliance filter, severity filter, "Advanced Search" modal.
    - Action buttons (`ADM+`): "+ Add Image" modal, "Scan All Images" confirm dialog.
    - `DataTable`: Image URL/Name:Tag, Running badge, Scan Status (spinner if `scan_queued`), Compliance badge, Critical/High/Medium/Low counts, Last Scanned, Row Actions (`View Scans`, `Rescan` [`ADM+`], `Delete` [`ADM+`]).
14. **`/private/clusters/[id]/images/image-scan/[imageId]`**:
    - Image header (digest, full ref, running namespaces, rescan button, live `scan-queue-status` polling while queued).
    - Scan date selector dropdown (`/api/clusters/images/image-scan-dates`).
    - Policy Compliance breakdown cards + per-scanner results table linking to Scanner Details.
15. **`/private/clusters/[id]/images/image-scan/[imageId]/scanner/[scannerId]`**:
    - Full CVE Issues `DataTable`: CVE ID (linked to NVD/PrimaryURL), Package, Installed → Fixed Version, Severity badge, Fixable badge, Compliant/Exception status.
    - "Download CSV" button (works for `RO` too!) + Row click opens `IssueDetailsModal` (full description, raw JSON, "+ Request/Create Exception" shortcut pre-filling cluster/image/CVE).
16. **`/private/clusters/[id]/kubernetes-namespaces`**:
    - Live vs Historical date picker toggle.
    - `DataTable` of Namespaces with compliance badge, pod count, click drills into `/kubernetes-namespaces/{ns}/pods`.
17. **`/private/clusters/[id]/kubernetes-namespaces/[namespace]/pods`**:
    - Live vs Historical date picker + search.
    - `DataTable` of Pods with phase status, compliance badge, image count, click drills into Pod Details.
18. **`/private/clusters/[id]/kubernetes-namespaces/[namespace]/pods/[pod]`**:
    - Pod metadata card with **top-right Gatekeeper Compliance status icon/button** (opens pod-scoped Gatekeeper Violations modal/drawer showing every active Gatekeeper violation for this pod) + `DataTable` of all containers (`container`, `init`, `ephemeral`) showing image ref, digest, compliance badge, and link to Image Scan Result.
19. **`/private/clusters/[id]/gatekeeper`**:
    - Status banner (Installed Gatekeeper `v1` vs Not Installed + "Install Wizard" modal with Helm 3 / Gatekeeper v3.24 instructions).
    - Native K8s `ValidatingAdmissionPolicy` summary accordion (read-only).
    - Actions (`ADM+`): "+ Deploy from Blueprints" modal (searchable library of embedded Rego v1 templates), "+ Create Custom Template" modal (`YamlEditor`).
    - `DataTable` of deployed `ConstraintTemplates` (Name, Constraints count, Total Violations badge, Actions: View/Delete).
20. **`/private/clusters/[id]/gatekeeper/[templateName]`**:
    - Tabs: **Constraints** (`DataTable` with Enforcement Action, Match Kinds/Namespaces, Violations count button → `ViolationsModal`, "+ Add Constraint" modal using `JsonSchemaForm.svelte` + match criteria builder, Edit/Delete [`ADM+`]) and **Template Manifest / Rego** (`YamlEditor` with Save [`ADM+`]).
21. **`/private/clusters/[id]/kubesec`**:
    - Mode Tabs: **Scan Live Pod** (Namespace selector → Pod selector → "Score Pod" button) and **Scan YAML Manifest** (file upload dropzone or paste in `YamlEditor` → "Score Manifest").
    - Results Panel: Large numeric Score gauge (`>=0` pass / `<0` fail), collapsible `Critical` (red), `Advise` (yellow), and `Passed` (green) rule tables showing ID, Selector, Reason, Points.
22. **`/private/clusters/[id]/falco`**:
    - Filter bar: Priority multi-select, Date Range, Namespace, Pod, Image, Signature.
    - Actions: "Download CSV" (enabled for `RO`!), "Cluster Falco Settings" button (`ADM+`), "Setup Instructions" modal (shows webhook URL + Falco v0.45 values snippet).
    - `DataTable` of Falco events; row click → Detail page; `{}` icon → `FalcoJsonModal`.
23. **`/private/clusters/[id]/falco/more/[eventId]/signature/[signature]`**:
    - Event detail card + 14-day occurrence frequency `SvgChart` (`/api/falco/count`) + Related Events `DataTable` + "+ Silence/Ignore Rule" button (`ADM+`, pre-fills `FalcoRuleModal`).
24. **`/private/clusters/[id]/falco/settings`** (`ADM+`):
    - Form for `sendNotificationAnomaly` toggle, `anomalyFrequencyDays`, `whoToNotify` (`allAdmin` vs `custom`), `emailList`, `severityLevel` checkboxes.
25. **`/private/clusters/[id]/kubebench`**:
    - Latest CIS summary `stat` cards (Pass / Fail / Warn / Info) + "Run kube-bench" modal (select target: EKS, AKS, GKE, ACK, Master, Node → renders ready-to-apply `batch/v1` YAML from `/api/kube-bench/config/get-options/{opt}`).
    - Historical reports `DataTable` (click → details; delete [`SA`]).
26. **`/private/clusters/[id]/kubebench/[id]`**:
    - Expandable CIS sections (1. Control Plane, 2. etcd, 4. Worker Nodes, 5. Policies) showing Pass/Fail/Warn/Info badges and remediation text per check.
27. **`/private/clusters/[id]/kubehunter` & `/[id]`** *(UI label: "Cluster Pentest")*:
    - Cluster Pentest report history table powered by **`trivy k8s`** (`charts/trivy-k8s`) with full backward-compatible viewing for legacy `kube-hunter` reports + "Run Audit" wizard modal generating the `charts/trivy-k8s` Helm Job/CronJob command + report detail tabs (Nodes/Resources, Services/RBAC, Vulnerabilities & Misconfigurations).
28. **`/private/clusters/[id]/reports`** (Hub + **All 8 Sub-Pages**):
    - `vulnerability-export`: Filterable CVE table + Streaming CSV export.
    - `running-vulnerabilities`: Currently running images/CVEs + Streaming CSV export.
    - `historical-vulnerabilities`: Date-range history table + `SvgChart` trend + CSV export.
    - `vulnerability-visualization`: Multi-panel SVG dashboard (severity distribution, namespace heatmap bar, fixable vs unfixable donut).
    - `worst-images`: Top-N worst images ranked table with direct scan links.
    - `vulnerability-difference-over-time`: Daily net-change line/bar `SvgChart` + table.
    - `vulnerability-difference-by-date`: Date A vs Date B pickers showing New CVEs, Fixed CVEs, Persisted CVEs + CSV download.
    - `security-audit-report`: Executive summary combining Cluster Info, Trivy CVE Totals, Kubesec Scores, kube-bench CIS Summary, and Cluster Pentest findings; styled with clean `@media print` CSS for instant browser Save-to-PDF + HTML download (accessible to `RO`, `ADM`, `SA`).

### 4.4 Organization Settings Pages (15 Routes)
29. **`/private/users`, `/users/create`, `/users/edit/[id]`** (`ADM+`): User CRUD table + form with multi-role checkboxes (ADM cannot assign/edit `SUPER_ADMIN`).
30. **`/private/single-sign-on`** (`SA`): External auth provider table + `ProviderModal` covering:
    - **OAuth2 / OIDC** (Google, Microsoft Entra ID / Azure AD, Generic OIDC): `authName`, `clientId`, `clientSecret`, `authorizationUri`, `accessTokenUri`, `accessScopes`, `allowedUserDomains` (comma-separated domain allowlist; auto-provisions `READ_ONLY`), `isActive`.
    - **LDAP** (all 14 fields): `authName`, `providerType`, `url` (`ldap://`/`ldaps://`), `userSearchBase`, `usernameAttribute`, `adminDn`, `adminPassword`, `defaultUserAuthority` (`None`/`READ_ONLY`/`ADMIN`/`SUPER_ADMIN`), `groupSearchBase`, `groupClass`, `groupMemberAttribute`, `groupMemberUserAttribute`, `groupAuthLevelAttribute`, `groupAuthViewOnlyValue`, `groupAuthAdminValue`, `groupAuthSuperAdminValue`, `isActive`.
31. **`/private/policies`, `/policies/create`, `/policies/[id]/edit`**: Policy list (`All`) & editor (`ADM+`) including grace periods (`newScanGracePeriod`, `rescanGracePeriod`), **Automatic Temporary Exceptions** toggle (`tempExceptionEnabled` + `tempExceptionDays`), enforcement toggle, cluster multi-select, and embedded **Scanners** manager (Trivy scanner thresholds for all 10 fixable/unfixable severity limits).
32. **`/private/exceptions`, `/exceptions/create`, `/exceptions/[id]`, `/exceptions/[id]/edit`**:
    - List with status filter (`active`, `review`, `inactive`) and type badge (`Policy` / `Override` / `Gatekeeper` + `Temp` pill).
    - Create/Edit form (open to `RO` as "Request Exception" → saved as `review`) supporting all 3 exception types:
      - **Policy Exception:** Target clusters, namespaces, policies, optional scanner, `imageMatch`, optional `issueIdentifier` (CVE).
      - **Override Exception:** Target CVE (`issueIdentifier`) + **`altSeverity`** dropdown (`CRITICAL`/`HIGH`/`MEDIUM`/`LOW`/`NEGLIGIBLE`) to re-classify severity instead of blanket-exempting.
      - **Gatekeeper Exception:** Target `ConstraintTemplate` (`issueIdentifier`), clusters, namespaces, `imageMatch`, start/end dates (drives nightly Rego exception generation).
    - Detail page showing full scope, Approve/Reject actions (`ADM+`), and live **Comments** thread (`All`).
33. **`/private/docker-registries`, `/create`, `/edit/[id]`**: Registry list (`All`) & form (`ADM+`) with dynamic credential panels per `authType` (`NONE`, `BASIC`, `ACR` [AWS ECR], `GCR`, `AZCR`) and hostname alias tag input.
34. **`/private/falco`**: Org-wide Falco Rules table (`All`) + `FalcoRuleModal` (`ADM+`: Action `silence`/`ignore`/`email`, rule name, image pattern, all/selected clusters & namespaces).
35. **`/private/api-key`, `/create`, `/edit/[id]`** (`SA`): API key table + create form + **one-time Secret Reveal Modal** with copy button.
36. **`/private/audit-logs`** (`SA`): Filterable audit trail (entity type dropdown, entity ID, user, date range), row click → JSON diff viewer modal, Streaming CSV download.
37. **`/private/settings`** (`SA`): Organization site title, logo upload preview, general settings editor.

---

## 5. Automated Documentation Website & AI Walkthrough Pipeline (`rewrite/docs/`)

### 5.1 Documentation Site Architecture
- **Stack:** Pure **Svelte 5 + Vite + Tailwind v4 + DaisyUI v5** (sharing the exact same ultra-lean stack as `frontend/` — zero SvelteKit/Hugo), plus **zero-backend client-side full-text search** (`/docs/search` powered by a build-time JSON inverted index).
- **Dual Delivery:**
  1. Built to `docs/dist/` (pre-compressed `.br`/`.gz`) and embedded inside `m9-dash` at `/docs/*` via `build.rs` `include_bytes!` (offline/air-gapped ready), alongside interactive OpenAPI 3.1 explorer at `/doc/` (matching legacy `/doc/`).
  2. Published to `m9sweeper.io` via GitHub Actions on release.

### 5.2 Complete Documentation Sitemap & Legacy Parity Matrix
Guarantees **100% coverage of every page in legacy `docs/content/en/`** plus completes previously empty stubs (`Monitoring & Alerting`) and adds v2 guides:

| New Docs Route (`/docs/...`) | Legacy Doc Covered | Content, Diagrams & Auto-Captured Screenshots |
|---|---|---|
| `/` & `/overview` | `en/_index.html`, `docs/_index.md`, `Overview/_index.md` | Mission, Why m9sweeper, Toolbox (Trivy, Gatekeeper, Native Kubesec, kube-bench, Falco, Cluster Pentest), Support & Bug Reporting |
| `/getting-started` | `Getting started/_index.md` | Kubernetes-native **Single-Cluster** & **Hub-and-Spoke** architecture diagrams (Mermaid/SVG) |
| `/getting-started/easy-install` | `Getting started/easy-install.md` | One-liner Helm install, required secrets, port-forward quickstart |
| `/getting-started/advanced-install` | `Getting started/advanced-install.md`, `FAQ.md` | Full Helm `values.yaml` (cleanly dropping legacy `licenseKey`/`instanceKey`), external vs bundled PostgreSQL 19, **AKS/GKE/EKS Validating Webhook TLS** (zero-config `lookup` self-signed cert default vs `cert-manager` production mode + hub-and-spoke proxy), **Falco Bulkhead mode** (`falco.bulkhead: true`), Ingress / Gateway API / Istio (`VirtualService`, `DestinationRule`, `PeerAuthentication`), SMTP/SendGrid email, S3 storage, native multi-arch `linux/arm64` (Apple Silicon), and **v1 → v2 migration CLI guide** (`m9-dash cli migrate:from-v1`) |
| `/concepts/image-scanning` | `Concepts/Image Scanning/_index.md`, `automating-scanning.md` | Trivy architecture, automatic scanning of new images, policy rescan periods, auto-captured Images & Scan Result screenshots |
| `/concepts/image-scanning/cicd-pipelines` | `Concepts/Image Scanning/scanning-in-cicd-pipelines.md` | Standalone `m9-trawler scan` CLI & container examples for GitHub Actions, GitLab CI, Jenkins, exit codes (`0`/`2`/`1`) |
| `/concepts/image-scanning/setting-up-policies` | `Enforcing Compliance/setting-up-policies.md` | Policy settings, Trivy 10-threshold matrix, enforcement vs non-enforcement semantics, screenshots |
| `/concepts/image-scanning/webhook-enforcement` | `installing-webhook.md`, `enabling-enforcement.md` | Installing `ValidatingWebhookConfiguration` `v1`, AKS/GKE private API server notes, `ADMISSION_CONTROLLER_DEFAULT_ACTION`, enabling enforcement toggle, screenshots |
| `/concepts/image-scanning/exceptions` | `Enforcing Compliance/reviewing-exceptions.md` | Creating & requesting exceptions (`Active`/`In Review`/`Inactive`), **Policy** vs **Override (`alt_severity`)** vs **Gatekeeper** types, **Automatic Temporary Exceptions** (`temp_exception_enabled` + admin emails), Comments thread, screenshots |
| `/concepts/gatekeeper/getting-started` | `Gatekeeper/_index.md`, `getting-started.md` | OPA Gatekeeper v3.24+ (`templates.gatekeeper.sh/v1`, Rego v1), installation, K8s-native `ValidatingAdmissionPolicy` overview |
| `/concepts/gatekeeper/managing-constraints` | `Gatekeeper/managing-contraints.md` | Blueprint library deployment, creating Constraints via auto-generated `JsonSchemaForm`, Audit vs Enforcement mode, screenshots |
| `/concepts/gatekeeper/exceptions` | `Gatekeeper/reviewing-exceptions.md` | Gatekeeper exceptions & automated in-memory Rego exception block syncing, screenshots |
| `/concepts/gatekeeper/pod-compliance` | `Gatekeeper/reviewing-pod-compliance.md` | Workloads → Namespace → Pod → top-right Gatekeeper Violations drill-down screenshots |
| `/concepts/kubesec` | `Concepts/KubeSec/_index.md` | Native pure-Rust Kubesec scoring (live pod & YAML upload), full rule catalog & point table, screenshots |
| `/concepts/kube-bench` | `Concepts/KubeBench/_index.md` | CIS Kubernetes Benchmarking (v0.17+), Helm Job/CronJob wizard (EKS/AKS/GKE/ACK/Master/Node), remediation drill-down, screenshots |
| `/concepts/cluster-pentest` | `Concepts/KubeHunter/_index.md` | Cluster security posture & pentesting via built-in **`charts/trivy-k8s`** (`m9-trawler k8s-scan`, replacing archived `kube-hunter` with zero new dependencies) + legacy `kube-hunter` report compatibility, screenshots |
| `/concepts/falco` | `Concepts/Falco/_index.md` | Falco v0.45 modern eBPF + Falcosidekick Helm install, minimum priority levels, anomaly signatures, cluster email settings, org rules (`silence`/`ignore`/`email`), **Falco Bulkhead deployment**, screenshots |
| `/concepts/reports-and-audit` | *(New — fills v1 docs gap!)* | All 8 Vulnerability Reports (including Security Audit Report print/PDF), CSV exports, Organization Audit Logs, screenshots |
| `/concepts/monitoring-and-alerting` | `Monitoring & Alerting/_index.md`, `prometheus-requirements.md` *(completes empty v1 stubs!)* | Prometheus Operator requirements, complete catalog of all 24 environment gauges + HTTP/queue metrics, `ServiceMonitor`, `PrometheusRule` alerts, bundled Grafana dashboard screenshots |
| `/concepts/single-sign-on/oauth2` | `SignOnMethods/_index.md`, `oauth2.md` | Google OAuth2, Microsoft Entra ID (Azure AD), Generic OIDC, PKCE setup, `allowedUserDomains` & `READ_ONLY` auto-provisioning, screenshots |
| `/concepts/single-sign-on/ldap` | `SignOnMethods/ldap.md`, `README.LDAP.md` | All 14 LDAP configuration fields, group authority precedence (overrides default even if lower; `None` denies access), local OpenLDAP Docker/Podman & K8s testing guide with full `.ldif` example, screenshots |
| `/reference/dash-parameters` | `Reference/dash-parameters.md` | Complete `m9-dash` env var table (Server, Postgres, Encryption, Email/SMTP/SendGrid, File Storage/S3, Admission Webhook, Cron, Retention) + auto-generated Helm `values.schema.json` tables |
| `/reference/trawler-parameters` | `Reference/trawler-parameters.md`, `trawler/README.md` | Complete `m9-trawler` CLI help (`listen` & `scan` modes), env vars, precedence rules, Trivy DB cache & `--server` mode |
| `/reference/api-docs` & `/doc/` | `Reference/api-docs.md` | Link & embedded OpenAPI 3.1 interactive reference served from `m9-dash` (`openapi.yaml` verified in CI) |
| `/reference/cli` | *(New)* | Auto-generated from `m9-dash cli --help` (`database:*`, `users:init`, `cluster:*`, `migrate:from-v1`, `demo:seed`) |
| `/contributing` & `/license` | `Contribution guidelines/_index.md`, `License/_index.md` | Unified `/rewrite` monorepo developer guide (Docker/Podman, unit/integration/E2E & K8s matrix commands), Apache 2.0 License |
| `/search` | `en/search.md` | Instant client-side full-text documentation search |

### 5.3 Deterministic Demo Seed + Playwright/AI Visual Walkthrough Pipeline
1. **Demo Seeder (`m9-dash cli demo:seed`):** Seeds an ephemeral local `k3d`/`kind` cluster with realistic, non-sensitive demo data: 2 Cluster Groups, 3 Clusters, 12 Images (compliant & non-compliant with realistic Trivy CVEs), 3 Policies (including temporary-exception-enabled policy), 5 Exceptions (`policy`, `override` with `alt_severity`, `gatekeeper`, `temp`, `review` with comments), 3 Gatekeeper v1 ConstraintTemplates (with active pod violations), 25 Falco events, 2 kube-bench CIS reports, and 14 days of historical snapshots.
2. **Playwright Visual Capture (`docs/scripts/capture-docs.ts`):**
   - Boots against the seeded local cluster at fixed viewports (`1440×900` desktop + `390×844` mobile).
   - Freezes/masks dynamic timestamps for deterministic git diffs.
   - Clicks through **every UI page, wizard, tab, and modal referenced in the table above** in both `m9light` and `m9dark` themes, replacing all legacy `img*.png` assets with auto-generated PNGs in `docs/static/images/generated/<guide>-<step>-<theme>.png`.
   - Asserts zero broken images, zero console errors, and zero HTTP 4xx/5xx responses.
3. **AI Walkthrough Verification Agent (`docs/scripts/ai-doc-audit.md`):**
   - On every release (or PR modifying UI/routes), an AI browser agent executes every step-by-step tutorial in `docs/src/content/` against the live seeded app, verifying every label, button, route, modal, and CLI command works verbatim, flagging any drift and regenerating outdated prose/screenshots automatically.
