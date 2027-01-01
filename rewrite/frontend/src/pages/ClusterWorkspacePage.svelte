<script lang="ts">
	import { api } from '../lib/api/client';
	import { router } from '../lib/router.svelte';
	import { toast } from '../lib/stores/toast.svelte';
	import RoleGate from '../lib/components/RoleGate.svelte';
	import SeverityBadge from '../lib/components/SeverityBadge.svelte';
	import SvgChart from '../lib/components/SvgChart.svelte';
	import YamlEditor from '../lib/components/YamlEditor.svelte';
	import JsonSchemaForm from '../lib/components/JsonSchemaForm.svelte';
	import ClusterReportsTab from './ClusterReportsTab.svelte';

	interface Props {
		clusterId: number;
		section: string;
	}

	let { clusterId, section }: Props = $props();

	const TABS = [
		{ id: 'summary', label: 'Summary' },
		{ id: 'info', label: 'Info' },
		{ id: 'images', label: 'Images' },
		{ id: 'kubernetes-namespaces', label: 'Namespaces & Pods' },
		{ id: 'gatekeeper', label: 'Gatekeeper' },
		{ id: 'kubesec', label: 'Kubesec' },
		{ id: 'falco', label: 'Falco' },
		{ id: 'kubebench', label: 'kube-bench' },
		{ id: 'kubehunter', label: 'Cluster Pentest' },
		{ id: 'reports', label: 'Reports' }
	];

	let cluster = $state<Record<string, unknown> | null>(null);
	let images = $state<Array<Record<string, unknown>>>([]);
	let namespaces = $state<Array<Record<string, unknown>>>([]);
	let pods = $state<Array<Record<string, unknown>>>([]);
	let events = $state<Array<Record<string, unknown>>>([]);
	let blueprints = $state<Array<{ name: string; yaml: string }>>([]);
	let falcoEvents = $state<Array<Record<string, unknown>>>([]);
	let kubeBenchReports = $state<Array<Record<string, unknown>>>([]);
	let pentestReports = $state<Array<Record<string, unknown>>>([]);
	let pentestManifest = $state<Record<string, string> | null>(null);

	// Kubesec state
	let kubesecYaml = $state(
		'apiVersion: v1\nkind: Pod\nmetadata:\n  name: demo-pod\nspec:\n  securityContext:\n    runAsNonRoot: true\n  containers:\n    - name: app\n      image: nginx:1.27-alpine\n      securityContext:\n        readOnlyRootFilesystem: true\n        allowPrivilegeEscalation: false\n'
	);
	let kubesecResults = $state<Array<Record<string, unknown>>>([]);

	// Gatekeeper dynamic schema demo
	let gkParams = $state<Record<string, unknown>>({ labels: ['app.kubernetes.io/name'] });

	// Add image quick form
	let newImageRef = $state('');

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
				events = await api.get<Array<Record<string, unknown>>>(`/api/clusters/${cid}/events`);
			} else if (sec === 'kubernetes-namespaces') {
				namespaces = await api.get<Array<Record<string, unknown>>>(`/api/namespaces?clusterId=${cid}`);
				pods = await api.get<Array<Record<string, unknown>>>(`/api/k8s-pods?clusterId=${cid}`);
			} else if (sec === 'gatekeeper') {
				blueprints = await api.get<Array<{ name: string; yaml: string }>>(
					`/api/clusters/${cid}/gatekeeper/constraint-template-blueprints`
				);
			} else if (sec === 'falco') {
				falcoEvents = await api.get<Array<Record<string, unknown>>>(`/api/falco?clusterId=${cid}`);
			} else if (sec === 'kubebench') {
				kubeBenchReports = await api.get<Array<Record<string, unknown>>>(`/api/kube-bench/cluster/${cid}`);
			} else if (sec === 'kubehunter') {
				pentestReports = await api.get<Array<Record<string, unknown>>>(`/api/cluster-pentest/${cid}`);
				pentestManifest = await api.get<Record<string, string>>('/api/cluster-pentest/config/manifest');
			}
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Failed to load cluster view');
		}
	}

	$effect(() => {
		void loadTab(clusterId, section);
	});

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

	async function runKubesec() {
		try {
			kubesecResults = await api.post<Array<Record<string, unknown>>>('/api/kubesec', {
				manifest: kubesecYaml,
				fileName: 'manifest.yaml'
			});
			toast.push('success', `Scored ${kubesecResults.length} Kubernetes resource(s)`);
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Kubesec scan failed');
		}
	}
</script>

