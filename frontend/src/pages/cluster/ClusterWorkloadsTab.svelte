<!--
  Namespaces & Running Pods tab: displays synced cluster namespaces, running pod compliance,
  and a container image drill-down modal (containers, initContainers, ephemeralContainers).
-->
<script lang="ts">
	import { api } from '../../lib/api/client';
	import { toast } from '../../lib/stores/toast.svelte';
	import Modal from '../../lib/components/Modal.svelte';

	interface Props {
		clusterId: number;
	}

	let { clusterId }: Props = $props();

	let namespaces = $state<Array<Record<string, unknown>>>([]);
	let pods = $state<Array<Record<string, unknown>>>([]);
	let selectedPodDetail = $state<Record<string, unknown> | null>(null);

	async function load(cid: number) {
		try {
			const [ns, p] = await Promise.all([
				api.get<Array<Record<string, unknown>>>(`/api/namespaces?clusterId=${cid}`),
				api.get<Array<Record<string, unknown>>>(`/api/k8s-pods?clusterId=${cid}`)
			]);
			namespaces = ns;
			pods = p;
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Failed to load namespaces & pods');
		}
	}

	$effect(() => {
		void load(clusterId);
	});

	$effect(() => {
		const onRefresh = () => void load(clusterId);
		window.addEventListener('m9:refresh', onRefresh);
		return () => window.removeEventListener('m9:refresh', onRefresh);
	});

	async function openPodDetail(podName: string, ns: string) {
		selectedPodDetail = await api.get<Record<string, unknown>>(
			`/api/k8s-pods/${encodeURIComponent(podName)}?clusterId=${clusterId}&namespace=${encodeURIComponent(ns)}`
		);
	}
</script>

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

<Modal open={selectedPodDetail !== null} title="Pod Containers" onclose={() => (selectedPodDetail = null)}>
	{#if selectedPodDetail}
		<div class="space-y-2 text-xs">
			<div class="font-mono font-semibold">{selectedPodDetail.namespace}/{selectedPodDetail.name}</div>
			<pre class="bg-base-200 p-3 rounded overflow-x-auto max-h-64">{JSON.stringify(selectedPodDetail.containers ?? [], null, 2)}</pre>
		</div>
	{/if}
</Modal>
