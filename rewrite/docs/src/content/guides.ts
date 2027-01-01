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
		summary: 'Zero-bloat Kubernetes security platform in Rust + Pure Svelte 5 + DaisyUI v5 for K8s 1.34–1.38.',
		body: 'm9sweeper v2 unifies Trivy image scanning, Validating Admission Webhooks (v1), OPA Gatekeeper v3.24+ (Rego v1), native pure-Rust Kubesec scoring, Falco v0.45+ runtime IDS, kube-bench CIS benchmarks, and trivy-k8s Cluster Pentesting into a single low-memory Rust control plane (`m9-dash`) and tri-mode scanner (`m9-trawler`).'
	},
	{
		id: 'easy-install',
		category: 'Getting Started',
		title: 'Easy Install (Helm 3)',
		summary: 'Install m9sweeper v2 on Kubernetes 1.34–1.38 in one Helm command.',
		body: 'helm upgrade --install m9sweeper ./charts/m9sweeper -n m9sweeper-system --create-namespace --set global.encryptionKey=$(openssl rand -hex 32)'
	},
	{
		id: 'advanced-install',
		category: 'Getting Started',
		title: 'Advanced Install (TLS, Ingress, Gateway API, Istio, Bulkhead)',
		summary: 'Production Helm configuration: zero-config lookup TLS vs cert-manager, Gateway API HTTPRoute, Falco bulkhead, SMTP/SendGrid.',
		body: 'Configure `dash.validatingWebhook.certManager.enabled=true` for cert-manager or leave `false` for zero-config Helm `genSignedCert` + `lookup`. Enable `dash.gatewayApi.enabled=true` for Kubernetes Gateway API v1 `HTTPRoute`, or `dash.falco.bulkhead=true` to isolate Falco ingestion (`M9_SERVER_MODE=falco-only`).'
	},
	{
		id: 'image-scanning',
		category: 'Image Scanning',
		title: 'Automated Trivy Image Scanning',
		summary: 'PostgreSQL SKIP LOCKED job queue + persistent Trivy DB TTL cache.',
		body: 'm9-dash enqueues image scan jobs into PostgreSQL `scan_jobs` (eliminating RabbitMQ). `m9-trawler listen` claims jobs atomically with `FOR UPDATE SKIP LOCKED`, sends 30s heartbeats, and skips redundant Trivy DB downloads within `M9_TRIVY_DB_TTL_HOURS`.'
	},
	{
		id: 'cicd-pipelines',
		category: 'Image Scanning',
		title: 'Scanning in CI/CD Pipelines',
		summary: 'Gate GitHub Actions, GitLab CI, and Jenkins builds with m9-trawler scan.',
		body: 'Run `m9-trawler scan --url https://m9.example.com --api-key $M9_API_KEY --cluster-name prod --image-url ghcr.io/org/app:sha`. Exit codes: `0` (compliant), `2` (non-compliant — fail build), `1` (runtime error).'
	},
	{
		id: 'policies',
		category: 'Image Scanning',
		title: 'Policies & 10-Threshold Scanners',
		summary: 'Configure fixable/unfixable severity thresholds, grace periods, and Automatic Temporary Exceptions.',
		body: 'Policies evaluate Trivy findings with strict `count <= limit` boundary semantics. Enabling `tempExceptionEnabled` automatically creates time-bounded temporary exceptions for newly discovered CVEs on running workloads and alerts admins.'
	},
	{
		id: 'webhook-enforcement',
		category: 'Image Scanning',
		title: 'Validating Admission Webhook (v1)',
		summary: 'Inspect containers, initContainers, and ephemeralContainers at Pod admission time.',
		body: 'POST `/api/clusters/{clusterId}/validation` evaluates `AdmissionReview` `v1` in under 50ms p99 without blocking on Trivy. Unscanned images are queued at priority 10 and blocked (or allowed when `ADMISSION_CONTROLLER_DEFAULT_ACTION=allow`).'
	},
	{
		id: 'exceptions',
		category: 'Image Scanning',
		title: 'Policy, Override & Gatekeeper Exceptions',
		summary: '5-tier precedence including Override severity downgrade (`altSeverity`) and READ_ONLY request review.',
		body: 'Exceptions support `policy`, `override` (re-classifies CVE severity via `altSeverity` before threshold bucketing), and `gatekeeper` types. `READ_ONLY` users can submit exception requests which are strictly forced to `status=review` server-side.'
	},
	{
		id: 'gatekeeper-start',
		category: 'OPA Gatekeeper',
		title: 'Gatekeeper v3.24+ (Rego v1)',
		summary: 'Native `templates.gatekeeper.sh/v1` discovery and embedded Rego v1 blueprints.',
		body: 'm9sweeper v2 ships embedded Gatekeeper v1 blueprints (`k8srequiredlabels`, `k8sallowedrepos`, `k8sdisallowedtags`, `k8scontainerlimits`, `k8spspprivilegedcontainer`) compiled into `m9-dash` and renders constraint schemas with a zero-dependency `JsonSchemaForm`.'
	},
	{
		id: 'gatekeeper-exceptions',
		category: 'OPA Gatekeeper',
		title: 'Gatekeeper Exceptions & Pod Compliance',
		summary: 'Safe JSON-escaped Rego exception patching and per-pod violation drill-down.',
		body: 'Gatekeeper exceptions are serialized via `serde_json::to_string` before injection into Rego v1 blocks, preventing Rego injection attacks.'
	},
	{
		id: 'kubesec',
		category: 'Security Tools',
		title: 'Native Rust Kubesec Scoring',
		summary: 'In-process Pod/Deployment security scoring with zero external sidecar.',
		body: 'POST `/api/kubesec` and `/api/kubesec/{clusterId}` score Kubernetes YAML/JSON manifests in-process via `m9_shared::kubesec`, checking `privileged`, `hostNetwork`, `hostPID`, `docker.sock`, `CAP_SYS_ADMIN`, `runAsNonRoot`, `readOnlyRootFilesystem`, `seccompProfile`, and resource limits.'
	},
	{
		id: 'kube-bench',
		category: 'Security Tools',
		title: 'CIS Benchmarks (kube-bench)',
		summary: 'Ingest and track CIS Kubernetes Benchmark v0.17+ reports for EKS, AKS, GKE, ACK, Master, and Node.',
		body: 'POST `/api/kube-bench/{clusterId}` parses both legacy array and `{ Controls, Totals }` v0.17+ JSON payloads and updates Prometheus CIS gauges.'
	},
	{
		id: 'cluster-pentest',
		category: 'Security Tools',
		title: 'Cluster Pentest (trivy k8s + kube-hunter compat)',
		summary: 'Scheduled `m9-trawler k8s-scan` CronJob replacing archived kube-hunter.',
		body: 'Deploy `trivyK8s.enabled=true` in Helm to run `m9-trawler k8s-scan` on a schedule. `POST /api/cluster-pentest/{clusterId}` and legacy `/api/kubehunter/hunter/{clusterId}` normalize both `trivy k8s` and legacy `kube-hunter` JSON.'
	},
	{
		id: 'falco',
		category: 'Security Tools',
		title: 'Falco v0.45+ Runtime Security',
		summary: 'SHA-256 anomaly signatures, ignore/silence rules, CSV exports for READ_ONLY, and bulkhead isolation.',
		body: 'Ingest Falcosidekick webhooks at `POST /api/falco/{clusterId}/create`. Configure org-wide `ignore`/`silence`/`email` rules and per-cluster alert throttling.'
	},
	{
		id: 'reports',
		category: 'Reporting & Audit',
		title: '8 Vulnerability Reports & Security Audit Report',
		summary: 'Streaming CSV exports, worst images, date diffs, and printable executive Security Audit Report.',
		body: 'All 8 reports are available under `/api/reports/*` and the Cluster Workspace Reports tab, including `@media print` HTML Security Audit Reports accessible to `READ_ONLY`, `ADMIN`, and `SUPER_ADMIN`.'
	},
	{
		id: 'monitoring',
		category: 'Monitoring & Alerting',
		title: 'Prometheus Metrics (All 24 v1 Gauges)',
		summary: 'Drop-in compatibility with existing Grafana dashboards and Prometheus alerts.',
		body: '`GET /api/metrics/environment` exposes all 24 exact v1 gauges (`num_images_running`, `total_cves`, `num_critical_cves`, `kube_bench_passed_tests`, `kube_hunter_num_high_vulnerabilities`, `current_pod_compliance_percentage`, etc.) plus `/api/v1/metrics` for Rust HTTP & queue depth metrics.'
	},
	{
		id: 'sso-oauth2',
		category: 'Single Sign-On',
		title: 'OAuth2 / OIDC (Google, Entra ID, Generic)',
		summary: 'PKCE S256 login flow with `allowedUserDomains` enforcement and `READ_ONLY` auto-provisioning.',
		body: 'Configure providers in Organization → SSO / LDAP. Client secrets are encrypted at rest with XChaCha20-Poly1305 and redacted on read (`"********"`).'
	},
	{
		id: 'sso-ldap',
		category: 'Single Sign-On',
		title: 'LDAP & Active Directory (14-Field Config)',
		summary: 'Pure-Rust `ldap3` over `rustls` with strict group-overrides-default authority resolution.',
		body: 'Matched LDAP group authorities override `defaultUserAuthority` even when lower. If no group matches and `defaultUserAuthority` is `NONE`, login is rejected with `403 Forbidden`.'
	},
	{
		id: 'dash-params',
		category: 'Reference',
		title: 'm9-dash Parameters & CLI Reference',
		summary: 'Environment variables and `m9-dash cli` subcommands.',
		body: 'Subcommands: `info`, `database:wait`, `database:migrate`, `users:init`, `cluster:seed`, `registries:init`, `cluster:sync`, `populate:kubernetes-history`, `sync:exception-status`, `retention:prune`, `demo:seed`.'
	},
	{
		id: 'trawler-params',
		category: 'Reference',
		title: 'm9-trawler Parameters & Cloud Registry Auth',
		summary: 'Zero-shell Trivy execution with pure-Rust AWS ECR SigV4, GCR, AZCR, and Basic auth.',
		body: 'Modes: `m9-trawler listen` (worker), `m9-trawler scan` (CI/CD), `m9-trawler k8s-scan` (cluster posture). Supports `M9_TRIVY_SERVER_URL`, `M9_TRIVY_DB_TTL_HOURS`, and `M9_PARALLEL_SCANNERS`.'
	},
	{
		id: 'api-docs',
		category: 'Reference',
		title: 'OpenAPI 3.1 Reference (`/doc/` & `/api/openapi.json`)',
		summary: 'Embedded OpenAPI 3.1 schema served directly from m9-dash.',
		body: 'Inspect the live machine-readable OpenAPI 3.1 specification at `/api/openapi.json` or open `/doc/`.'
	},
	{
		id: 'testing-matrix',
		category: 'Contributing',
		title: 'Local WSL2 & Kubernetes 1.34–1.38 Test Matrix',
		summary: 'Automated unit, SQLx Postgres 19, Playwright E2E, Helm kubeconform, and 5-version K8s matrix.',
		body: 'Run `bash rewrite/scripts/bootstrap-wsl.sh` inside Ubuntu 24.04 WSL2, then `bash rewrite/tests/k8s-matrix/run-matrix.sh` to validate every Kubernetes release from `1.34` through `1.38`.'
	}
];
