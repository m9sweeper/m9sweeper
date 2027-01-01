<script lang="ts">
	import { api } from '../lib/api/client';
	import { toast } from '../lib/stores/toast.svelte';
	import DateRangePicker from '../lib/components/DateRangePicker.svelte';

	interface Props {
		clusterId: number;
	}

	let { clusterId }: Props = $props();

	const REPORTS = [
		{ id: 'vulnerability-export', label: 'Vulnerability Export' },
		{ id: 'running-vulnerabilities', label: 'Running Vulnerabilities' },
		{ id: 'historical-vulnerabilities', label: 'Historical Vulnerabilities' },
		{ id: 'vulnerability-visualization', label: 'Visualization' },
		{ id: 'worst-images', label: 'Worst Images' },
		{ id: 'vulnerability-difference-over-time', label: 'Diff Over Time' },
		{ id: 'vulnerability-difference-by-date', label: 'Diff By Date' },
		{ id: 'security-audit-report', label: 'Security Audit Report' }
	];

	let activeReport = $state('vulnerability-export');
	let reportRows = $state<Array<Record<string, unknown>>>([]);
	let startDate = $state(new Date(Date.now() - 7 * 86400_000).toISOString().slice(0, 10));
	let endDate = $state(new Date().toISOString().slice(0, 10));

	async function loadReport(cid: number, rep: string) {
		activeReport = rep;
		try {
			if (rep === 'vulnerability-export') {
				reportRows = await api.get(`/api/reports/vulnerability-export?clusterId=${cid}`);
			} else if (rep === 'running-vulnerabilities' || rep === 'vulnerability-visualization') {
				reportRows = await api.get(`/api/reports/running-vulnerabilities?clusterId=${cid}`);
			} else if (rep === 'historical-vulnerabilities' || rep === 'vulnerability-difference-over-time') {
				reportRows = await api.get(`/api/reports/historical-vulnerabilities?clusterId=${cid}`);
			} else if (rep === 'worst-images') {
				reportRows = await api.get(`/api/reports/worst-images?clusterId=${cid}&limit=20`);
			} else if (rep === 'vulnerability-difference-by-date') {
				const diff = await api.get<Record<string, unknown>>(
					`/api/reports/vulnerability-difference?clusterId=${cid}&startDate=${startDate}&endDate=${endDate}`
				);
				reportRows = [diff];
			} else {
				reportRows = [];
			}
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Report load failed');
		}
	}

	$effect(() => {
		void loadReport(clusterId, activeReport);
	});
</script>

<div class="space-y-4">
	<div class="flex flex-wrap gap-2">
		{#each REPORTS as r}
			<button
				type="button"
				class="btn btn-xs {activeReport === r.id ? 'btn-primary' : 'btn-outline'}"
				onclick={() => loadReport(clusterId, r.id)}
			>
				{r.label}
			</button>
		{/each}
	</div>

	{#if activeReport === 'vulnerability-difference-by-date'}
		<DateRangePicker bind:startDate bind:endDate onchange={() => loadReport(clusterId, activeReport)} />
	{/if}

	{#if activeReport === 'security-audit-report'}
		<div class="card bg-base-100 border border-base-300 p-4 space-y-3">
			<h3 class="font-bold">Executive Security Audit Report</h3>
			<p class="text-sm opacity-80">
				Printable HTML/PDF executive report combining Trivy CVEs, Kubesec, kube-bench, Falco, and Cluster Pentest.
			</p>
			<a
				href={`/api/reports/security-audit-report?clusterId=${clusterId}`}
				target="_blank"
				rel="noreferrer"
				class="btn btn-primary btn-sm w-fit"
			>
				Open Printable Report
			</a>
		</div>
	{:else}
		<div class="flex justify-end">
			<a href={`/api/reports/vulnerability-export/download?clusterId=${clusterId}`} class="btn btn-outline btn-xs">
				Download CSV
			</a>
		</div>
		<pre class="bg-base-200 p-3 rounded text-xs overflow-x-auto max-h-96">{JSON.stringify(reportRows, null, 2)}</pre>
	{/if}
</div>
