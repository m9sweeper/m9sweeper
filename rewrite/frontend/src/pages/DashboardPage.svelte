<script lang="ts">
	import { onMount } from 'svelte';
	import { apiRequest } from '../lib/api/client';
	import { router } from '../lib/router.svelte';
	import SvgChart from '../lib/components/SvgChart.svelte';
	import RoleGate from '../lib/components/RoleGate.svelte';
	import { toasts } from '../lib/stores/toast.svelte';

	interface ClusterItem {
		id: number;
		name: string;
		groupId: number;
		isEnforcementEnabled: boolean;
		lastScannedAt: string | null;
	}

	let clusters = $state<ClusterItem[]>([]);
	let loading = $state(true);
	let search = $state('');

	let filtered = $derived(
		clusters.filter((c) => c.name.toLowerCase().includes(search.trim().toLowerCase()))
	);

	onMount(async () => {
		try {
			clusters = await apiRequest<ClusterItem[]>('/api/clusters');
		} catch (err) {
			toasts.push('error', err instanceof Error ? err.message : 'Failed to load clusters');
		} finally {
			loading = false;
		}
	});
</script>

<div class="space-y-6" data-testid="dashboard-page">
	<div class="flex flex-wrap items-center justify-between gap-3">
		<div>
			<h1 class="text-2xl font-bold">Cluster Dashboard</h1>
			<p class="text-sm opacity-70">Kubernetes 1.34–1.38 security posture overview</p>
		</div>
		<div class="flex items-center gap-2">
			<input
				type="search"
				placeholder="Search clusters..."
				class="input input-bordered input-sm"
				bind:value={search}
			/>
			<RoleGate allowed={['SUPER_ADMIN', 'ADMIN']}>
				<button
					type="button"
					class="btn btn-primary btn-sm"
					data-testid="add-cluster-btn"
					onclick={() => router.navigate('/private/org/clusters')}
				>
					+ Add Cluster
				</button>
			</RoleGate>
		</div>
	</div>

	<div class="grid grid-cols-1 md:grid-cols-2 gap-4">
		<SvgChart
			title="Cluster Enforcement Coverage"
			mode="donut"
			data={[
				{
					label: 'Enforced',
					value: clusters.filter((c) => c.isEnforcementEnabled).length,
					color: '#10b981'
				},
				{
					label: 'Monitor Only',
					value: clusters.filter((c) => !c.isEnforcementEnabled).length,
					color: '#64748b'
				}
			]}
		/>
		<SvgChart
			title="Active Clusters"
			mode="bar"
			data={[
				{ label: 'Total', value: clusters.length, color: '#3b82f6' },
				{
					label: 'Enforced',
					value: clusters.filter((c) => c.isEnforcementEnabled).length,
					color: '#10b981'
				}
			]}
		/>
	</div>

	{#if loading}
		<div class="flex justify-center py-12"><span class="loading loading-spinner loading-lg"></span></div>
	{:else if filtered.length === 0}
		<div class="alert">No clusters registered yet.</div>
	{:else}
		<div class="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-4">
			{#each filtered as cluster (cluster.id)}
				<button
					type="button"
					class="card bg-base-100 shadow-sm border border-base-300 text-left hover:border-primary transition"
					data-testid={`cluster-card-${cluster.id}`}
					onclick={() => router.navigate(`/private/clusters/${cluster.id}/summary`)}
				>
					<div class="card-body p-4">
						<div class="flex items-center justify-between">
							<h2 class="card-title text-lg">{cluster.name}</h2>
							<span class="badge badge-sm {cluster.isEnforcementEnabled ? 'badge-success' : 'badge-ghost'}">
								{cluster.isEnforcementEnabled ? 'Enforced' : 'Monitor'}
							</span>
						</div>
						<p class="text-xs opacity-60">Cluster #{cluster.id} · Group #{cluster.groupId}</p>
					</div>
				</button>
			{/each}
		</div>
	{/if}
</div>
