<!--
  Cluster Info tab: 6-component live readiness probes, admission & image scanning enforcement toggles,
  and one-click copyable Helm install commands for Gatekeeper and Falco.
-->
<script lang="ts">
	import { api } from '../../lib/api/client';
	import { toast } from '../../lib/stores/toast.svelte';
	import { copilot } from '../../lib/stores/copilot.svelte';
	import RoleGate from '../../lib/components/RoleGate.svelte';
	import Icon from '../../lib/components/Icon.svelte';
	import { formatDate } from '../../lib/utils/format';

	interface Props {
		clusterId: number;
		cluster: Record<string, unknown> | null;
		onClusterUpdated: () => Promise<void>;
	}

	let { clusterId, cluster, onClusterUpdated }: Props = $props();

	let healthProbes = $state<Record<string, any> | null>(null);
	let probesLoading = $state(false);

	async function loadProbes(cid: number) {
		probesLoading = true;
		healthProbes = await api
			.get<Record<string, any>>(`/api/clusters/${cid}/health-probes`)
			.catch(() => null);
		probesLoading = false;
	}

	$effect(() => {
		void loadProbes(clusterId);
	});

	$effect(() => {
		const onRefresh = () => void loadProbes(clusterId);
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
		await onClusterUpdated();
		await loadProbes(clusterId);
	}

	async function toggleImageScanning(enabled: boolean) {
		await api.put(`/api/clusters/${clusterId}/activate-image-scanning-enforcement`, { value: enabled });
		toast.push('success', `Image scanning enforcement ${enabled ? 'enabled' : 'disabled'}`);
		await onClusterUpdated();
		await loadProbes(clusterId);
	}
</script>

<div class="space-y-5">
	<div class="m9-card p-5 space-y-4">
		<div class="flex flex-wrap items-center justify-between gap-2">
			<div>
				<h2 class="font-bold text-lg">Live Component Health Probes</h2>
				<p class="text-xs opacity-65">Real-time connectivity &amp; readiness across Kubernetes API, Admission Webhook TLS, Trawler, Gatekeeper, Falco, and Benchmarks</p>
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
						<span class="font-semibold text-xs">6. CIS &amp; Cluster Pentest</span>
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
			<h2 class="font-bold text-base">Enforcement &amp; Admission Controls</h2>
			<RoleGate allowed={['SUPER_ADMIN', 'ADMIN']}>
				<div class="flex items-center justify-between p-3 rounded-lg bg-base-200/60">
					<div>
						<div class="font-semibold text-sm">Validating Admission Webhook (AdmissionReview v1)</div>
						<div class="text-xs opacity-65">Inspects containers, initContainers &amp; ephemeralContainers at admission time</div>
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
