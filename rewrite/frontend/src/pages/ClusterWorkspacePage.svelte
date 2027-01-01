<script lang="ts">
	import { api } from '../lib/api/client';
	import { router } from '../lib/router.svelte';
	import { toast } from '../lib/stores/toast.svelte';
	import { copilot } from '../lib/stores/copilot.svelte';
	import RoleGate from '../lib/components/RoleGate.svelte';
	import SeverityBadge from '../lib/components/SeverityBadge.svelte';
	import SvgChart from '../lib/components/SvgChart.svelte';
	import YamlEditor from '../lib/components/YamlEditor.svelte';
	import JsonSchemaForm from '../lib/components/JsonSchemaForm.svelte';
	import Modal from '../lib/components/Modal.svelte';
	import Icon, { type IconName } from '../lib/components/Icon.svelte';
	import ClusterReportsTab from './ClusterReportsTab.svelte';
	import { formatDate } from '../lib/utils/format';

	interface Props {
		clusterId: number;
		section: string;
	}

	interface KubesecRule {
		id: string;
		selector: string;
		reason: string;
		points: number;
	}

	interface KubesecResult {
		object: string;
		valid: boolean;
		score: number;
		scoring: {
			critical?: KubesecRule[];
			advise?: KubesecRule[];
			passed?: KubesecRule[];
		};
	}

	let { clusterId, section }: Props = $props();

	const TABS: Array<{ id: string; label: string; icon: IconName }> = [
		{ id: 'summary', label: 'Summary', icon: 'dashboard' },
		{ id: 'info', label: 'Info', icon: 'info' },
		{ id: 'images', label: 'Images', icon: 'images' },
		{ id: 'kubernetes-namespaces', label: 'Namespaces & Pods', icon: 'pods' },
		{ id: 'gatekeeper', label: 'Gatekeeper', icon: 'gatekeeper' },
		{ id: 'kubesec', label: 'Kubesec', icon: 'kubesec' },
		{ id: 'falco', label: 'Falco', icon: 'falco' },
		{ id: 'kubebench', label: 'kube-bench', icon: 'bench' },
		{ id: 'kubehunter', label: 'Cluster Pentest', icon: 'pentest' },
		{ id: 'reports', label: 'Reports', icon: 'reports' }
	];

	const HARDENED_YAML = `apiVersion: v1
kind: Pod
metadata:
  name: hardened-app
  namespace: production
spec:
  automountServiceAccountToken: false
  securityContext:
    runAsNonRoot: true
    runAsUser: 10500
    seccompProfile:
      type: RuntimeDefault
  containers:
    - name: app
      image: ghcr.io/m9sweeper/dash:2.0.0
      securityContext:
        readOnlyRootFilesystem: true
        allowPrivilegeEscalation: false
        capabilities:
          drop: ["ALL"]
      resources:
        requests: { cpu: "50m", memory: "48Mi" }
        limits: { cpu: "500m", memory: "192Mi" }
`;

	const PRIVILEGED_YAML = `apiVersion: v1
kind: Pod
metadata:
  name: insecure-debug-pod
spec:
  hostNetwork: true
  hostPID: true
  containers:
    - name: debug
      image: docker.io/library/ubuntu:latest
      securityContext:
        privileged: true
        allowPrivilegeEscalation: true
`;

	let cluster = $state<Record<string, unknown> | null>(null);
	let images = $state<Array<Record<string, unknown>>>([]);
	let namespaces = $state<Array<Record<string, unknown>>>([]);
	let pods = $state<Array<Record<string, unknown>>>([]);
	let podsSummary = $state<{ compliant: number; nonCompliant: number; total: number; compliancePercentage: number }>({
		compliant: 0,
		nonCompliant: 0,
		total: 0,
		compliancePercentage: 100
	});
	let events = $state<Array<Record<string, unknown>>>([]);
	let blueprints = $state<Array<{ name: string; yaml: string }>>([]);
	let gkStatus = $state<{ installed: boolean; apiVersion: string | null; templates: Array<{ name: string; kind: string }> }>({
		installed: false,
		apiVersion: null,
		templates: []
	});
	let gkConstraintName = $state('');
	let gkEnforcementAction = $state<'dryrun' | 'warn' | 'deny'>('dryrun');
	let falcoEvents = $state<Array<Record<string, unknown>>>([]);
	let falcoSettings = $state<Record<string, unknown> | null>(null);
	let relatedFalcoEvents = $state<Array<Record<string, unknown>>>([]);
	let selectedImageIssues = $state<Array<Record<string, unknown>>>([]);
	let selectedScanResultId = $state<number | null>(null);
	const FALCO_SEVERITIES = ['Emergency', 'Alert', 'Critical', 'Error', 'Warning', 'Notice'];
	let kubeBenchReports = $state<Array<Record<string, unknown>>>([]);
	let benchOptions = $state<string[]>([]);
	let selectedBenchTarget = $state('eks');
	let pentestReports = $state<Array<Record<string, unknown>>>([]);
	let pentestManifest = $state<Record<string, string> | null>(null);
	let healthProbes = $state<Record<string, any> | null>(null);
	let probesLoading = $state(false);
	let postureAudit = $state<{
		summary: {
			total: number;
			rbacCount: number;
			psaCount: number;
			criticalCount: number;
			highCount: number;
			mediumCount: number;
			lowCount: number;
		};
		findings: Array<Record<string, unknown>>;
	} | null>(null);

	// SBOM Package Search ("Where is package X running?")
	let sbomPackageQuery = $state('');
	let sbomLtVersion = $state('');
	let sbomRunningOnly = $state(false);
	let sbomSearching = $state(false);
	let sbomResults = $state<{
		totalMatches: number;
		matches: Array<Record<string, unknown>>;
	} | null>(null);

	// Filters & Modals
	let imageSearch = $state('');
	let runningOnly = $state(false);
	let newImageRef = $state('');
	let selectedImageDetail = $state<Record<string, unknown> | null>(null);
	let selectedPodDetail = $state<Record<string, unknown> | null>(null);
	let selectedFalcoEvent = $state<Record<string, unknown> | null>(null);
	let falcoPriorityFilter = $state('');

	// Kubesec state
	let kubesecYaml = $state(HARDENED_YAML);
	let kubesecResults = $state<KubesecResult[]>([]);

	// Gatekeeper dynamic schema
	let gkTemplate = $state('k8srequiredlabels');
	let gkParams = $state<Record<string, unknown>>({ labels: ['app.kubernetes.io/name'] });

	let filteredImages = $derived(
		images.filter((img) => {
			if (runningOnly && !img.runningInCluster) return false;
			if (imageSearch.trim()) {
				const ref = `${img.url}/${img.name}:${img.tag}`.toLowerCase();
				if (!ref.includes(imageSearch.trim().toLowerCase())) return false;
			}
			return true;
		})
	);

	let filteredFalco = $derived(
		falcoEvents.filter((ev) => {
			if (falcoPriorityFilter && String(ev.priority ?? '').toLowerCase() !== falcoPriorityFilter.toLowerCase()) {
				return false;
			}
			return true;
		})
	);

	let severityTotals = $derived.by(() => {
		let crit = 0,
			high = 0,
			med = 0,
			low = 0;
		for (const img of images) {
			crit += Number(img.criticalIssues ?? 0);
			high += Number(img.majorIssues ?? 0);
			med += Number(img.mediumIssues ?? 0);
			low += Number(img.lowIssues ?? 0);
		}
		return [
			{ label: 'Critical', value: crit, color: '#ef4444' },
			{ label: 'High', value: high, color: '#f59e0b' },
			{ label: 'Medium', value: med, color: '#3b82f6' },
			{ label: 'Low', value: low, color: '#64748b' }
		];
	});

	async function loadTab(cid: number, sec: string) {
		try {
			cluster = await api.get<Record<string, unknown>>(`/api/clusters/${cid}`);
			if (sec === 'summary' || sec === 'images') {
				images = await api.get<Array<Record<string, unknown>>>(`/api/clusters/${cid}/images`);
			}
			if (sec === 'summary') {
				const [ev, ps, pa] = await Promise.all([
					api.get<Array<Record<string, unknown>>>(`/api/clusters/${cid}/events`),
					api.get<{ compliant: number; nonCompliant: number; total: number; compliancePercentage: number }>(
						`/api/k8s-pods/summary?clusterId=${cid}`
					),
					api
						.get<{
							summary: {
								total: number;
								rbacCount: number;
								psaCount: number;
								criticalCount: number;
								highCount: number;
								mediumCount: number;
								lowCount: number;
							};
							findings: Array<Record<string, unknown>>;
						}>(`/api/clusters/${cid}/posture-audit`)
						.catch(() => null)
				]);
				events = ev;
				podsSummary = ps;
				postureAudit = pa;
			} else if (sec === 'info') {
				probesLoading = true;
				healthProbes = await api
					.get<Record<string, any>>(`/api/clusters/${cid}/health-probes`)
					.catch(() => null);
				probesLoading = false;
			} else if (sec === 'kubernetes-namespaces') {
				const [ns, p] = await Promise.all([
					api.get<Array<Record<string, unknown>>>(`/api/namespaces?clusterId=${cid}`),
					api.get<Array<Record<string, unknown>>>(`/api/k8s-pods?clusterId=${cid}`)
				]);
				namespaces = ns;
				pods = p;
			} else if (sec === 'gatekeeper') {
				const [bps, st] = await Promise.all([
					api.get<Array<{ name: string; yaml: string }>>(
						`/api/clusters/${cid}/gatekeeper/constraint-template-blueprints`
					),
					api
						.get<{ installed: boolean; apiVersion: string | null; templates: Array<{ name: string; kind: string }> }>(
							`/api/clusters/${cid}/gatekeeper`
						)
						.catch(() => ({ installed: false, apiVersion: null, templates: [] }))
				]);
				blueprints = bps;
				gkStatus = st;
			} else if (sec === 'falco') {
				falcoEvents = await api.get<Array<Record<string, unknown>>>(`/api/falco?clusterId=${cid}`);
				api.get<Record<string, unknown>>(`/api/falco/${cid}/findsetting`)
					.then((s) => (falcoSettings = s))
					.catch(() => {});
			} else if (sec === 'kubebench') {
				const [rep, opts] = await Promise.all([
					api.get<Array<Record<string, unknown>>>(`/api/kube-bench/cluster/${cid}`),
					api.get<string[]>('/api/kube-bench/config/get-options')
				]);
				kubeBenchReports = rep;
				benchOptions = opts;
			} else if (sec === 'kubehunter') {
				const [rep, man] = await Promise.all([
					api.get<Array<Record<string, unknown>>>(`/api/cluster-pentest/${cid}`),
					api.get<Record<string, string>>('/api/cluster-pentest/config/manifest')
				]);
				pentestReports = rep;
				pentestManifest = man;
			}
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Failed to load cluster view');
		}
	}

	$effect(() => {
		void loadTab(clusterId, section);
	});

	$effect(() => {
		const onRefresh = () => void loadTab(clusterId, section);
		window.addEventListener('m9:refresh', onRefresh);
		return () => window.removeEventListener('m9:refresh', onRefresh);
	});

	async function refreshHealthProbes() {
		probesLoading = true;
		try {
			healthProbes = await api.get<Record<string, any>>(`/api/clusters/${clusterId}/health-probes`);
			toast.push('success', 'Live component health probes refreshed');
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Health probe check failed');
		} finally {
			probesLoading = false;
		}
	}

	function copySnippet(label: string, text: string) {
		navigator.clipboard?.writeText(text);
		toast.push('success', `Copied ${label} command`);
	}

	async function toggleWebhook(enabled: boolean) {
		await api.put(`/api/clusters/${clusterId}/activate-webhook`, { value: enabled });
		toast.push('success', `Validating webhook ${enabled ? 'enabled' : 'disabled'}`);
		await loadTab(clusterId, section);
	}

	async function toggleImageScanning(enabled: boolean) {
		await api.put(`/api/clusters/${clusterId}/activate-image-scanning-enforcement`, { value: enabled });
		toast.push('success', `Image scanning enforcement ${enabled ? 'enabled' : 'disabled'}`);
		await loadTab(clusterId, section);
	}

	async function addImage(e: Event) {
		e.preventDefault();
		const [repoPart, tag = 'latest'] = newImageRef.trim().split(':');
		const segments = repoPart.split('/');
		const url = segments.length > 2 ? segments[0] : 'docker.io';
		const name = segments.length > 2 ? segments.slice(1).join('/') : repoPart;
		await api.post(`/api/clusters/${clusterId}/images`, { url, name, tag });
		newImageRef = '';
		toast.push('success', 'Image queued for Trivy scan');
		await loadTab(clusterId, 'images');
	}

	async function rescanImage(imageId: number) {
		await api.post(`/api/clusters/${clusterId}/images/${imageId}/rescan`);
		toast.push('success', 'Rescan queued');
		await loadTab(clusterId, 'images');
	}

	async function scanAllImages() {
		try {
			const res = await api.post<{ queued: number }>(`/api/clusters/${clusterId}/images/scan-all`);
			toast.push('success', `Queued ${res.queued} image(s) for Trivy scan`);
			await loadTab(clusterId, 'images');
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Bulk scan failed');
		}
	}

	async function runSbomSearch(e?: Event) {
		e?.preventDefault();
		const pkg = sbomPackageQuery.trim();
		if (!pkg) {
			toast.push('error', 'Enter a package name (e.g. openssl)');
			return;
		}
		sbomSearching = true;
		try {
			const params = new URLSearchParams({ package: pkg });
			if (sbomLtVersion.trim()) params.set('ltVersion', sbomLtVersion.trim());
			if (sbomRunningOnly) params.set('runningOnly', 'true');
			sbomResults = await api.get<{
				totalMatches: number;
				matches: Array<Record<string, unknown>>;
			}>(`/api/sbom/search?${params.toString()}`);
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'SBOM package search failed');
		} finally {
			sbomSearching = false;
		}
	}

	async function openImageDetail(imageId: number) {
		selectedImageIssues = [];
		selectedScanResultId = null;
		const detail = await api.get<Record<string, unknown>>(`/api/clusters/${clusterId}/images/${imageId}`);
		selectedImageDetail = detail;
		const results = (detail.scanResults as Array<Record<string, unknown>> | undefined) ?? [];
		if (results.length > 0 && results[0].id) {
			selectedScanResultId = Number(results[0].id);
			selectedImageIssues = await api
				.get<Array<Record<string, unknown>>>(`/api/images/scan/issues/${selectedScanResultId}`)
				.catch(() => []);
		}
	}

	async function openFalcoDetail(ev: Record<string, unknown>) {
		selectedFalcoEvent = ev;
		relatedFalcoEvents = [];
		const sig = String(ev.anomalySignature ?? '');
		if (sig) {
			relatedFalcoEvents = await api
				.get<Array<Record<string, unknown>>>(`/api/falco?clusterId=${clusterId}&signature=${encodeURIComponent(sig)}`)
				.catch(() => []);
		}
	}

	async function deployTemplateBlueprint(bp: { name: string; yaml: string }) {
		try {
			await api.post(`/api/clusters/${clusterId}/gatekeeper/constraint-templates`, { yaml: bp.yaml });
			toast.push('success', `Deployed ConstraintTemplate ${bp.name}`);
			await loadTab(clusterId, 'gatekeeper');
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Template deploy failed');
		}
	}

	async function deleteGatekeeperTemplate(name: string) {
		try {
			await api.del(`/api/clusters/${clusterId}/gatekeeper/constraint-templates/${encodeURIComponent(name)}`);
			toast.push('success', `Deleted ConstraintTemplate ${name}`);
			await loadTab(clusterId, 'gatekeeper');
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Template delete failed');
		}
	}

	function toggleFalcoSeverity(sev: string) {
		if (!falcoSettings) return;
		const cur = Array.isArray(falcoSettings.severityLevel) ? [...(falcoSettings.severityLevel as string[])] : [];
		const idx = cur.indexOf(sev);
		if (idx >= 0) cur.splice(idx, 1);
		else cur.push(sev);
		falcoSettings = { ...falcoSettings, severityLevel: cur };
	}

	async function openPodDetail(podName: string, ns: string) {
		selectedPodDetail = await api.get<Record<string, unknown>>(
			`/api/k8s-pods/${encodeURIComponent(podName)}?clusterId=${clusterId}&namespace=${encodeURIComponent(ns)}`
		);
	}

	async function runKubesec() {
		try {
			kubesecResults = await api.post<KubesecResult[]>('/api/kubesec', {
				manifest: kubesecYaml,
				fileName: 'manifest.yaml'
			});
			toast.push('success', `Scored ${kubesecResults.length} Kubernetes resource(s)`);
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Kubesec scan failed');
		}
	}

	async function deployConstraint() {
		try {
			await api.post(
				`/api/clusters/${clusterId}/gatekeeper/constraint-templates/${gkTemplate}/constraints`,
				{
					name: gkConstraintName.trim() || undefined,
					enforcementAction: gkEnforcementAction,
					parameters: gkParams
				}
			);
			toast.push('success', `Constraint submitted for ${gkTemplate}`);
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Constraint deploy failed');
		}
	}

	async function saveFalcoSettings() {
		if (!falcoSettings) return;
		await api.post(`/api/falco/${clusterId}/settings`, falcoSettings);
		toast.push('success', 'Cluster Falco notification settings saved');
	}
