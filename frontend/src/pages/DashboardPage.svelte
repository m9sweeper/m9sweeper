<script lang="ts">
	import { onMount } from 'svelte';
	import { api } from '../lib/api/client';
	import { router } from '../lib/router.svelte';
	import SvgChart from '../lib/components/SvgChart.svelte';
	import RoleGate from '../lib/components/RoleGate.svelte';
	import Modal from '../lib/components/Modal.svelte';
	import Icon from '../lib/components/Icon.svelte';
	import { toasts } from '../lib/stores/toast.svelte';
	import { formatDate } from '../lib/utils/format';

	interface ClusterGroup {
		id: number;
		name: string;
	}

	interface ClusterItem {
		id: number;
		name: string;
		groupId: number;
		ipAddress?: string;
		isEnforcementEnabled: boolean;
		isImageScanningEnforcementEnabled?: boolean;
		lastScannedAt: string | null;
	}

	let groups = $state<ClusterGroup[]>([]);
	let clusters = $state<ClusterItem[]>([]);
	let activeGroupId = $state<number | null>(null);
	let loading = $state(true);
	let search = $state('');

	// Modals
	let groupModalOpen = $state(false);
	let newGroupName = $state('');

	let clusterModalOpen = $state(false);
	let newClusterName = $state('');
	let newClusterGroupId = $state(1);
	let newClusterServer = $state('');
	let newClusterToken = $state('');
	let newClusterKubeconfig = $state('');
	let saTestResult = $state<{ valid: boolean; k8sVersion?: string; error?: string } | null>(null);
	let testingSa = $state(false);

	let filtered = $derived(
		clusters.filter((c) => {
			if (activeGroupId !== null && c.groupId !== activeGroupId) return false;
			if (search.trim() && !c.name.toLowerCase().includes(search.trim().toLowerCase())) return false;
			return true;
		})
	);

	let enforcedCount = $derived(clusters.filter((c) => c.isEnforcementEnabled).length);
	let scanEnforcedCount = $derived(clusters.filter((c) => c.isImageScanningEnforcementEnabled).length);

	async function loadAll() {
		loading = true;
		try {
			const [g, c] = await Promise.all([
				api.get<ClusterGroup[]>('/api/cluster-groups'),
				api.get<ClusterItem[]>('/api/clusters')
			]);
			groups = g;
			clusters = c;
			if (g.length > 0 && !g.some((x) => x.id === newClusterGroupId)) {
				newClusterGroupId = g[0].id;
			}
		} catch (err) {
			toasts.push('error', err instanceof Error ? err.message : 'Failed to load clusters');
		} finally {
			loading = false;
		}
	}

	onMount(() => {
		void loadAll();
	});

	async function createGroup(e: Event) {
		e.preventDefault();
		try {
			await api.post('/api/cluster-groups', { name: newGroupName.trim() });
			newGroupName = '';
			groupModalOpen = false;
			toasts.push('success', 'Cluster group created');
			await loadAll();
		} catch (err) {
			toasts.push('error', err instanceof Error ? err.message : 'Failed to create group');
		}
	}

	async function testConnection() {
		testingSa = true;
		saTestResult = null;
		try {
			saTestResult = await api.post('/api/clusters/test-service-account', {
				server: newClusterServer,
				token: newClusterToken
			});
		} catch (err) {
			saTestResult = { valid: false, error: err instanceof Error ? err.message : 'Test failed' };
		} finally {
			testingSa = false;
		}
	}

	async function createCluster(e: Event) {
		e.preventDefault();
		try {
			await api.post('/api/clusters', {
				name: newClusterName.trim(),
				groupId: Number(newClusterGroupId),
				ipAddress: newClusterServer.trim(),
				kubeConfig: newClusterKubeconfig.trim() || null
			});
			newClusterName = '';
			newClusterServer = '';
			newClusterToken = '';
			newClusterKubeconfig = '';
			saTestResult = null;
			clusterModalOpen = false;
			toasts.push('success', 'Cluster added');
			await loadAll();
		} catch (err) {
			toasts.push('error', err instanceof Error ? err.message : 'Failed to add cluster');
		}
	}

	function groupName(gid: number): string {
		return groups.find((g) => g.id === gid)?.name ?? `Group #${gid}`;
	}
</script>

