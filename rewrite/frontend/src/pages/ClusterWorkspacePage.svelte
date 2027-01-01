<!--
  Cluster Workspace shell: displays the active cluster header and 10-tab navigation strip,
  delegating each security domain to its dedicated tab component under `./cluster/`.
-->
<script lang="ts">
	import { api } from '../lib/api/client';
	import { router } from '../lib/router.svelte';
	import { toast } from '../lib/stores/toast.svelte';
	import Icon, { type IconName } from '../lib/components/Icon.svelte';
	import ClusterSummaryTab from './cluster/ClusterSummaryTab.svelte';
	import ClusterInfoTab from './cluster/ClusterInfoTab.svelte';
	import ClusterImagesTab from './cluster/ClusterImagesTab.svelte';
	import ClusterWorkloadsTab from './cluster/ClusterWorkloadsTab.svelte';
	import ClusterGatekeeperTab from './cluster/ClusterGatekeeperTab.svelte';
	import ClusterKubesecTab from './cluster/ClusterKubesecTab.svelte';
	import ClusterFalcoTab from './cluster/ClusterFalcoTab.svelte';
	import ClusterBenchmarksTab from './cluster/ClusterBenchmarksTab.svelte';
	import ClusterReportsTab from './ClusterReportsTab.svelte';

	interface Props {
		clusterId: number;
		section: string;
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

	let cluster = $state<Record<string, unknown> | null>(null);

	async function loadClusterMeta(cid: number) {
		try {
			cluster = await api.get<Record<string, unknown>>(`/api/clusters/${cid}`);
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Failed to load cluster metadata');
		}
	}

	$effect(() => {
		void loadClusterMeta(clusterId);
	});

	$effect(() => {
		const onRefresh = () => void loadClusterMeta(clusterId);
		window.addEventListener('m9:refresh', onRefresh);
		return () => window.removeEventListener('m9:refresh', onRefresh);
	});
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

	<!-- Active Tab Content -->
	{#if section === 'summary'}
		<ClusterSummaryTab {clusterId} />
	{:else if section === 'info'}
		<ClusterInfoTab {clusterId} {cluster} onClusterUpdated={() => loadClusterMeta(clusterId)} />
	{:else if section === 'images'}
		<ClusterImagesTab {clusterId} />
	{:else if section === 'kubernetes-namespaces'}
		<ClusterWorkloadsTab {clusterId} />
	{:else if section === 'gatekeeper'}
		<ClusterGatekeeperTab {clusterId} />
	{:else if section === 'kubesec'}
		<ClusterKubesecTab />
	{:else if section === 'falco'}
		<ClusterFalcoTab {clusterId} />
	{:else if section === 'kubebench'}
		<ClusterBenchmarksTab {clusterId} mode="kubebench" />
	{:else if section === 'kubehunter'}
		<ClusterBenchmarksTab {clusterId} mode="kubehunter" />
	{:else if section === 'reports'}
		<ClusterReportsTab {clusterId} />
	{/if}
</div>