</script>

<div class="space-y-5">
	<!-- Cluster Header Strip -->
	<div class="bg-base-100 border border-base-300/80 rounded-2xl shadow-xs p-4 flex flex-wrap items-center justify-between gap-3">
		<div class="flex items-center gap-3">
			<div class="w-10 h-10 rounded-xl bg-primary/10 text-primary flex items-center justify-center">
				<Icon name="cluster" class="w-5 h-5" />
			</div>
			<div>
				<div class="flex items-center gap-2">
					<h1 class="text-xl font-extrabold tracking-tight" data-testid="cluster-title">
						{cluster?.name ?? `Cluster #${clusterId}`}
					</h1>
					<span
						class="badge badge-sm font-semibold {cluster?.isEnforcementEnabled
							? 'badge-success badge-soft'
							: 'badge-ghost'}"
					>
						{cluster?.isEnforcementEnabled ? 'Webhook Enforcing' : 'Monitor Mode'}
					</span>
				</div>
				<p class="text-xs opacity-60">Cluster #{clusterId} · Kubernetes 1.31–1.38 Workspace</p>
			</div>
		</div>
		<button type="button" class="btn btn-ghost btn-xs" onclick={() => router.navigate('/private/dashboard')}>
			← All Clusters
		</button>
	</div>

	<!-- Sub-navigation Tabs -->
	<div role="tablist" class="tabs tabs-bordered flex-nowrap overflow-x-auto bg-base-100 rounded-box px-2 pt-1 border border-base-300/80">
		{#each TABS as tab}
			<button
				type="button"
				role="tab"
				class="tab gap-1.5 text-xs whitespace-nowrap px-2.5 {section === tab.id ? 'tab-active font-semibold text-primary' : 'opacity-75 hover:opacity-100'}"
				data-testid={`cluster-tab-${tab.id}`}
				onclick={() => router.navigate(`/private/clusters/${clusterId}/${tab.id}`)}
			>
				<Icon name={tab.icon} class="w-3.5 h-3.5 shrink-0" />
				{tab.label}
			</button>
		{/each}
	</div>

	<!-- TAB: SUMMARY -->
	{#if section === 'summary'}
		<div class="grid grid-cols-2 lg:grid-cols-4 gap-4">
			<div class="m9-card p-4">
				<div class="text-xs font-semibold uppercase opacity-60">Tracked Images</div>
				<div class="text-3xl font-extrabold text-primary tabular-nums mt-1">{images.length}</div>
			</div>
			<div class="m9-card p-4">
				<div class="text-xs font-semibold uppercase opacity-60">Critical CVEs</div>
				<div class="text-3xl font-extrabold text-error tabular-nums mt-1">{severityTotals[0].value}</div>
			</div>
			<div class="m9-card p-4">
				<div class="text-xs font-semibold uppercase opacity-60">Pod Compliance</div>
				<div class="text-3xl font-extrabold text-success tabular-nums mt-1">{podsSummary.compliancePercentage}%</div>
				<div class="text-xs opacity-60">{podsSummary.compliant}/{podsSummary.total} pods compliant</div>
			</div>
			<div class="m9-card p-4">
				<div class="text-xs font-semibold uppercase opacity-60">Cluster Events</div>
				<div class="text-3xl font-extrabold tabular-nums mt-1">{events.length}</div>
			</div>
		</div>

		<div class="grid grid-cols-1 md:grid-cols-2 gap-4">
			<SvgChart title="Vulnerability Severity Distribution" data={severityTotals} mode="bar" />
			<SvgChart
				title="Pod Compliance Overview"
				mode="donut"
				data={[
					{ label: 'Compliant', value: podsSummary.compliant, color: '#10b981' },
					{ label: 'Non-Compliant', value: podsSummary.nonCompliant, color: '#ef4444' }
				]}
			/>
		</div>

		<!-- RBAC & Pod Security Admission (PSA) Posture Audit -->
		<div class="m9-card p-5 space-y-3" data-testid="posture-audit-card">
			<div class="flex flex-wrap items-center justify-between gap-2">
				<div>
					<h2 class="font-bold text-base">Kubernetes RBAC &amp; Pod Security Admission (PSA) Posture Audit</h2>
					<p class="text-xs opacity-65">
						Flags ClusterRoleBindings granting <code>cluster-admin</code> or wildcard <code>*</code> permissions and namespaces missing <code>pod-security.kubernetes.io/enforce=restricted</code>
					</p>
				</div>
				<div class="flex flex-wrap items-center gap-1.5">
					{#if postureAudit}
						<span class="badge badge-sm badge-error badge-soft font-semibold">
							RBAC: {postureAudit.summary.rbacCount}
						</span>
						<span class="badge badge-sm badge-warning badge-soft font-semibold">
							PSA: {postureAudit.summary.psaCount}
						</span>
					{/if}
					<button
						type="button"
						class="btn btn-outline btn-primary btn-xs gap-1"
						onclick={() =>
							copilot.openWithPrompt(
								`Inspect RBAC and PSA posture findings for cluster #${clusterId} using get_posture_audit and summarize exact kubectl remediations.`,
								true
							)}
					>
						<Icon name="sparkle" class="w-3.5 h-3.5" /> Ask AI
					</button>
				</div>
			</div>

			{#if postureAudit && postureAudit.findings.length > 0}
				<div class="overflow-x-auto rounded-lg border border-base-300/80">
					<table class="table table-xs table-zebra">
						<thead>
							<tr>
								<th>Category</th>
								<th>Severity</th>
								<th>Resource</th>
								<th>Finding</th>
								<th>Remediation</th>
							</tr>
						</thead>
						<tbody>
							{#each postureAudit.findings as f}
								<tr>
									<td>
										<span class="badge badge-xs font-semibold uppercase {f.category === 'rbac' ? 'badge-error badge-outline' : 'badge-warning badge-outline'}">
											{f.category}
										</span>
									</td>
									<td><SeverityBadge severity={String(f.severity ?? 'HIGH')} /></td>
									<td class="font-mono text-xs">{f.resourceKind}/{f.resourceName}</td>
									<td class="text-xs">{f.message}</td>
									<td class="font-mono text-[11px] opacity-80">{f.remediation}</td>
								</tr>
							{/each}
						</tbody>
					</table>
				</div>
			{:else}
				<div class="alert alert-success alert-soft text-xs py-2.5">
					<span>No wildcard RBAC or missing PSA <code>restricted</code> namespace gaps detected in the latest cluster sync.</span>
				</div>
			{/if}
		</div>

		{#if events.length > 0}
			<div class="m9-card overflow-x-auto">
				<div class="px-4 py-3 border-b border-base-200 font-semibold text-sm">Recent Cluster Events</div>
				<table class="table table-sm table-zebra">
					<thead><tr><th>Level</th><th>Type</th><th>Description</th><th>Time</th></tr></thead>
					<tbody>
						{#each events.slice(0, 10) as ev}
							<tr>
								<td><span class="badge badge-xs badge-outline">{ev.level}</span></td>
								<td class="text-xs font-medium">{ev.type}</td>
								<td class="text-xs">{ev.description}</td>
								<td class="text-xs opacity-65">{formatDate(String(ev.createdAt ?? ''))}</td>
							</tr>
						{/each}
					</tbody>
				</table>
			</div>
		{/if}

	<!-- TAB: INFO & LIVE HEALTH PROBES -->
	{:else if section === 'info'}
		<div class="space-y-5">
			<div class="m9-card p-5 space-y-4">
				<div class="flex flex-wrap items-center justify-between gap-2">
					<div>
						<h2 class="font-bold text-lg">Live Component Health Probes</h2>
						<p class="text-xs opacity-65">Real-time connectivity & readiness across Kubernetes API, Admission Webhook TLS, Trawler, Gatekeeper, Falco, and Benchmarks</p>
					</div>
					<div class="flex items-center gap-1.5">
						<button
							type="button"
							class="btn btn-outline btn-primary btn-xs gap-1"
							onclick={() =>
								copilot.openWithPrompt(
									`Analyze live health probes for cluster #${clusterId} and propose a remediation plan for any gaps.`,
									true
								)}
						>
							<Icon name="sparkle" class="w-3.5 h-3.5" /> Ask AI
						</button>
						<button
							type="button"
							class="btn btn-outline btn-xs gap-1.5"
							data-testid="refresh-probes-btn"
							disabled={probesLoading}
							onclick={refreshHealthProbes}
						>
							<Icon name="refresh" class="w-3.5 h-3.5" /> {probesLoading ? 'Probing...' : 'Refresh Probes'}
						</button>
					</div>
				</div>

				{#if healthProbes}
					<div class="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-3" data-testid="health-probes-grid">
						<div class="p-3.5 rounded-xl bg-base-200/60 border border-base-300/60 space-y-1">
							<div class="flex items-center justify-between">
								<span class="font-semibold text-xs">1. Kubernetes API</span>
								<span class="badge badge-xs {healthProbes.kubernetesApi?.reachable ? 'badge-success badge-soft' : 'badge-warning badge-soft'}">
									{healthProbes.kubernetesApi?.reachable ? healthProbes.kubernetesApi.version : 'Standalone / No Kubeconfig'}
								</span>
							</div>
							<p class="text-[11px] opacity-65">In-cluster ServiceAccount or encrypted kubeconfig</p>
						</div>

						<div class="p-3.5 rounded-xl bg-base-200/60 border border-base-300/60 space-y-1">
							<div class="flex items-center justify-between">
								<span class="font-semibold text-xs">2. Admission Webhook TLS</span>
								<span class="badge badge-xs {healthProbes.admissionWebhook?.enforced ? 'badge-success badge-soft' : 'badge-ghost'}">
									{healthProbes.admissionWebhook?.enforced ? 'Enforcing' : 'Monitor'}
								</span>
							</div>
							<p class="text-[11px] opacity-65">
								Rustls HTTPS: <strong>{healthProbes.admissionWebhook?.tlsConfigured ? `Active (:${healthProbes.admissionWebhook.tlsPort})` : 'HTTP dev'}</strong> · Denies (24h): <strong>{healthProbes.admissionWebhook?.recentDenies24h ?? 0}</strong>
							</p>
						</div>

						<div class="p-3.5 rounded-xl bg-base-200/60 border border-base-300/60 space-y-1">
							<div class="flex items-center justify-between">
								<span class="font-semibold text-xs">3. Trawler Scanner</span>
								<span class="badge badge-xs {healthProbes.trawler?.lastScanAt ? 'badge-success badge-soft' : 'badge-info badge-soft'}">
									{healthProbes.trawler?.runningJobs ?? 0} running · {healthProbes.trawler?.queuedJobs ?? 0} queued
								</span>
							</div>
							<p class="text-[11px] opacity-65">Last scan: {healthProbes.trawler?.lastScanAt ? formatDate(String(healthProbes.trawler.lastScanAt)) : 'None yet'}</p>
						</div>

						<div class="p-3.5 rounded-xl bg-base-200/60 border border-base-300/60 space-y-1">
							<div class="flex items-center justify-between">
								<span class="font-semibold text-xs">4. OPA Gatekeeper</span>
								<span class="badge badge-xs {healthProbes.gatekeeper?.installed ? 'badge-success badge-soft' : 'badge-warning badge-soft'}">
									{healthProbes.gatekeeper?.installed ? `${healthProbes.gatekeeper.templateCount} templates` : 'Not Installed'}
								</span>
							</div>
							<p class="text-[11px] opacity-65">{healthProbes.gatekeeper?.apiVersion ?? 'templates.gatekeeper.sh/v1 not detected'}</p>
						</div>

						<div class="p-3.5 rounded-xl bg-base-200/60 border border-base-300/60 space-y-1">
							<div class="flex items-center justify-between">
								<span class="font-semibold text-xs">5. Project Falco</span>
								<span class="badge badge-xs {(healthProbes.falco?.events24h ?? 0) > 0 ? 'badge-success badge-soft' : 'badge-ghost'}">
									{healthProbes.falco?.events24h ?? 0} events (24h)
								</span>
							</div>
							<p class="text-[11px] opacity-65">Email alerts: <strong>{healthProbes.falco?.notificationsEnabled ? 'Enabled' : 'Disabled'}</strong></p>
						</div>

						<div class="p-3.5 rounded-xl bg-base-200/60 border border-base-300/60 space-y-1">
							<div class="flex items-center justify-between">
								<span class="font-semibold text-xs">6. CIS & Cluster Pentest</span>
								<span class="badge badge-xs {healthProbes.benchmarks?.lastKubeBenchAt || healthProbes.benchmarks?.lastPentestAt ? 'badge-success badge-soft' : 'badge-ghost'}">
									{healthProbes.benchmarks?.lastKubeBenchAt ? 'Active' : 'Awaiting Report'}
								</span>
							</div>
							<p class="text-[11px] opacity-65">
								kube-bench: {healthProbes.benchmarks?.lastKubeBenchAt ? formatDate(String(healthProbes.benchmarks.lastKubeBenchAt)) : '—'}
							</p>
						</div>
					</div>
				{/if}
			</div>

			<div class="grid grid-cols-1 lg:grid-cols-2 gap-4">
				<div class="m9-card p-5 space-y-4">
					<h2 class="font-bold text-base">Enforcement & Admission Controls</h2>
					<RoleGate allowed={['SUPER_ADMIN', 'ADMIN']}>
						<div class="flex items-center justify-between p-3 rounded-lg bg-base-200/60">
							<div>
								<div class="font-semibold text-sm">Validating Admission Webhook (AdmissionReview v1)</div>
								<div class="text-xs opacity-65">Inspects containers, initContainers & ephemeralContainers at admission time</div>
							</div>
							<input
								type="checkbox"
								class="toggle toggle-primary"
								checked={Boolean(cluster?.isEnforcementEnabled)}
								onchange={(e) => toggleWebhook((e.currentTarget as HTMLInputElement).checked)}
							/>
						</div>
						<div class="flex items-center justify-between p-3 rounded-lg bg-base-200/60">
							<div>
								<div class="font-semibold text-sm">Image Scanning Enforcement</div>
								<div class="text-xs opacity-65">Require passing Trivy policy compliance for all running workloads</div>
							</div>
							<input
								type="checkbox"
								class="toggle toggle-secondary"
								checked={Boolean(cluster?.isImageScanningEnforcementEnabled)}
								onchange={(e) => toggleImageScanning((e.currentTarget as HTMLInputElement).checked)}
							/>
						</div>
					</RoleGate>
				</div>

				<div class="m9-card p-5 space-y-3" data-testid="install-guides-card">
					<h2 class="font-bold text-base">One-Click Component Install Guides</h2>
					<div class="space-y-2 text-xs">
						<div>
							<div class="flex items-center justify-between mb-1">
								<span class="font-semibold">Install OPA Gatekeeper v3</span>
								<button
									type="button"
									class="btn btn-ghost btn-xs"
									onclick={() =>
										copySnippet(
											'Gatekeeper Helm',
											'helm repo add gatekeeper https://open-policy-agent.github.io/gatekeeper/charts && helm upgrade --install gatekeeper gatekeeper/gatekeeper -n gatekeeper-system --create-namespace'
										)}
								>
									Copy
								</button>
							</div>
							<code class="block bg-base-200 p-2 rounded font-mono text-[11px] overflow-x-auto">
								helm upgrade --install gatekeeper gatekeeper/gatekeeper -n gatekeeper-system --create-namespace
							</code>
						</div>
						<div>
							<div class="flex items-center justify-between mb-1">
								<span class="font-semibold">Install Falco + Falcosidekick (Wired to Cluster #{clusterId})</span>
								<button
									type="button"
									class="btn btn-ghost btn-xs"
									onclick={() =>
										copySnippet(
											'Falco Helm',
											`helm upgrade --install falco falcosecurity/falco -n falco --create-namespace --set falcosidekick.enabled=true --set falcosidekick.config.webhook.address=${typeof window !== 'undefined' ? window.location.origin : ''}/api/falco/${clusterId}/create?key=<FALCO_API_KEY>`
										)}
								>
									Copy
								</button>
							</div>
							<code class="block bg-base-200 p-2 rounded font-mono text-[11px] overflow-x-auto">
								helm upgrade --install falco falcosecurity/falco -n falco --create-namespace --set falcosidekick.enabled=true --set falcosidekick.config.webhook.address={typeof window !== 'undefined' ? window.location.origin : ''}/api/falco/{clusterId}/create?key=&lt;FALCO_API_KEY&gt;
							</code>
						</div>
					</div>
				</div>
			</div>
		</div>

	<!-- TAB: IMAGES -->
	{:else if section === 'images'}
		<div class="flex flex-wrap items-center justify-between gap-3">
			<div class="flex flex-wrap items-center gap-2">
				<label class="input input-bordered input-sm flex items-center gap-2 w-56">
					<Icon name="search" class="w-3.5 h-3.5 opacity-60" />
					<input type="search" placeholder="Filter images..." class="grow" bind:value={imageSearch} />
				</label>
				<label class="label cursor-pointer gap-2 text-xs">
					<input type="checkbox" class="checkbox checkbox-xs" bind:checked={runningOnly} />
					Running only
				</label>
			</div>
			<RoleGate allowed={['SUPER_ADMIN', 'ADMIN']}>
				<div class="flex flex-wrap items-center gap-2">
					<button
						type="button"
						class="btn btn-outline btn-sm gap-1.5"
						data-testid="scan-all-btn"
						onclick={scanAllImages}
					>
						<Icon name="refresh" class="w-3.5 h-3.5" /> Scan All
					</button>
					<form class="flex gap-2" onsubmit={addImage}>
						<input
							class="input input-bordered input-sm w-64"
							placeholder="Add image (e.g. docker.io/library/nginx:1.27)"
							bind:value={newImageRef}
							required
						/>
						<button type="submit" class="btn btn-primary btn-sm">+ Queue Scan</button>
					</form>
				</div>
			</RoleGate>
		</div>

		<!-- SBOM (CycloneDX) Cross-Cluster Package Search -->
		<div class="m9-card p-4 space-y-3" data-testid="sbom-search-card">
			<div class="flex flex-wrap items-center justify-between gap-2">
				<div>
					<h2 class="font-bold text-sm">CycloneDX SBOM Inventory — &ldquo;Where is Package X Running?&rdquo;</h2>
					<p class="text-xs opacity-65">Search libraries captured by <code>m9-trawler</code> across all clusters (e.g. <code>openssl</code> &lt; <code>3.0.15</code>)</p>
				</div>
				<button
					type="button"
					class="btn btn-outline btn-primary btn-xs gap-1"
					onclick={() =>
						copilot.openWithPrompt(
							`Search SBOMs across clusters for ${sbomPackageQuery.trim() || 'openssl'}${sbomLtVersion.trim() ? ` < ${sbomLtVersion.trim()}` : ' < 3.0.15'} using search_sbom_package and tell me which pods and images are impacted.`,
							true
						)}
				>
					<Icon name="sparkle" class="w-3.5 h-3.5" /> Ask AI
				</button>
			</div>
			<form class="flex flex-wrap items-center gap-2" onsubmit={runSbomSearch}>
				<input
					type="text"
					class="input input-bordered input-sm w-48"
					data-testid="sbom-package-input"
					placeholder="Package (e.g. openssl)"
					bind:value={sbomPackageQuery}
					required
				/>
				<input
					type="text"
					class="input input-bordered input-sm w-40"
					data-testid="sbom-version-input"
					placeholder="< Version (e.g. 3.0.15)"
					bind:value={sbomLtVersion}
				/>
				<label class="label cursor-pointer gap-1.5 text-xs">
					<input type="checkbox" class="checkbox checkbox-xs" bind:checked={sbomRunningOnly} />
					Running only
				</label>
				<button
					type="submit"
					class="btn btn-secondary btn-sm gap-1.5"
					data-testid="sbom-search-btn"
					disabled={sbomSearching}
				>
					<Icon name="search" class="w-3.5 h-3.5" /> {sbomSearching ? 'Searching...' : 'Search SBOMs'}
				</button>
			</form>

			{#if sbomResults}
				<div class="space-y-2" data-testid="sbom-search-results">
					<div class="text-xs font-semibold opacity-75">
						Found <strong>{sbomResults.totalMatches}</strong> matching image component(s)
					</div>
					{#if sbomResults.matches.length > 0}
						<div class="overflow-x-auto rounded-lg border border-base-300/80">
							<table class="table table-xs table-zebra">
								<thead>
									<tr>
										<th>Cluster</th>
										<th>Image</th>
										<th>Package &amp; Version</th>
										<th>License / PURL</th>
										<th>Running Pods</th>
										<th>SBOM</th>
									</tr>
								</thead>
								<tbody>
									{#each sbomResults.matches as m}
										<tr>
											<td class="text-xs font-medium">{m.clusterName}</td>
											<td class="font-mono text-xs">
												{m.imageRef}
												{#if m.runningInCluster}
													<span class="badge badge-success badge-soft badge-xs ml-1">Running</span>
												{/if}
											</td>
											<td class="font-mono text-xs font-semibold">
												{m.packageName}@<span class="text-warning">{m.installedVersion}</span>
											</td>
											<td class="font-mono text-[11px] opacity-75 max-w-[220px] truncate" title={String(m.purl ?? '')}>
												{m.license || '—'} · {m.purl || '—'}
											</td>
											<td class="font-mono text-[11px]">
												{Array.isArray(m.pods) && m.pods.length > 0 ? (m.pods as string[]).join(', ') : '—'}
											</td>
											<td>
												<a
													href={`/api/clusters/${m.clusterId}/images/${m.imageId}/sbom?download=1`}
													class="btn btn-ghost btn-xs gap-1"
												>
													<Icon name="download" class="w-3 h-3" /> CycloneDX
												</a>
											</td>
										</tr>
									{/each}
								</tbody>
							</table>
						</div>
					{:else}
						<p class="text-xs opacity-65">No images matched that package/version query.</p>
					{/if}
				</div>
			{/if}
		</div>

		<div class="m9-card overflow-x-auto">
			<table class="table table-sm table-zebra">
				<thead>
					<tr>
						<th>Image Reference</th>
						<th>Status</th>
						<th>SBOM</th>
						<th>Critical</th>
						<th>High</th>
						<th>Medium</th>
						<th>Low</th>
						<th>Actions</th>
					</tr>
				</thead>
				<tbody>
					{#each filteredImages as img}
						<tr>
							<td class="font-mono text-xs font-medium">{img.url}/{img.name}:{img.tag}</td>
							<td>
								{#if img.scanQueued}
									<span class="badge badge-info badge-soft badge-xs">Queued</span>
								{:else}
									<span class="badge badge-success badge-soft badge-xs">Scanned</span>
								{/if}
							</td>
							<td>
								{#if Number(img.sbomComponentCount ?? 0) > 0}
									<a
										href={`/api/clusters/${clusterId}/images/${img.id}/sbom?download=1`}
										class="badge badge-primary badge-soft badge-xs hover:badge-primary"
										title="Download CycloneDX SBOM JSON"
									>
										{img.sbomComponentCount} pkgs
									</a>
								{:else}
									<span class="text-xs opacity-40">—</span>
								{/if}
							</td>
							<td><SeverityBadge severity="CRITICAL" count={Number(img.criticalIssues ?? 0)} /></td>
							<td><SeverityBadge severity="HIGH" count={Number(img.majorIssues ?? 0)} /></td>
							<td><SeverityBadge severity="MEDIUM" count={Number(img.mediumIssues ?? 0)} /></td>
							<td><SeverityBadge severity="LOW" count={Number(img.lowIssues ?? 0)} /></td>
							<td class="flex gap-1">
								<button type="button" class="btn btn-ghost btn-xs" onclick={() => openImageDetail(Number(img.id))}>
									Inspect
								</button>
								<RoleGate allowed={['SUPER_ADMIN', 'ADMIN']}>
									<button type="button" class="btn btn-ghost btn-xs" onclick={() => rescanImage(Number(img.id))}>
										<Icon name="refresh" class="w-3 h-3" /> Rescan
									</button>
								</RoleGate>
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>

	<!-- TAB: NAMESPACES & PODS -->
	{:else if section === 'kubernetes-namespaces'}
		<div class="grid grid-cols-1 lg:grid-cols-3 gap-4">
			<div class="m9-card p-4 lg:col-span-1">
				<h2 class="font-bold text-sm mb-3">Namespaces ({namespaces.length})</h2>
				<ul class="space-y-1.5 text-sm">
					{#each namespaces as ns}
						<li class="flex items-center justify-between p-2 rounded-lg bg-base-200/50">
							<span class="font-mono text-xs">{ns.name}</span>
							<span class="badge badge-xs {ns.compliant ? 'badge-success badge-soft' : 'badge-error badge-soft'}">
								{ns.compliant ? 'Compliant' : 'Non-Compliant'}
							</span>
						</li>
					{/each}
				</ul>
			</div>
			<div class="m9-card p-4 lg:col-span-2 overflow-x-auto">
				<h2 class="font-bold text-sm mb-3">Running Pods ({pods.length})</h2>
				<table class="table table-xs table-zebra">
					<thead><tr><th>Namespace / Pod</th><th>Phase</th><th>Compliance</th><th></th></tr></thead>
					<tbody>
						{#each pods as pod}
							<tr>
								<td class="font-mono text-xs">{pod.namespace}/{pod.name}</td>
								<td><span class="badge badge-ghost badge-xs">{pod.podStatus}</span></td>
								<td>
									<span class="badge badge-xs {pod.compliant ? 'badge-success badge-soft' : 'badge-error badge-soft'}">
										{pod.compliant ? 'Pass' : 'Fail'}
									</span>
								</td>
								<td>
									<button
										type="button"
										class="btn btn-ghost btn-xs"
										onclick={() => openPodDetail(String(pod.name), String(pod.namespace))}
									>
										Containers
									</button>
								</td>
							</tr>
						{/each}
					</tbody>
				</table>
			</div>
		</div>

	<!-- TAB: GATEKEEPER -->
	{:else if section === 'gatekeeper'}
		<div class="m9-card p-4 flex flex-wrap items-center justify-between gap-3">
			<div class="flex items-center gap-2">
				<span class="font-bold text-sm">OPA Gatekeeper Cluster Status:</span>
				<span class="badge badge-sm {gkStatus.installed ? 'badge-success badge-soft' : 'badge-warning badge-soft'}" data-testid="gk-status-badge">
					{gkStatus.installed ? `Installed (${gkStatus.apiVersion})` : 'CRDs Not Installed in Cluster'}
				</span>
			</div>
			<span class="text-xs opacity-65">Active Templates: <strong>{gkStatus.templates.length}</strong></span>
		</div>

		{#if gkStatus.templates.length > 0}
			<div class="m9-card overflow-x-auto">
				<div class="px-4 py-2.5 border-b border-base-200 font-semibold text-xs uppercase opacity-70">Deployed ConstraintTemplates</div>
				<table class="table table-xs table-zebra">
					<thead><tr><th>Template Name</th><th>CRD Kind</th><th></th></tr></thead>
					<tbody>
						{#each gkStatus.templates as tpl}
							<tr>
								<td class="font-mono text-xs">{tpl.name}</td>
								<td class="text-xs">{tpl.kind}</td>
								<td class="text-right">
									<RoleGate allowed={['SUPER_ADMIN', 'ADMIN']}>
										<button type="button" class="btn btn-ghost btn-xs text-error" onclick={() => deleteGatekeeperTemplate(tpl.name)}>
											Delete
										</button>
									</RoleGate>
								</td>
							</tr>
						{/each}
					</tbody>
				</table>
			</div>
		{/if}

		<div class="grid grid-cols-1 lg:grid-cols-2 gap-4">
			<div class="m9-card p-5 space-y-3">
				<div class="flex items-center justify-between">
					<h2 class="font-bold">Embedded Rego v1 Blueprints ({blueprints.length})</h2>
					<span class="badge badge-primary badge-soft badge-xs">templates.gatekeeper.sh/v1</span>
				</div>
				{#each blueprints as bp}
					<details class="collapse collapse-arrow bg-base-200/70 rounded-lg">
						<summary class="collapse-title text-sm font-semibold">{bp.name}</summary>
						<div class="collapse-content space-y-2">
							<pre class="text-xs overflow-x-auto bg-base-100 p-3 rounded border border-base-300">{bp.yaml}</pre>
							<RoleGate allowed={['SUPER_ADMIN', 'ADMIN']}>
								<button type="button" class="btn btn-outline btn-primary btn-xs" onclick={() => deployTemplateBlueprint(bp)}>
									Deploy Template to Cluster
								</button>
							</RoleGate>
						</div>
					</details>
				{/each}
			</div>
			<div class="m9-card p-5 space-y-4">
				<h2 class="font-bold">Deploy Constraint</h2>
				<div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
					<label class="form-control">
						<span class="label-text text-xs font-semibold">Constraint Template</span>
						<select class="select select-bordered select-sm" bind:value={gkTemplate}>
							{#each blueprints as bp}
								<option value={bp.name}>{bp.name}</option>
							{/each}
						</select>
					</label>
					<label class="form-control">
						<span class="label-text text-xs font-semibold">Enforcement Action</span>
						<select class="select select-bordered select-sm" data-testid="gk-enforcement-select" bind:value={gkEnforcementAction}>
							<option value="dryrun">dryrun (Audit only)</option>
							<option value="warn">warn (Kubernetes warning)</option>
							<option value="deny">deny (Block admission)</option>
						</select>
					</label>
				</div>
				<label class="form-control">
					<span class="label-text text-xs font-semibold">Constraint Name (optional)</span>
					<input class="input input-bordered input-sm" placeholder={`m9-${gkTemplate}`} bind:value={gkConstraintName} />
				</label>
				<JsonSchemaForm
					schema={{
						type: 'object',
						properties: {
							labels: { type: 'array', items: { type: 'string' }, description: 'Required Kubernetes labels' }
						}
					}}
					bind:value={gkParams}
				/>
				<RoleGate allowed={['SUPER_ADMIN', 'ADMIN']}>
					<button type="button" class="btn btn-primary btn-sm" onclick={deployConstraint}>
						Deploy Constraint
					</button>
				</RoleGate>
			</div>
		</div>

	<!-- TAB: KUBESEC -->
	{:else if section === 'kubesec'}
		<div class="space-y-4">
			<div class="m9-card p-5 space-y-4">
				<div class="flex flex-wrap items-center justify-between gap-2">
					<div>
						<h2 class="font-bold">Native Pure-Rust Kubesec Analyzer</h2>
						<p class="text-xs opacity-65">Zero external sidecar — scores Pod, Deployment, DaemonSet, StatefulSet, Job & CronJob manifests in-process</p>
					</div>
					<div class="flex gap-1.5">
						<button type="button" class="btn btn-xs btn-outline" onclick={() => (kubesecYaml = HARDENED_YAML)}>
							Load Hardened Pod
						</button>
						<button type="button" class="btn btn-xs btn-outline btn-error" onclick={() => (kubesecYaml = PRIVILEGED_YAML)}>
							Load Privileged Pod
						</button>
					</div>
				</div>
				<YamlEditor bind:value={kubesecYaml} label="Kubernetes YAML Manifest" rows={9} />
				<div>
					<button type="button" class="btn btn-primary btn-sm gap-1.5 w-fit" data-testid="kubesec-run-btn" onclick={runKubesec}>
						<Icon name="kubesec" class="w-4 h-4" /> Score Manifest
					</button>
				</div>
			</div>

			{#each kubesecResults as res}
				<div class="m9-card p-5 space-y-4">
					<div class="flex items-center justify-between">
						<div>
							<h3 class="font-bold text-lg">{res.object}</h3>
							<p class="text-xs opacity-65">
								{(res.scoring?.critical?.length ?? 0)} critical · {(res.scoring?.advise?.length ?? 0)} advise · {(res.scoring?.passed?.length ?? 0)} passed
							</p>
						</div>
						<span class="badge badge-lg font-extrabold tabular-nums {res.score >= 0 ? 'badge-success' : 'badge-error'}">
							Score: {res.score}
						</span>
					</div>

					{#if (res.scoring?.critical?.length ?? 0) > 0}
						<div class="space-y-1.5">
							<div class="text-xs font-bold uppercase text-error">Critical Findings</div>
							<div class="overflow-x-auto rounded-lg border border-error/30">
								<table class="table table-xs">
									<thead><tr><th>Rule</th><th>Selector</th><th>Reason</th><th>Points</th></tr></thead>
									<tbody>
										{#each res.scoring.critical ?? [] as r}
											<tr>
												<td class="font-semibold text-error">{r.id}</td>
												<td class="font-mono text-[11px]">{r.selector}</td>
												<td class="text-xs">{r.reason}</td>
												<td class="font-bold text-error tabular-nums">{r.points}</td>
											</tr>
										{/each}
									</tbody>
								</table>
							</div>
						</div>
					{/if}

					{#if (res.scoring?.advise?.length ?? 0) > 0}
						<div class="space-y-1.5">
							<div class="text-xs font-bold uppercase text-warning">Recommendations (Advise)</div>
							<div class="overflow-x-auto rounded-lg border border-warning/30">
								<table class="table table-xs">
									<thead><tr><th>Rule</th><th>Selector</th><th>Reason</th><th>Potential</th></tr></thead>
									<tbody>
										{#each res.scoring.advise ?? [] as r}
											<tr>
												<td class="font-semibold">{r.id}</td>
												<td class="font-mono text-[11px]">{r.selector}</td>
												<td class="text-xs">{r.reason}</td>
												<td class="font-semibold text-warning tabular-nums">+{r.points}</td>
											</tr>
										{/each}
									</tbody>
								</table>
							</div>
						</div>
					{/if}

					{#if (res.scoring?.passed?.length ?? 0) > 0}
						<div class="space-y-1.5">
							<div class="text-xs font-bold uppercase text-success">Passed Controls</div>
							<div class="overflow-x-auto rounded-lg border border-success/30">
								<table class="table table-xs">
									<thead><tr><th>Rule</th><th>Selector</th><th>Reason</th><th>Points</th></tr></thead>
									<tbody>
										{#each res.scoring.passed ?? [] as r}
											<tr>
												<td class="font-semibold text-success">{r.id}</td>
												<td class="font-mono text-[11px]">{r.selector}</td>
												<td class="text-xs">{r.reason}</td>
												<td class="font-bold text-success tabular-nums">+{r.points}</td>
											</tr>
										{/each}
									</tbody>
								</table>
							</div>
						</div>
					{/if}
				</div>
			{/each}
		</div>

	<!-- TAB: FALCO -->
	{:else if section === 'falco'}
		<div class="flex flex-wrap items-center justify-between gap-2">
			<div class="flex items-center gap-2">
				<h2 class="font-bold">Falco Runtime Events ({filteredFalco.length})</h2>
				<select class="select select-bordered select-xs" bind:value={falcoPriorityFilter}>
					<option value="">All Priorities</option>
					<option value="Emergency">Emergency</option>
					<option value="Critical">Critical</option>
					<option value="Warning">Warning</option>
					<option value="Notice">Notice</option>
				</select>
			</div>
			<a href={`/api/falco/download?clusterId=${clusterId}`} class="btn btn-outline btn-xs gap-1.5" data-testid="falco-download-csv">
				<Icon name="download" class="w-3.5 h-3.5" /> Download CSV
			</a>
		</div>

		<div class="m9-card overflow-x-auto">
			<table class="table table-sm table-zebra">
				<thead><tr><th>Priority</th><th>Rule</th><th>Namespace / Pod</th><th>Message</th><th></th></tr></thead>
				<tbody>
					{#each filteredFalco as ev}
						<tr>
							<td><SeverityBadge severity={String(ev.priority ?? 'WARNING')} /></td>
							<td class="font-semibold text-xs">{ev.rule}</td>
							<td class="font-mono text-xs">{ev.namespace}/{ev.container}</td>
							<td class="text-xs opacity-80">{ev.message}</td>
							<td>
								<button type="button" class="btn btn-ghost btn-xs" onclick={() => openFalcoDetail(ev)}>
									Inspect
								</button>
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>

		<div class="grid grid-cols-1 lg:grid-cols-2 gap-4">
			{#if falcoSettings}
				<RoleGate allowed={['SUPER_ADMIN', 'ADMIN']}>
					<div class="m9-card p-5 space-y-3" data-testid="falco-settings-card">
						<h3 class="font-bold text-sm">Cluster Falco Email Notifications</h3>
						<label class="label cursor-pointer justify-start gap-3">
							<input type="checkbox" class="toggle toggle-sm toggle-primary" bind:checked={falcoSettings.sendNotificationAnomaly as boolean} />
							<span class="label-text text-xs">Send email alerts on new Falco anomalies</span>
						</label>
						<div class="grid grid-cols-2 gap-2">
							<label class="form-control">
								<span class="label-text text-xs">Throttle Window (Days)</span>
								<input type="number" min="1" max="90" class="input input-bordered input-xs" bind:value={falcoSettings.anomalyFrequencyDays} />
							</label>
							<label class="form-control">
								<span class="label-text text-xs">Recipients</span>
								<select class="select select-bordered select-xs" bind:value={falcoSettings.whoToNotify}>
									<option value="allAdmin">All Admins</option>
									<option value="custom">Custom Email List</option>
								</select>
							</label>
						</div>
						{#if falcoSettings.whoToNotify === 'custom'}
							<input
								class="input input-bordered input-xs w-full"
								placeholder="secops@example.com, oncall@example.com"
								bind:value={falcoSettings.emailList}
							/>
						{/if}
						<div class="space-y-1">
							<span class="text-xs font-semibold opacity-75">Alert Severities</span>
							<div class="flex flex-wrap gap-1.5">
								{#each FALCO_SEVERITIES as sev}
									<button
										type="button"
										class="btn btn-xs {Array.isArray(falcoSettings.severityLevel) && (falcoSettings.severityLevel as string[]).includes(sev) ? 'btn-primary' : 'btn-outline'}"
										onclick={() => toggleFalcoSeverity(sev)}
									>
										{sev}
									</button>
								{/each}
							</div>
						</div>
						<button type="button" class="btn btn-primary btn-xs" data-testid="falco-save-settings-btn" onclick={saveFalcoSettings}>
							Save Notification Settings
						</button>
					</div>
				</RoleGate>
			{/if}

			<div class="m9-card p-5 space-y-2.5" data-testid="falco-webhook-setup">
				<h3 class="font-bold text-sm">Falcosidekick Webhook Integration</h3>
				<p class="text-xs opacity-70">Point Falcosidekick's <code>webhook.address</code> to this cluster endpoint using a <code>FALCO</code> API key:</p>
				<div class="bg-base-200 p-2.5 rounded-lg font-mono text-[11px] break-all">
					POST {typeof window !== 'undefined' ? window.location.origin : ''}/api/falco/{clusterId}/create?key=&lt;FALCO_API_KEY&gt;
				</div>
				<p class="text-[11px] opacity-60">
					Tip: Enable <code>dash.falco.bulkhead=true</code> in Helm to run isolated <code>SERVER_MODE=falco-only</code> ingestion pods.
				</p>
			</div>
		</div>

	<!-- TAB: KUBE-BENCH -->
	{:else if section === 'kubebench'}
		<div class="m9-card p-5 space-y-4">
			<div class="flex flex-wrap items-center justify-between gap-2">
				<div>
					<h2 class="font-bold">CIS Kubernetes Benchmarks (kube-bench)</h2>
					<p class="text-xs opacity-65">Target profiles: {benchOptions.join(', ') || 'eks, aks, gke, master, node'}</p>
				</div>
				<select class="select select-bordered select-xs" bind:value={selectedBenchTarget}>
					{#each benchOptions as opt}
						<option value={opt}>{opt.toUpperCase()}</option>
					{/each}
				</select>
			</div>
			{#if kubeBenchReports.length === 0}
				<p class="text-sm opacity-70">No kube-bench reports ingested yet. Post results to <code>POST /api/kube-bench/{clusterId}</code>.</p>
			{:else}
				<div class="overflow-x-auto">
					<table class="table table-sm table-zebra">
						<thead><tr><th>Report ID</th><th>Summary</th><th>Timestamp</th></tr></thead>
						<tbody>
							{#each kubeBenchReports as r}
								<tr>
									<td class="font-mono text-xs">{r.uuid}</td>
									<td class="font-mono text-xs">{JSON.stringify(r.summary)}</td>
									<td class="text-xs opacity-65">{formatDate(String(r.createdAt ?? ''))}</td>
								</tr>
							{/each}
						</tbody>
					</table>
				</div>
			{/if}
		</div>

	<!-- TAB: CLUSTER PENTEST -->
	{:else if section === 'kubehunter'}
		<div class="m9-card p-5 space-y-4">
			<div>
				<h2 class="font-bold">Cluster Pentest (trivy k8s + legacy kube-hunter)</h2>
				<p class="text-xs opacity-65">Powered by the built-in m9-trawler k8s-scan CronJob with backward-compatible kube-hunter report ingestion.</p>
			</div>
			{#if pentestManifest}
				<div class="bg-base-200 p-3 rounded-lg font-mono text-xs flex items-center justify-between gap-2">
					<span class="truncate">{pentestManifest.helmCommand}</span>
					<button
						type="button"
						class="btn btn-ghost btn-xs shrink-0"
						onclick={() => navigator.clipboard?.writeText(pentestManifest?.helmCommand ?? '')}
					>
						Copy
					</button>
				</div>
			{/if}
			<p class="text-xs opacity-70">Ingested reports: <strong>{pentestReports.length}</strong></p>
		</div>

	<!-- TAB: REPORTS -->
	{:else if section === 'reports'}
		<ClusterReportsTab {clusterId} />
	{/if}
</div>

<!-- Image Scan Detail Modal -->
<Modal open={selectedImageDetail !== null} title="Image Scan Details & CVEs" onclose={() => (selectedImageDetail = null)}>
	{#if selectedImageDetail}
		<div class="space-y-3 text-xs">
			<div class="flex flex-wrap items-center justify-between gap-2">
				<div class="font-mono font-semibold">{selectedImageDetail.url}/{selectedImageDetail.name}:{selectedImageDetail.tag}</div>
				<div class="flex items-center gap-1.5">
					<button
						type="button"
						class="btn btn-outline btn-primary btn-xs gap-1"
						onclick={() => {
							const ref = `${selectedImageDetail?.url}/${selectedImageDetail?.name}:${selectedImageDetail?.tag}`;
							selectedImageDetail = null;
							copilot.openWithPrompt(
								`Analyze CVEs for image ${ref} in cluster #${clusterId} and propose a remediation or exception plan.`,
								true
							);
						}}
					>
						<Icon name="sparkle" class="w-3 h-3" /> Ask AI
					</button>
					{#if Number(selectedImageDetail.sbomComponentCount ?? 0) > 0}
						<a
							href={`/api/clusters/${clusterId}/images/${selectedImageDetail.id}/sbom?download=1`}
							class="btn btn-outline btn-secondary btn-xs gap-1"
							data-testid="export-sbom-btn"
						>
							<Icon name="download" class="w-3 h-3" /> Export CycloneDX SBOM ({selectedImageDetail.sbomComponentCount})
						</a>
					{/if}
					{#if selectedScanResultId}
						<a href={`/api/images/scan/issues/${selectedScanResultId}/download`} class="btn btn-outline btn-xs gap-1">
							<Icon name="download" class="w-3 h-3" /> Export CVEs CSV
						</a>
					{/if}
				</div>
			</div>
			<div class="flex gap-2">
				<SeverityBadge severity="CRITICAL" count={Number(selectedImageDetail.criticalIssues ?? 0)} />
				<SeverityBadge severity="HIGH" count={Number(selectedImageDetail.majorIssues ?? 0)} />
				<SeverityBadge severity="MEDIUM" count={Number(selectedImageDetail.mediumIssues ?? 0)} />
				<SeverityBadge severity="LOW" count={Number(selectedImageDetail.lowIssues ?? 0)} />
			</div>
			{#if selectedImageIssues.length > 0}
				<div class="overflow-x-auto max-h-64 rounded-lg border border-base-300">
					<table class="table table-xs table-zebra">
						<thead><tr><th>CVE</th><th>Severity</th><th>Package</th><th>Installed</th><th>Fixed</th></tr></thead>
						<tbody>
							{#each selectedImageIssues as iss}
								<tr>
									<td class="font-mono font-semibold">{iss.cve}</td>
									<td><SeverityBadge severity={String(iss.severity ?? 'LOW')} /></td>
									<td class="font-mono">{iss.packageName}</td>
									<td class="font-mono opacity-75">{iss.installedVersion}</td>
									<td class="font-mono text-success">{iss.fixedVersion || '—'}</td>
								</tr>
							{/each}
						</tbody>
					</table>
				</div>
			{:else}
				<p class="opacity-65">No individual CVE rows recorded for the latest scan.</p>
			{/if}
		</div>
	{/if}
</Modal>

<!-- Pod Containers Detail Modal -->
<Modal open={selectedPodDetail !== null} title="Pod Containers" onclose={() => (selectedPodDetail = null)}>
	{#if selectedPodDetail}
		<div class="space-y-2 text-xs">
			<div class="font-mono font-semibold">{selectedPodDetail.namespace}/{selectedPodDetail.name}</div>
			<pre class="bg-base-200 p-3 rounded overflow-x-auto max-h-64">{JSON.stringify(selectedPodDetail.containers ?? [], null, 2)}</pre>
		</div>
	{/if}
</Modal>

<!-- Falco JSON & Related Events Detail Modal -->
<Modal open={selectedFalcoEvent !== null} title="Falco Event Details" onclose={() => (selectedFalcoEvent = null)}>
	{#if selectedFalcoEvent}
		<div class="space-y-3 text-xs">
			{#if relatedFalcoEvents.length > 0}
				<div>
					<div class="font-semibold mb-1">Related Occurrences (Same Anomaly Signature: {relatedFalcoEvents.length})</div>
					<div class="max-h-32 overflow-y-auto rounded border border-base-300">
						<table class="table table-xs">
							<thead><tr><th>Time</th><th>Pod</th><th>Priority</th></tr></thead>
							<tbody>
								{#each relatedFalcoEvents.slice(0, 10) as rel}
									<tr>
										<td>{formatDate(String(rel.calendarDate ?? ''))}</td>
										<td class="font-mono">{rel.namespace}/{rel.container}</td>
										<td><SeverityBadge severity={String(rel.priority ?? 'WARNING')} /></td>
									</tr>
								{/each}
							</tbody>
						</table>
					</div>
				</div>
			{/if}
			<pre class="bg-base-200 p-3 rounded text-xs overflow-x-auto max-h-64">{JSON.stringify(selectedFalcoEvent, null, 2)}</pre>
		</div>
	{/if}
</Modal>