<div class="space-y-6" data-testid="dashboard-page">
	<!-- Page Header -->
	<div class="flex flex-wrap items-center justify-between gap-4">
		<div>
			<h1 class="text-2xl font-extrabold tracking-tight">Cluster Dashboard</h1>
			<p class="text-sm opacity-65">Real-time Kubernetes 1.34–1.38 security posture & admission enforcement</p>
		</div>
		<div class="flex flex-wrap items-center gap-2">
			<label class="input input-bordered input-sm flex items-center gap-2 w-52">
				<Icon name="search" class="w-3.5 h-3.5 opacity-60" />
				<input type="search" placeholder="Search clusters..." class="grow" bind:value={search} />
			</label>
			<RoleGate allowed={['SUPER_ADMIN', 'ADMIN']}>
				<button
					type="button"
					class="btn btn-outline btn-sm gap-1.5"
					data-testid="add-group-btn"
					onclick={() => (groupModalOpen = true)}
				>
					<Icon name="plus" class="w-3.5 h-3.5" /> Group
				</button>
				<button
					type="button"
					class="btn btn-primary btn-sm gap-1.5"
					data-testid="add-cluster-btn"
					onclick={() => (clusterModalOpen = true)}
				>
					<Icon name="plus" class="w-3.5 h-3.5" /> Add Cluster
				</button>
			</RoleGate>
		</div>
	</div>

	<!-- KPI Strip -->
	<div class="grid grid-cols-2 lg:grid-cols-4 gap-4">
		<div class="m9-card p-4">
			<div class="text-xs font-semibold uppercase tracking-wider opacity-60">Total Clusters</div>
			<div class="text-3xl font-extrabold tabular-nums mt-1">{clusters.length}</div>
			<div class="text-xs opacity-60 mt-1">{groups.length} cluster group(s)</div>
		</div>
		<div class="m9-card p-4">
			<div class="text-xs font-semibold uppercase tracking-wider opacity-60">Webhook Enforced</div>
			<div class="text-3xl font-extrabold tabular-nums mt-1 text-success">{enforcedCount}</div>
			<div class="text-xs opacity-60 mt-1">
				{clusters.length > 0 ? Math.round((enforcedCount / clusters.length) * 100) : 0}% active protection
			</div>
		</div>
		<div class="m9-card p-4">
			<div class="text-xs font-semibold uppercase tracking-wider opacity-60">Image Scan Policy</div>
			<div class="text-3xl font-extrabold tabular-nums mt-1 text-primary">{scanEnforcedCount}</div>
			<div class="text-xs opacity-60 mt-1">Trivy admission gates</div>
		</div>
		<div class="m9-card p-4">
			<div class="text-xs font-semibold uppercase tracking-wider opacity-60">Monitor Mode</div>
			<div class="text-3xl font-extrabold tabular-nums mt-1 text-warning">
				{Math.max(0, clusters.length - enforcedCount)}
			</div>
			<div class="text-xs opacity-60 mt-1">Audit without blocking</div>
		</div>
	</div>

	<!-- Charts Row -->
	<div class="grid grid-cols-1 md:grid-cols-2 gap-4">
		<SvgChart
			title="Admission Webhook Enforcement Coverage"
			mode="donut"
			data={[
				{ label: 'Enforced', value: enforcedCount, color: '#10b981' },
				{ label: 'Monitor Only', value: Math.max(0, clusters.length - enforcedCount), color: '#64748b' }
			]}
		/>
		<SvgChart
			title="Cluster Security Controls"
			mode="bar"
			data={[
				{ label: 'Clusters', value: clusters.length, color: '#3b82f6' },
				{ label: 'Webhook', value: enforcedCount, color: '#10b981' },
				{ label: 'Scan Gate', value: scanEnforcedCount, color: '#8b5cf6' }
			]}
		/>
	</div>

	<!-- Group Filter Pills -->
	{#if groups.length > 0}
		<div class="flex flex-wrap items-center gap-2">
			<button
				type="button"
				class="btn btn-xs {activeGroupId === null ? 'btn-primary' : 'btn-ghost'}"
				onclick={() => (activeGroupId = null)}
			>
				All Groups ({clusters.length})
			</button>
			{#each groups as g}
				<button
					type="button"
					class="btn btn-xs {activeGroupId === g.id ? 'btn-primary' : 'btn-ghost'}"
					onclick={() => (activeGroupId = g.id)}
				>
					{g.name} ({clusters.filter((c) => c.groupId === g.id).length})
				</button>
			{/each}
		</div>
	{/if}

	<!-- Cluster Grid -->
	{#if loading}
		<div class="flex justify-center py-12"><span class="loading loading-spinner loading-lg text-primary"></span></div>
	{:else if filtered.length === 0}
		<div class="m9-card p-8 text-center space-y-2">
			<p class="font-semibold">No matching clusters found</p>
			<p class="text-xs opacity-65">Add a Kubernetes 1.34–1.38 cluster to begin scanning workloads and enforcing policies.</p>
		</div>
	{:else}
		<div class="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-4">
			{#each filtered as cluster (cluster.id)}
				<div
					class="m9-card-hover p-5 flex flex-col justify-between gap-4"
					data-testid={`cluster-card-${cluster.id}`}
				>
					<div class="space-y-2">
						<div class="flex items-start justify-between gap-2">
							<button
								type="button"
								class="text-left group"
								onclick={() => router.navigate(`/private/clusters/${cluster.id}/summary`)}
							>
								<h2 class="font-bold text-lg group-hover:text-primary transition-colors flex items-center gap-2">
									<Icon name="cluster" class="w-4 h-4 text-primary shrink-0" />
									{cluster.name}
								</h2>
								<p class="text-xs opacity-60 mt-0.5">{groupName(cluster.groupId)} · ID #{cluster.id}</p>
							</button>
							<span
								class="badge badge-sm font-semibold {cluster.isEnforcementEnabled
									? 'badge-success badge-soft'
									: 'badge-ghost'}"
							>
								{cluster.isEnforcementEnabled ? 'Enforced' : 'Monitor'}
							</span>
						</div>
						<div class="text-xs opacity-65">
							Last synced: {cluster.lastScannedAt ? formatDate(cluster.lastScannedAt) : 'Pending initial sync'}
						</div>
					</div>

					<div class="flex flex-wrap gap-1.5 pt-3 border-t border-base-200">
						<button
							type="button"
							class="btn btn-xs btn-primary btn-soft"
							onclick={() => router.navigate(`/private/clusters/${cluster.id}/summary`)}
						>
							Summary
						</button>
						<button
							type="button"
							class="btn btn-xs btn-ghost"
							onclick={() => router.navigate(`/private/clusters/${cluster.id}/images`)}
						>
							Images
						</button>
						<button
							type="button"
							class="btn btn-xs btn-ghost"
							onclick={() => router.navigate(`/private/clusters/${cluster.id}/kubesec`)}
						>
							Kubesec
						</button>
						<button
							type="button"
							class="btn btn-xs btn-ghost"
							onclick={() => router.navigate(`/private/clusters/${cluster.id}/reports`)}
						>
							Reports
						</button>
					</div>
				</div>
			{/each}
		</div>
	{/if}
</div>

<!-- Create Cluster Group Modal -->
<Modal open={groupModalOpen} title="Create Cluster Group" onclose={() => (groupModalOpen = false)}>
	<form class="space-y-3" onsubmit={createGroup}>
		<label class="form-control">
			<span class="label-text text-xs font-semibold">Group Name</span>
			<input class="input input-bordered input-sm" placeholder="e.g. Production Clusters" required bind:value={newGroupName} />
		</label>
		<div class="flex justify-end gap-2 pt-2">
			<button type="button" class="btn btn-ghost btn-sm" onclick={() => (groupModalOpen = false)}>Cancel</button>
			<button type="submit" class="btn btn-primary btn-sm">Create Group</button>
		</div>
	</form>
</Modal>

<!-- Add Cluster Wizard Modal -->
<Modal open={clusterModalOpen} title="Add Kubernetes Cluster" onclose={() => (clusterModalOpen = false)}>
	<form class="space-y-3" onsubmit={createCluster}>
		<div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
			<label class="form-control">
				<span class="label-text text-xs font-semibold">Cluster Name</span>
				<input class="input input-bordered input-sm" placeholder="prod-eks-us-east-1" required bind:value={newClusterName} />
			</label>
			<label class="form-control">
				<span class="label-text text-xs font-semibold">Cluster Group</span>
				<select class="select select-bordered select-sm" bind:value={newClusterGroupId}>
					{#each groups as g}
						<option value={g.id}>{g.name}</option>
					{/each}
				</select>
			</label>
		</div>
		<label class="form-control">
			<span class="label-text text-xs font-semibold">Kubernetes API Server URL (optional for in-cluster)</span>
			<input class="input input-bordered input-sm font-mono" placeholder="https://10.0.0.1:6443" bind:value={newClusterServer} />
		</label>
		<label class="form-control">
			<span class="label-text text-xs font-semibold">Service Account Token (for Connection Test)</span>
			<input type="password" class="input input-bordered input-sm font-mono" placeholder="eyJhbGci..." bind:value={newClusterToken} />
		</label>
		{#if newClusterServer && newClusterToken}
			<div class="flex items-center gap-3">
				<button type="button" class="btn btn-outline btn-xs" disabled={testingSa} onclick={testConnection}>
					{testingSa ? 'Testing...' : 'Test Service Account'}
				</button>
				{#if saTestResult}
					<span class="text-xs {saTestResult.valid ? 'text-success' : 'text-error'}">
						{saTestResult.valid ? `Connected (${saTestResult.k8sVersion})` : saTestResult.error}
					</span>
				{/if}
			</div>
		{/if}
		<label class="form-control">
			<span class="label-text text-xs font-semibold">Kubeconfig YAML (encrypted at rest with XChaCha20-Poly1305)</span>
			<textarea
				class="textarea textarea-bordered font-mono text-xs"
				rows="4"
				placeholder="Optional — leave empty to use in-cluster ServiceAccount"
				bind:value={newClusterKubeconfig}
			></textarea>
		</label>
		<div class="flex justify-end gap-2 pt-2">
			<button type="button" class="btn btn-ghost btn-sm" onclick={() => (clusterModalOpen = false)}>Cancel</button>
			<button type="submit" class="btn btn-primary btn-sm">Add Cluster</button>
		</div>
	</form>
</Modal>
