<!--
  Cluster Benchmarks tab: renders either CIS Kubernetes Benchmarks (kube-bench) or
  Cluster Pentest (m9-trawler trivy-k8s + legacy kube-hunter compatibility).
-->
<script lang="ts">
	import { api } from '../../lib/api/client';
	import { toast } from '../../lib/stores/toast.svelte';
	import { formatDate } from '../../lib/utils/format';

	interface Props {
		clusterId: number;
		mode: 'kubebench' | 'kubehunter';
	}

	let { clusterId, mode }: Props = $props();

	let kubeBenchReports = $state<Array<Record<string, unknown>>>([]);
	let benchOptions = $state<string[]>([]);
	let selectedBenchTarget = $state('eks');
	let pentestReports = $state<Array<Record<string, unknown>>>([]);
	let pentestManifest = $state<Record<string, string> | null>(null);

	async function load(cid: number, m: 'kubebench' | 'kubehunter') {
		try {
			if (m === 'kubebench') {
				const [rep, opts] = await Promise.all([
					api.get<Array<Record<string, unknown>>>(`/api/kube-bench/cluster/${cid}`),
					api.get<string[]>('/api/kube-bench/config/get-options')
				]);
				kubeBenchReports = rep;
				benchOptions = opts;
			} else {
				const [rep, man] = await Promise.all([
					api.get<Array<Record<string, unknown>>>(`/api/cluster-pentest/${cid}`),
					api.get<Record<string, string>>('/api/cluster-pentest/config/manifest')
				]);
				pentestReports = rep;
				pentestManifest = man;
			}
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Failed to load benchmark reports');
		}
	}

	$effect(() => {
		void load(clusterId, mode);
	});

	$effect(() => {
		const onRefresh = () => void load(clusterId, mode);
		window.addEventListener('m9:refresh', onRefresh);
		return () => window.removeEventListener('m9:refresh', onRefresh);
	});
</script>

{#if mode === 'kubebench'}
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
{:else}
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
{/if}