<div class="space-y-4">
	<div class="flex flex-wrap items-center justify-between gap-2">
		<div>
			<h1 class="text-2xl font-bold" data-testid="cluster-title">
				{cluster?.name ?? `Cluster #${clusterId}`}
			</h1>
			<p class="text-xs opacity-70">
				Webhook: <strong>{cluster?.isEnforcementEnabled ? 'Enforcing' : 'Monitor'}</strong>
			</p>
		</div>
	</div>

	<div role="tablist" class="tabs tabs-bordered flex-wrap">
		{#each TABS as tab}
			<button
				type="button"
				role="tab"
				class="tab {section === tab.id ? 'tab-active font-semibold' : ''}"
				data-testid={`cluster-tab-${tab.id}`}
				onclick={() => router.navigate(`/private/clusters/${clusterId}/${tab.id}`)}
			>
				{tab.label}
			</button>
		{/each}
	</div>

	{#if section === 'summary'}
		<div class="grid grid-cols-1 md:grid-cols-3 gap-4">
			<div class="stats shadow border border-base-300">
				<div class="stat">
					<div class="stat-title">Tracked Images</div>
					<div class="stat-value text-primary">{images.length}</div>
				</div>
			</div>
			<div class="stats shadow border border-base-300">
				<div class="stat">
					<div class="stat-title">Critical CVEs</div>
					<div class="stat-value text-error">{severityTotals[0].value}</div>
				</div>
			</div>
			<div class="stats shadow border border-base-300">
				<div class="stat">
					<div class="stat-title">Cluster Events</div>
					<div class="stat-value">{events.length}</div>
				</div>
			</div>
		</div>
		<SvgChart title="Vulnerability Severity Distribution" data={severityTotals} mode="bar" />
	{:else if section === 'info'}
		<div class="card bg-base-100 border border-base-300 p-5 space-y-4 max-w-2xl">
			<h2 class="font-bold text-lg">Enforcement & Admission Controls</h2>
			<RoleGate allowed={['SUPER_ADMIN', 'ADMIN']}>
				<div class="flex items-center justify-between">
					<div>
						<div class="font-medium text-sm">Validating Admission Webhook (`AdmissionReview v1`)</div>
						<div class="text-xs opacity-70">Blocks unscanned or non-compliant Pods at admission time</div>
					</div>
					<input
						type="checkbox"
						class="toggle toggle-primary"
						checked={Boolean(cluster?.isEnforcementEnabled)}
						onchange={(e) => toggleWebhook((e.currentTarget as HTMLInputElement).checked)}
					/>
				</div>
				<div class="flex items-center justify-between">
					<div>
						<div class="font-medium text-sm">Image Scanning Enforcement</div>
						<div class="text-xs opacity-70">Require passing Trivy policy scans</div>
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
	{:else if section === 'images'}
		<RoleGate allowed={['SUPER_ADMIN', 'ADMIN']}>
			<form class="flex gap-2" onsubmit={addImage}>
				<input
					class="input input-bordered input-sm flex-1 max-w-md"
					placeholder="Add image (e.g. docker.io/library/nginx:1.27-alpine)"
					bind:value={newImageRef}
					required
				/>
				<button type="submit" class="btn btn-primary btn-sm">+ Queue Scan</button>
			</form>
		</RoleGate>
		<div class="overflow-x-auto bg-base-100 rounded-box border border-base-300">
			<table class="table table-sm table-zebra">
				<thead>
					<tr>
						<th>Image</th>
						<th>Status</th>
						<th>Critical</th>
						<th>High</th>
						<th>Medium</th>
						<th>Low</th>
					</tr>
				</thead>
				<tbody>
					{#each images as img}
						<tr>
							<td class="font-mono text-xs">{img.url}/{img.name}:{img.tag}</td>
							<td>
								{#if img.scanQueued}
									<span class="badge badge-info badge-xs">Queued</span>
								{:else}
									<span class="badge badge-success badge-xs">Scanned</span>
								{/if}
							</td>
							<td><SeverityBadge severity="CRITICAL" count={Number(img.criticalIssues ?? 0)} /></td>
							<td><SeverityBadge severity="HIGH" count={Number(img.majorIssues ?? 0)} /></td>
							<td><SeverityBadge severity="MEDIUM" count={Number(img.mediumIssues ?? 0)} /></td>
							<td><SeverityBadge severity="LOW" count={Number(img.lowIssues ?? 0)} /></td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	{:else if section === 'kubernetes-namespaces'}
		<div class="grid grid-cols-1 md:grid-cols-2 gap-4">
			<div class="card bg-base-100 border border-base-300 p-4">
				<h2 class="font-bold mb-2">Namespaces ({namespaces.length})</h2>
				<ul class="space-y-1 text-sm">
					{#each namespaces as ns}
						<li class="flex justify-between">
							<span>{ns.name}</span>
							<span class="badge badge-xs {ns.compliant ? 'badge-success' : 'badge-error'}">
								{ns.compliant ? 'Compliant' : 'Non-Compliant'}
							</span>
						</li>
					{/each}
				</ul>
			</div>
			<div class="card bg-base-100 border border-base-300 p-4">
				<h2 class="font-bold mb-2">Pods ({pods.length})</h2>
				<ul class="space-y-1 text-sm">
					{#each pods as pod}
						<li class="flex justify-between">
							<span class="font-mono text-xs">{pod.namespace}/{pod.name}</span>
							<span class="badge badge-xs {pod.compliant ? 'badge-success' : 'badge-error'}">{pod.podStatus}</span>
						</li>
					{/each}
				</ul>
			</div>
		</div>
	{:else if section === 'gatekeeper'}
		<div class="grid grid-cols-1 lg:grid-cols-2 gap-4">
			<div class="card bg-base-100 border border-base-300 p-4 space-y-2">
				<h2 class="font-bold">Embedded Rego v1 Blueprints ({blueprints.length})</h2>
				{#each blueprints as bp}
					<details class="collapse collapse-arrow bg-base-200">
						<summary class="collapse-title text-sm font-medium">{bp.name}</summary>
						<div class="collapse-content">
							<pre class="text-xs overflow-x-auto">{bp.yaml}</pre>
						</div>
					</details>
				{/each}
			</div>
			<div class="card bg-base-100 border border-base-300 p-4 space-y-3">
				<h2 class="font-bold">Constraint Parameters (`JsonSchemaForm`)</h2>
				<JsonSchemaForm
					schema={{
						type: 'object',
						properties: {
							labels: { type: 'array', items: { type: 'string' }, description: 'Required Kubernetes labels' }
						}
					}}
					bind:value={gkParams}
				/>
			</div>
		</div>
	{:else if section === 'kubesec'}
		<div class="space-y-4">
			<YamlEditor bind:value={kubesecYaml} label="Kubernetes Pod / Deployment YAML (Scored Natively in Rust)" />
			<button type="button" class="btn btn-primary btn-sm" data-testid="kubesec-run-btn" onclick={runKubesec}>
				Score Manifest
			</button>
			{#each kubesecResults as res}
				<div class="card bg-base-100 border border-base-300 p-4">
					<div class="flex items-center justify-between">
						<h3 class="font-bold">{res.object}</h3>
						<span class="badge badge-lg {Number(res.score) >= 0 ? 'badge-success' : 'badge-error'}">
							Score: {res.score}
						</span>
					</div>
				</div>
			{/each}
		</div>
	{:else if section === 'falco'}
		<div class="flex justify-between items-center">
			<h2 class="font-bold">Falco Runtime Security Events ({falcoEvents.length})</h2>
			<a href={`/api/falco/download?clusterId=${clusterId}`} class="btn btn-outline btn-sm" data-testid="falco-download-csv">
				Download CSV
			</a>
		</div>
		<div class="overflow-x-auto bg-base-100 rounded-box border border-base-300">
			<table class="table table-sm table-zebra">
				<thead><tr><th>Priority</th><th>Rule</th><th>Namespace / Pod</th><th>Message</th></tr></thead>
				<tbody>
					{#each falcoEvents as ev}
						<tr>
							<td><span class="badge badge-warning badge-xs">{ev.priority}</span></td>
							<td class="font-medium text-xs">{ev.rule}</td>
							<td class="font-mono text-xs">{ev.namespace}/{ev.container}</td>
							<td class="text-xs opacity-80">{ev.message}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	{:else if section === 'kubebench'}
		<div class="card bg-base-100 border border-base-300 p-4 space-y-2">
			<h2 class="font-bold">CIS kube-bench Reports ({kubeBenchReports.length})</h2>
			{#if kubeBenchReports.length === 0}
				<p class="text-sm opacity-70">No kube-bench CIS reports ingested yet.</p>
			{:else}
				<ul class="space-y-2 text-xs">
					{#each kubeBenchReports as r}
						<li class="p-2 bg-base-200 rounded">{r.uuid} — {JSON.stringify(r.summary)}</li>
					{/each}
				</ul>
			{/if}
		</div>
	{:else if section === 'kubehunter'}
		<div class="card bg-base-100 border border-base-300 p-4 space-y-3">
			<h2 class="font-bold">Cluster Pentest (`trivy k8s` + legacy `kube-hunter`)</h2>
			{#if pentestManifest}
				<div class="bg-base-200 p-3 rounded font-mono text-xs">
					{pentestManifest.helmCommand}
				</div>
			{/if}
			<p class="text-xs opacity-70">Reports stored: {pentestReports.length}</p>
		</div>
	{:else if section === 'reports'}
		<ClusterReportsTab {clusterId} />
	{/if}
</div>
