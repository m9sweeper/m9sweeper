export interface DocGuide {
	id: string;
	category: string;
	title: string;
	summary: string;
	body: string;
}

export const DOC_GUIDES: DocGuide[] = [
	{
		id: 'overview',
		category: 'Overview',
		title: 'm9sweeper v2 Overview',
		summary: 'Zero-bloat Kubernetes security platform in Rust + Pure Svelte 5 + DaisyUI v5 for K8s 1.31–1.38.',
		body: `m9sweeper v2 unifies Trivy image scanning with CycloneDX SBOM inventory & cross-cluster package search, Kubernetes RBAC & Pod Security Admission (PSA) posture auditing, native Rustls HTTPS Validating Admission Webhooks (AdmissionReview v1), OPA Gatekeeper v3 (Rego v1), native pure-Rust Kubesec scoring, Falco runtime IDS (with optional bulkhead isolation), kube-bench CIS benchmarks, trivy-k8s Cluster Pentesting, Multi-Cluster Drift & SARIF 2.1.0 reporting, 6-component Live Health Probes, and a 100% in-browser Human-in-the-Loop AI Security Copilot (WebLLM Qwen3.5 4B/9B, OpenRouter Free, Ollama, Gemini, Anthropic, OpenAI) into a single low-memory Rust control plane (m9-dash, ultra-lean pure FROM scratch image with 0 OS packages, zero OpenSSL, zero unsafe-libyaml, in-house pure-Rust YAML 1.2 / SMTP / LDAPv3 BER / K8s REST, direct sqlx-postgres, UID 10050, native shell-free HEALTHCHECK & 0 Trivy CVEs across all severities) and tri-mode scanner (m9-trawler on FROM scratch, digest-pinned Trivy binary with 0 CVEs across all severities).

All workloads run under Kubernetes Pod Security Standards "restricted" (runAsNonRoot, readOnlyRootFilesystem, seccompProfile: RuntimeDefault, capabilities drop ALL) across the last 8 Kubernetes releases (1.31–1.38) with zero runtime npm dependencies and audited pure-Rust cryptography (zero OpenSSL).`
	},
	{
		id: 'easy-install',
		category: 'Getting Started',
		title: 'Easy Install (Helm 3)',
		summary: 'Install m9sweeper v2 on Kubernetes 1.31–1.38 in one Helm command.',
		body: `Create a PSS-restricted namespace and install with bundled PostgreSQL 19, native HTTPS Validating Webhook, Falco Bulkhead, and scheduled trivy-k8s pentesting:

kubectl create namespace m9sweeper-system
kubectl label namespace m9sweeper-system pod-security.kubernetes.io/enforce=restricted

helm upgrade --install m9sweeper ./charts/m9sweeper -n m9sweeper-system \\
  --set global.encryptionKey=$(openssl rand -hex 32) \\
  --set global.apiKey=m9s_trawler.$(openssl rand -hex 16) \\
  --set dash.validatingWebhook.enabled=true \\
  --set dash.falco.bulkhead=true \\
  --set trivyK8s.enabled=true

The initContainer automatically runs "m9-dash cli bootstrap" to apply all 49 tables + 0002_query_indexes.sql + 0003_sbom_and_posture.sql, seed the default SuperAdmin, default cluster, registries, and Trawler API key.`
	},
	{
		id: 'advanced-install',
		category: 'Getting Started',
		title: 'Advanced Install (TLS, Ingress, Gateway API, Istio, Bulkhead)',
		summary: 'Production Helm configuration: native Rustls HTTPS webhook TLS, cert-manager, Gateway API HTTPRoute, Falco bulkhead, SMTP/SendGrid.',
		body: `Admission Webhook TLS:
• Zero-config mode (default): Helm generates a CA + leaf cert via genSignedCert/lookup in Secret "<release>-webhook-tls", mounts it at /etc/m9-tls, and starts m9-dash's native tokio-rustls HTTPS listener on port 8443 (Service port 443).
• cert-manager mode: Set dash.validatingWebhook.certManager.enabled=true to inject caBundle via cert-manager.io/inject-ca-from.

Ingress & Service Mesh:
• Enable dash.ingress.enabled=true for Ingress v1 or dash.gatewayApi.enabled=true for Gateway API v1 HTTPRoute.
• Enable dash.istio.enabled=true for Istio PeerAuthentication / mTLS support.

Falco Bulkhead Isolation:
• Enable dash.falco.bulkhead=true to deploy a dedicated "<release>-dash-falco" Deployment + Service running M9_SERVER_MODE=falco-only. Only /api/falco/* and /api/health are exposed; control-plane endpoints return 404.`
	},
	{
		id: 'image-scanning',
		category: 'Image Scanning',
		title: 'Automated Trivy Image Scanning & CycloneDX SBOMs',
		summary: 'PostgreSQL SKIP LOCKED job queue, persistent Trivy DB TTL cache, bulk Scan All, CycloneDX SBOM capture, "Where is Package X Running?" search, and CVE CSV export.',
		body: `m9-dash enqueues image scan jobs into PostgreSQL scan_jobs (eliminating RabbitMQ). m9-trawler listen claims jobs atomically with FOR UPDATE SKIP LOCKED, sends 30s lease heartbeats, and skips redundant Trivy DB downloads within M9_TRIVY_DB_TTL_HOURS.

Inside PSS-restricted pods (readOnlyRootFilesystem: true), m9-trawler executes Trivy with current_dir, TMPDIR, and HOME directed to the writable /tmp/trivy-cache emptyDir, capturing both vulnerability reports and a full CycloneDX SBOM ("trivy image --format cyclonedx") stored in image_sboms and indexed in image_sbom_components.

In the Cluster → Images tab:
• Search across all clusters for affected libraries ("Where is Package X Running?", e.g. openssl < 3.0.15) via GET /api/sbom/search?package=openssl&ltVersion=3.0.15 — returning matching clusters, images, installed versions, PURLs, licenses, and affected running pods.
• Export per-image CycloneDX SBOM JSON via GET /api/clusters/{clusterId}/images/{imageId}/sbom?download=1 (application/vnd.cyclonedx+json) from either the Images table badge or the Image Inspect modal.
• Queue single images (+ Queue Scan), rescan individual images, or trigger bulk "Scan All" (POST /api/clusters/{clusterId}/images/scan-all).
• Click "Inspect" on any image to view individual persisted CVEs (image_scan_results_issues) with package, installed version, fixed version, and one-click Export CVEs CSV (/api/images/scan/issues/{id}/download).`
	},
	{
		id: 'rbac-psa-posture',
		category: 'Security Tools',
		title: 'Kubernetes RBAC & Pod Security Admission (PSA) Posture Audit',
		summary: 'Automatic detection of cluster-admin / wildcard * ClusterRoleBindings and namespaces missing pod-security.kubernetes.io/enforce=restricted.',
		body: `During every "m9-dash cli cluster:sync" cycle (and the scheduled background sync), m9-dash audits the cluster's live Kubernetes RBAC and Pod Security Admission configuration:

• Pod Security Admission (PSA): Inspects all non-system namespaces and flags any namespace missing "pod-security.kubernetes.io/enforce=restricted" (HIGH if unlabeled or privileged, MEDIUM if baseline) with an exact "kubectl label namespace ..." remediation command.
• RBAC Least-Privilege Audit: Scans ClusterRoles for wildcard "*" verbs on "*" resources (HIGH) and ClusterRoleBindings granting "cluster-admin" (CRITICAL) or binding wildcard ClusterRoles (HIGH) to non-system subjects, surfacing the bound subjects directly in the finding.

Findings are persisted in cluster_posture_findings (indexed by cluster_id, category, severity), served via GET /api/clusters/{clusterId}/posture-audit, displayed in the Cluster → Summary tab, and accessible to the AI Security Copilot via the get_posture_audit read tool.`
	},
	{
		id: 'cicd-pipelines',
		category: 'Image Scanning',
		title: 'Scanning in CI/CD Pipelines',
		summary: 'Gate GitHub Actions, GitLab CI, and Jenkins builds with m9-trawler scan.',
		body: `Run m9-trawler scan in your build pipeline:

m9-trawler scan --url https://m9.example.com --api-key $M9_API_KEY --cluster-name prod --image-url ghcr.io/org/app:sha

Exit codes:
• 0 — Compliant with cluster policies
• 2 — Non-compliant (fail CI/CD build)
• 1 — Runtime or connectivity error`
	},
	{
		id: 'policies',
		category: 'Image Scanning',
		title: 'Policies & Standalone Scanners CRUD',
		summary: 'Configure 10-threshold fixable/unfixable severity limits, grace periods, Automatic Temporary Exceptions, and Scanners.',
		body: `Policies evaluate Trivy findings with strict count <= limit boundary semantics across 10 severity buckets (fixable/unfixable Critical, Major, Medium, Low, Negligible).

Enabling tempExceptionEnabled automatically creates time-bounded temporary exceptions for newly discovered CVEs on running workloads and alerts admins.

Manage scanners either inline on a policy or via the standalone Scanners REST API:
• GET/POST /api/scanners
• GET /api/scanners/policy/{policyId}
• PUT/DELETE /api/scanners/{id}`
	},
	{
		id: 'webhook-enforcement',
		category: 'Image Scanning',
		title: 'Validating Admission Webhook (v1 over Native Rustls HTTPS)',
		summary: 'Inspect containers, initContainers, and ephemeralContainers at Pod admission time and block unscanned or non-compliant workloads.',
		body: `POST /api/clusters/{clusterId}/validation (served over native Rustls HTTPS on Service port 443 -> container port 8443) evaluates Kubernetes AdmissionReview v1 in under 50ms p99 without blocking on Trivy.

When enforcement is enabled for a cluster (Cluster → Info → Validating Admission Webhook):
• Unscanned images are queued at priority 10 and blocked with HTTP 403 ("Blocked by m9sweeper: ... unscanned image(s)").
• Scanned non-compliant images (critical_issues > 0 without an active policy exception) are blocked with HTTP 403 ("Blocked by m9sweeper: ... non-compliant image(s)").
• Every block is automatically recorded in cluster_events (type: admission_deny) and visible on the Cluster Summary tab.
• Set ADMISSION_CONTROLLER_DEFAULT_ACTION=allow or deny to control fail-open vs fail-closed behavior if cluster lookup fails.`
	},
	{
		id: 'exceptions',
		category: 'Image Scanning',
		title: 'Policy, Override & Gatekeeper Exceptions',
		summary: '5-tier precedence including Override severity downgrade (altSeverity), comments, and READ_ONLY request review.',
		body: `Exceptions support policy, override (re-classifies CVE severity via altSeverity before threshold bucketing), and gatekeeper types.

Workflow & RBAC:
• READ_ONLY users can submit exception requests which are strictly forced to status=review server-side.
• ADMIN / SUPER_ADMIN users can approve/update/deactivate exceptions from Organization → Exceptions.
• All roles can collaborate via per-exception audit Comments (/api/comments/exception/{exceptionId}).
• Expired active exceptions are automatically transitioned to inactive by "m9-dash cli sync:exception-status".`
	},
	{
		id: 'gatekeeper-start',
		category: 'OPA Gatekeeper',
		title: 'Gatekeeper v3 (Rego v1 targets[].code)',
		summary: 'Native templates.gatekeeper.sh/v1 discovery, embedded Rego v1 blueprints, and live ConstraintTemplate/Constraint CRUD.',
		body: `m9sweeper v2 automatically discovers templates.gatekeeper.sh/v1 (falling back to v1beta1) via GET /api/clusters/{clusterId}/gatekeeper and displays live installation status and active deployed templates.

All 5 embedded blueprints (k8srequiredlabels, k8sallowedrepos, k8sdisallowedtags, k8scontainerlimits, k8spspprivilegedcontainer) use Gatekeeper v3's official targets[].code format (engine: Rego, source.version: "v1") and compile cleanly on modern OPA Gatekeeper.

From Cluster → Gatekeeper:
• Click "Deploy Template to Cluster" on any blueprint (POST /api/clusters/{id}/gatekeeper/constraint-templates) or delete deployed templates (DELETE .../constraint-templates/{name}).
• Create constraints with custom name, enforcementAction (dryrun, warn, or deny), and dynamic JSON Schema parameters (POST .../constraints), or list/delete existing constraints (GET/DELETE .../constraints/{name}).`
	},
	{
		id: 'gatekeeper-exceptions',
		category: 'OPA Gatekeeper',
		title: 'Gatekeeper Exceptions & Pod Compliance',
		summary: 'Safe JSON-escaped Rego exception patching and per-pod violation drill-down.',
		body: `Gatekeeper exceptions are serialized via serde_json::to_string before injection into Rego v1 blocks, preventing Rego injection attacks. Only ADMIN and SUPER_ADMIN roles can create or delete Gatekeeper templates and constraints.`
	},
	{
		id: 'kubesec',
		category: 'Security Tools',
		title: 'Native Rust Kubesec Scoring',
		summary: 'In-process Pod/Deployment security scoring with zero external sidecar.',
		body: `POST /api/kubesec and POST /api/kubesec/{clusterId} score Kubernetes YAML/JSON manifests in-process via m9_shared::kubesec, checking privileged, hostNetwork, hostPID, docker.sock, CAP_SYS_ADMIN, runAsNonRoot, readOnlyRootFilesystem, seccompProfile, and resource limits.

The Cluster → Kubesec tab includes one-click Hardened vs Privileged sample manifests and full Critical, Recommendations (Advise), and Passed Controls breakdown tables.`
	},
	{
		id: 'kube-bench',
		category: 'Security Tools',
		title: 'CIS Benchmarks (kube-bench)',
		summary: 'Ingest and track CIS Kubernetes Benchmark v0.17+ reports for EKS, AKS, GKE, ACK, Master, and Node.',
		body: `POST /api/kube-bench/{clusterId} (authenticated with a KUBE_BENCH or SUPER_ADMIN API key) parses both legacy array and { Controls, Totals } v0.17+ JSON payloads, persists results in kube_bench, and updates Prometheus CIS gauges.`
	},
	{
		id: 'cluster-pentest',
		category: 'Security Tools',
		title: 'Cluster Pentest (trivy k8s + kube-hunter compat)',
		summary: 'Scheduled m9-trawler k8s-scan CronJob replacing archived kube-hunter.',
		body: `Deploy trivyK8s.enabled=true in Helm to run m9-trawler k8s-scan on a schedule (default "0 2 * * *"). POST /api/cluster-pentest/{clusterId} and legacy /api/kubehunter/hunter/{clusterId} normalize both trivy k8s and legacy kube-hunter JSON reports.`
	},
	{
		id: 'falco',
		category: 'Security Tools',
		title: 'Project Falco Runtime Security & Bulkhead',
		summary: 'Falcosidekick webhook ingestion, SHA-256 anomaly signatures, scoped ignore/silence rules, throttled SMTP alerts, and bulkhead isolation.',
		body: `Webhook Ingestion:
• Point Falcosidekick's webhook.address to:
  POST https://<m9-dash-or-bulkhead>/api/falco/{clusterId}/create?key=<FALCO_API_KEY>
• Events receive deterministic SHA-256 anomaly_signature and anomaly_signature_global hashes.

Scoped Rules & Throttled Email Alerts:
• Configure org-wide ignore (drop event), silence (store event, skip email), or email rules in Organization → Falco Rules, matched by rule name, optional image pattern, and cluster scope (falco_rules_cluster).
• Configure per-cluster notification settings in Cluster → Falco: enable toggle, throttle window (anomalyFrequencyDays), recipients (allAdmin or custom emailList), and 6 severity toggles (Emergency, Alert, Critical, Error, Warning, Notice). Alert deduplication is tracked in falco_email.
• Click "Inspect" on any event to view raw JSON plus Related Occurrences sharing the same anomaly signature, or export events as formula-safe CSV (/api/falco/download).`
	},
	{
		id: 'reports',
		category: 'Reporting & Audit',
		title: 'Vulnerability Reports, Multi-Cluster Drift Diffs, SARIF 2.1.0 & Security Audit Report',
		summary: 'Streaming CSV exports, worst images, historical trends, added/fixed remediation diffs, SARIF 2.1.0, and printable executive Security Audit Report.',
		body: `All reports are available under /api/reports/* and the Cluster Workspace → Reports tab, including:
• Vulnerability Export (+ CSV download)
• Running Vulnerabilities (+ CSV download)
• Historical Vulnerabilities Trend
• Worst Images Ranking
• Multi-Cluster Live Drift & Remediation Diff (GET /api/reports/vulnerability-difference) — compares earliest vs latest scans per image to list newly added vs remediated/fixed CVEs plus multi-cluster posture drift comparison.
• SARIF 2.1.0 Export (GET /api/reports/sarif?clusterId={id}) — ready for direct upload to GitHub Code Scanning and GitLab Security Dashboards.
• 5-Section Printable Security Audit Report (GET /api/reports/security-audit-report?clusterId={id} for @media print HTML, or &format=json for machine-readable JSON).`
	},
	{
		id: 'monitoring',
		category: 'Monitoring & Alerting',
		title: 'Prometheus Metrics & Live Component Health Probes',
		summary: 'All 24 v1 Prometheus gauges (30s TTL cache) plus real-time 6-component cluster setup health probes.',
		body: `GET /api/metrics/environment exposes all 24 exact v1 gauges (num_images_running, total_cves, num_critical_cves, kube_bench_passed_tests, kube_hunter_num_high_vulnerabilities, current_pod_compliance_percentage, etc.) backed by a 30-second in-memory TTL cache to prevent DB scraping storms.

GET /api/v1/metrics exposes Rust process metrics and PostgreSQL scan_jobs queue depth gauges.

GET /api/clusters/{clusterId}/health-probes (shown in Cluster → Info) runs real-time readiness checks across Kubernetes API connectivity, Admission Webhook Rustls TLS, Trawler worker queue & last scan, OPA Gatekeeper CRD discovery, Project Falco 24h events, and CIS kube-bench / trivy-k8s freshness — alongside one-click copyable Helm install commands.`
	},
	{
		id: 'sso-oauth2',
		category: 'Single Sign-On',
		title: 'OAuth2 / OIDC (Google, Entra ID, Generic)',
		summary: 'PKCE S256 login flow with allowedUserDomains enforcement and READ_ONLY auto-provisioning.',
		body: `Configure OAuth2 / OIDC providers in Organization → SSO / LDAP with Client ID, Client Secret, Authorization URI, Access Token URI, Scopes, and Allowed Domains.

Client secrets are encrypted at rest with XChaCha20-Poly1305 and redacted on read ("********"). Existing secrets are preserved automatically when editing non-secret fields.`
	},
	{
		id: 'sso-ldap',
		category: 'Single Sign-On',
		title: 'LDAP & Active Directory (14-Field Config)',
		summary: 'Pure-Rust ldap3 over rustls with strict group-overrides-default authority resolution.',
		body: `Configure all 14 LDAP / Active Directory fields in Organization → SSO / LDAP (LDAP URL, User Search Base, Username Attribute, Default User Authority, Admin Bind DN/Password, Group Search Base, ObjectClass, Member Attr, Auth Attr, and View-Only / Admin / SuperAdmin group mappings).

Matched LDAP group authorities strictly override defaultUserAuthority even when lower. If no group matches and defaultUserAuthority is NONE, login is rejected with 403 Forbidden.`
	},
	{
		id: 'dash-params',
		category: 'Reference',
		title: 'm9-dash Parameters, CLI & PostgreSQL 19 Indexes',
		summary: 'Environment variables, m9-dash cli subcommands, and zero-seqscan PostgreSQL 19 schema.',
		body: `CLI Subcommands (m9-dash cli <cmd>):
• bootstrap (wait + migrate + users:init + cluster:seed + registries:init)
• info, database:wait, database:migrate, users:init, cluster:seed, registries:init
• cluster:sync, populate:kubernetes-history, sync:exception-status, retention:prune, demo:seed

Key Environment Variables:
• SERVER_HOST, SERVER_PORT (3000), SERVER_BASE_URL
• TOKIO_WORKER_THREADS (default 2 in Helm; auto-clamped to cgroup CPU quota when unset), DATABASE_POOL_MAX (default 15, 10 on Falco bulkhead)
• TLS_PORT (8443), TLS_CERT_PATH, TLS_KEY_PATH (enables native Rustls HTTPS webhook listener)
• M9_SERVER_MODE (full | falco-only), M9_CRON_ENABLED, ADMISSION_CONTROLLER_DEFAULT_ACTION (deny | allow)
• DATABASE_URL or DATABASE_CONNECTION_{HOST,PORT,DATABASE,USERNAME,PASSWORD}
• M9_ENCRYPTION_KEY, M9SWEEPER_API_KEY, SMTP_{HOST,PORT,USERNAME,PASSWORD,FROM}, SENDGRID_API_KEY

Default Helm Pod Resources (empirically right-sized for PSS-restricted clusters):
• m9-dash: requests 50m / 32Mi → limits 500m / 256Mi (measured idle ~2–10Mi; burst headroom for Argon2id logins & large CycloneDX SBOMs)
• m9-dash-falco (bulkhead): requests 25m / 16Mi → limits 500m / 128Mi (measured idle ~1–6Mi)
• m9-trawler & trivy-k8s CronJob: requests 100m / 256Mi → limits 1000m / 1536Mi with GOMEMLIMIT=1200MiB, GOMAXPROCS=1, and 4Gi emptyDir.sizeLimit (Trivy's uncompressed BoltDB is ~1.9Gi on disk; point trawler.trivyServerUrl at a shared Trivy server to drop per-replica RAM to ~512Mi)
• Bundled PostgreSQL 19: requests 100m / 128Mi → limits 1000m / 512Mi, tuned with shared_buffers=64MB, work_mem=4MB, maintenance_work_mem=32MB, max_connections=50.

Database Migrations:
• 0001_initial_schema.sql (46 tables) + 0002_query_indexes.sql (15 hot-path indexes) + 0003_sbom_and_posture.sql (image_sboms, image_sbom_components, cluster_posture_findings + 4 indexes), validated via live PostgreSQL 19 EXPLAIN tests so all 28 core queries hit indexes.`
	},
	{
		id: 'trawler-params',
		category: 'Reference',
		title: 'm9-trawler Parameters & Cloud Registry Auth',
		summary: 'Zero-shell Trivy execution with GOMEMLIMIT/GOMAXPROCS controls, automatic layer-cache pruning, and pure-Rust AWS ECR SigV4, GCR, AZCR, and Basic auth.',
		body: `Modes:
• m9-trawler listen — Cluster worker claiming PostgreSQL SKIP LOCKED scan jobs over HTTP/HTTPS
• m9-trawler scan — Standalone CI/CD pipeline scanner
• m9-trawler k8s-scan — Scheduled cluster posture/pentest scanner via trivy k8s

Environment Variables (both Helm M9_* and legacy M9SWEEPER_* names supported):
• M9_DASH_URL / M9SWEEPER_URL
• M9_API_KEY / M9SWEEPER_API_KEY
• M9_TRIVY_CACHE_DIR / TRIVY_CACHE_DIR (default /tmp/trivy-cache)
• M9_TRIVY_DB_TTL_HOURS / TRIVY_DB_TTL_HOURS (default 6)
• M9_TRIVY_MAX_SCAN_CACHE_MB (default 512; automatically prunes fanal layer cache while preserving the DB)
• M9_TRIVY_SKIP_JAVA_DB (default false; true in values-ci.yaml; always skipped for CycloneDX SBOM enumeration)
• M9_PARALLEL_SCANNERS / TRAWLER_PARALLEL_SCANNERS (default 1; scale replicas or raise limits.memory/GOMEMLIMIT before increasing)
• TOKIO_WORKER_THREADS (default 2), GOMEMLIMIT (Helm default 1200MiB), GOMAXPROCS (Helm default 1)
• M9_TRIVY_SERVER_URL / TRIVY_SERVER_URL (optional remote Trivy server)`
	},
	{
		id: 'api-docs',
		category: 'Reference',
		title: 'OpenAPI 3.1 Reference (/doc/ & /api/openapi.json)',
		summary: 'Embedded OpenAPI 3.1 schema served directly from m9-dash.',
		body: `Inspect the live machine-readable OpenAPI 3.1 specification at /api/openapi.json or open /doc/ directly from your running m9-dash instance.`
	},
	{
		id: 'ai-copilot',
		category: 'AI & Automation',
		title: 'In-Browser AI Security Copilot (HITL)',
		summary: 'Right-docked 100% in-browser AI analyst & Human-in-the-Loop remediation planner supporting WebLLM (Qwen3.5 4B/9B), OpenRouter Free, Ollama, Gemini, Anthropic, and OpenAI.',
		body: `Click "AI Copilot" in the top bar (or press Ctrl+Shift+I) to pop out the resizable right-docked AI Security Copilot.

100% In-Browser & Zero Backend Proxy:
• WebLLM (WebGPU): Runs Qwen3.5 4B or Qwen3.5 9B locally on your GPU via lazy ESM loading (zero bytes downloaded until selected).
• OpenRouter: Defaults to openrouter/free (auto free-tier router) with live :free model discovery.
• Ollama: Connects directly to http://localhost:11434/v1/chat/completions with /api/tags local model detection (set OLLAMA_ORIGINS="*" for cross-origin browser access).
• Google Gemini, Anthropic Claude, and OpenAI: Direct browser SSE streaming.
• All provider settings and API keys are persisted in browser localStorage and never sent to m9-dash.

Human-in-the-Loop (HITL) Safety Model:
• Tier 1 Read-Only Tools (health probes, worst images, CVEs, CycloneDX SBOM search via search_sbom_package, RBAC & PSA posture audit via get_posture_audit, Falco events, Gatekeeper status, drift diffs, Kubesec scoring) run automatically during analysis with a collapsible tool trace.
• Tier 2 Mutating Actions (image scans, admission webhook toggle, Gatekeeper constraints, Falco rules, policies, exceptions) NEVER auto-execute — the copilot builds a schema-validated Action Plan card with risk level, per-step checkboxes, JSON payload preview, and RBAC pre-flight checks. Only checked, authorized steps execute when you click "Approve & Execute", recorded under your identity in audit_logs.`
	},
	{
		id: 'testing-matrix',
		category: 'Contributing',
		title: 'Local WSL2 & Kubernetes 1.31–1.38 (8-Version) Test Matrix',
		summary: 'Automated Rust unit, PostgreSQL 19 EXPLAIN index, Playwright E2E, Helm kubeconform (1.31–1.38), and live k3d full-cluster verification.',
		body: `1. Standalone Live Stack (Docker Compose Postgres 19 + Mailpit + OpenLDAP + Chromium):
   bash rewrite/scripts/run-live-e2e.sh
   Runs the 28-query PostgreSQL 19 EXPLAIN index verification test + 21 Playwright E2E tests (including CycloneDX SBOM search/export, RBAC/PSA posture audit, and AI Copilot HITL).

2. 8-Version Kubernetes Schema & Helm Matrix (K8s 1.31–1.38):
   TIERS=unit VERSIONS=1.31,1.32,1.33,1.34,1.35,1.36,1.37,1.38 bash rewrite/tests/k8s-matrix/run-matrix.sh
   Runs helm lint --strict and kubeconform -strict across all 8 latest Kubernetes releases (1.31.0 through 1.38.0).

3. Live Multi-Version Kubernetes Cluster Matrix (k3d / rancher/k3s 1.31–1.38) & GitHub Free-Tier CI:
   VERSIONS=1.31,1.32,1.33,1.34,1.35,1.36,1.37,1.38 bash rewrite/scripts/run-k3s-e2e-matrix.sh
   The GitHub Actions workflow (.github/workflows/rewrite-ci.yaml) runs 100% on standard free-tier ubuntu-latest runners (2 vCPU / 7 GiB RAM / 14 GiB disk) by isolating unit/lint, PostgreSQL/UI E2E, musl FROM scratch image packaging (~90 MB artifact), and per-K8s-version k3d E2E jobs (stripped k3s without traefik/servicelb/metrics-server/local-storage, charts/m9sweeper/values-ci.yaml, single-replica Gatekeeper with 256Mi limits, and single-worker Chromium with --disable-dev-shm-usage — peaking at ~1.5–2.2 GiB RAM per job).
   For each Kubernetes version, creates a fresh PSS-restricted cluster, deploys the Helm chart, and verifies:
   • Live in-cluster cluster:sync with live RBAC (cluster-admin / wildcard *) & PSA restricted posture audit findings
   • Real kube-apiserver ValidatingWebhookConfiguration over native Rustls HTTPS blocking kubectl run
   • Real in-cluster m9-trawler Trivy CVE + CycloneDX SBOM scan of alpine:3.21 and live /api/sbom/search verification
   • Real Falco Bulkhead isolation (404 on /api/clusters) & ?key= event ingestion
   • Real OPA Gatekeeper Helm install, CRD discovery, Rego v1 ConstraintTemplate deploy, and Constraint CRUD
   • Full Playwright Chromium E2E suite (--workers=1) against the live in-cluster service`
	}
];
