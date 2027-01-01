<script lang="ts">
	import { api } from '../lib/api/client';
	import { toast } from '../lib/stores/toast.svelte';
	import DateRangePicker from '../lib/components/DateRangePicker.svelte';
	import SeverityBadge from '../lib/components/SeverityBadge.svelte';
	import SvgChart from '../lib/components/SvgChart.svelte';
	import Icon from '../lib/components/Icon.svelte';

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

	let activeReport = $state('worst-images');
	let reportRows = $state<Array<Record<string, unknown>>>([]);
	let diffSummary = $state<Record<string, unknown> | null>(null);
	let loading = $state(false);
	let startDate = $state(new Date(Date.now() - 7 * 86400_000).toISOString().slice(0, 10));
	let endDate = $state(new Date().toISOString().slice(0, 10));
	let diffTotals = $derived((diffSummary?.currentTotals ?? {}) as Record<string, number>);
	let diffAdded = $derived((diffSummary?.added ?? []) as Array<Record<string, unknown>>);
	let diffFixed = $derived((diffSummary?.fixed ?? []) as Array<Record<string, unknown>>);
	let diffPersisted = $derived(Number(diffSummary?.persistedCount ?? 0));
	let clusterDrift = $derived((diffSummary?.clusterDrift ?? []) as Array<Record<string, unknown>>);

	let vizTotals = $derived.by(() => {
		let crit = 0,
			high = 0,
			med = 0,
			low = 0;
		for (const r of reportRows) {
			crit += Number(r.critical ?? 0);
			high += Number(r.major ?? 0);
			med += Number(r.medium ?? 0);
			low += Number(r.low ?? 0);
		}
		return [
			{ label: 'Critical', value: crit, color: '#ef4444' },
			{ label: 'High', value: high, color: '#f59e0b' },
			{ label: 'Medium', value: med, color: '#3b82f6' },
			{ label: 'Low', value: low, color: '#64748b' }
		];
	});

	async function loadReport(cid: number, rep: string) {
		activeReport = rep;
		loading = true;
		diffSummary = null;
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
				diffSummary = await api.get<Record<string, unknown>>(
					`/api/reports/vulnerability-difference?clusterId=${cid}&startDate=${startDate}&endDate=${endDate}`
				);
				reportRows = [];
			} else {
				reportRows = [];
			}
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Report load failed');
		} finally {
			loading = false;
		}
	}

	$effect(() => {
		void loadReport(clusterId, activeReport);
	});
</script>

<div class="space-y-4">
	<div class="flex flex-wrap items-center justify-between gap-2">
		<div class="flex flex-wrap gap-1.5">
			{#each REPORTS as r}
				<button
					type="button"
					class="btn btn-xs {activeReport === r.id ? 'btn-primary' : 'btn-outline border-base-300'}"
					onclick={() => loadReport(clusterId, r.id)}
				>
					{r.label}
				</button>
			{/each}
		</div>
		{#if activeReport !== 'security-audit-report'}
			<div class="flex items-center gap-1.5">
				<a
					href={`/api/reports/sarif?clusterId=${clusterId}`}
					class="btn btn-outline btn-primary btn-xs gap-1.5"
					data-testid="download-sarif-btn"
				>
					<Icon name="download" class="w-3.5 h-3.5" /> SARIF 2.1.0
				</a>
				<a
					href={`/api/reports/vulnerability-export/download?clusterId=${clusterId}`}
					class="btn btn-outline btn-xs gap-1.5"
				>
					<Icon name="download" class="w-3.5 h-3.5" /> Export CSV
				</a>
			</div>
		{/if}
	</div>

	{#if activeReport === 'vulnerability-difference-by-date'}
		<DateRangePicker bind:startDate bind:endDate onchange={() => loadReport(clusterId, activeReport)} />
	{/if}

	{#if loading}
		<div class="py-10 text-center"><span class="loading loading-spinner loading-md text-primary"></span></div>
	{:else if activeReport === 'security-audit-report'}
		<div class="m9-card p-6 space-y-4 max-w-2xl">
			<div class="flex items-start gap-3">
				<div class="w-10 h-10 rounded-xl bg-primary/10 text-primary flex items-center justify-center shrink-0">
					<Icon name="reports" class="w-5 h-5" />
				</div>
				<div>
					<h3 class="font-bold text-lg">Executive Security Audit Report</h3>
					<p class="text-sm opacity-70 mt-1">
						Generates a print-ready (PDF / HTML) executive summary combining Cluster Posture,
						Trivy CVE totals, Kubesec scores, CIS kube-bench, Falco runtime anomalies, and Cluster Pentest findings.
					</p>
				</div>
			</div>
			<div class="flex gap-2">
				<a
					href={`/api/reports/security-audit-report?clusterId=${clusterId}`}
					target="_blank"
					rel="noreferrer"
					class="btn btn-primary btn-sm gap-1.5"
				>
					<Icon name="download" class="w-4 h-4" /> Open Printable Report
				</a>
				<a
					href={`/api/reports/security-audit-report?clusterId=${clusterId}&format=json`}
					target="_blank"
					rel="noreferrer"
					class="btn btn-outline btn-sm"
				>
					View JSON
				</a>
			</div>
		</div>
	{:else if activeReport === 'vulnerability-visualization'}
		<div class="grid grid-cols-1 md:grid-cols-2 gap-4">
			<SvgChart title="Running Images — Severity Breakdown" data={vizTotals} mode="bar" />
			<SvgChart
				title="Critical vs Other CVEs"
				data={[
					{ label: 'Critical', value: vizTotals[0].value, color: '#ef4444' },
					{ label: 'High/Med/Low', value: vizTotals[1].value + vizTotals[2].value + vizTotals[3].value, color: '#3b82f6' }
				]}
				mode="donut"
			/>
		</div>
	{:else if activeReport === 'vulnerability-difference-by-date' && diffSummary}
		<div class="space-y-4" data-testid="drift-diff-panel">
			<div class="grid grid-cols-2 sm:grid-cols-4 gap-3">
				<div class="m9-card p-4"><div class="text-xs opacity-60">Critical</div><div class="text-2xl font-bold text-error tabular-nums">{diffTotals.critical ?? 0}</div></div>
				<div class="m9-card p-4"><div class="text-xs opacity-60">High / Major</div><div class="text-2xl font-bold text-warning tabular-nums">{diffTotals.major ?? 0}</div></div>
				<div class="m9-card p-4"><div class="text-xs opacity-60">Added / Fixed</div><div class="text-2xl font-bold tabular-nums"><span class="text-error">+{diffAdded.length}</span> / <span class="text-success">-{diffFixed.length}</span></div></div>
				<div class="m9-card p-4"><div class="text-xs opacity-60">Persisted CVEs</div><div class="text-2xl font-bold text-info tabular-nums">{diffPersisted}</div></div>
			</div>

			{#if diffAdded.length > 0 || diffFixed.length > 0}
				<div class="grid grid-cols-1 lg:grid-cols-2 gap-4">
					<div class="m9-card overflow-x-auto">
						<div class="px-4 py-2.5 border-b border-base-200 font-semibold text-xs uppercase text-error">Newly Introduced CVEs ({diffAdded.length})</div>
						<table class="table table-xs table-zebra">
							<thead><tr><th>Image</th><th>CVE</th><th>Severity</th><th>Package</th></tr></thead>
							<tbody>
								{#each diffAdded as item}
									<tr>
										<td class="font-mono text-[11px]">{item.image}</td>
										<td class="font-mono font-semibold">{item.cve}</td>
										<td><SeverityBadge severity={String(item.severity ?? 'LOW')} /></td>
										<td class="text-xs">{item.packageName}</td>
									</tr>
								{/each}
							</tbody>
						</table>
					</div>
					<div class="m9-card overflow-x-auto">
						<div class="px-4 py-2.5 border-b border-base-200 font-semibold text-xs uppercase text-success">Remediated / Fixed CVEs ({diffFixed.length})</div>
						<table class="table table-xs table-zebra">
							<thead><tr><th>Image</th><th>CVE</th><th>Severity</th><th>Package</th></tr></thead>
							<tbody>
								{#each diffFixed as item}
									<tr>
										<td class="font-mono text-[11px]">{item.image}</td>
										<td class="font-mono font-semibold">{item.cve}</td>
										<td><SeverityBadge severity={String(item.severity ?? 'LOW')} /></td>
										<td class="text-xs">{item.packageName}</td>
									</tr>
								{/each}
							</tbody>
						</table>
					</div>
				</div>
			{/if}

			{#if clusterDrift.length > 0}
				<div class="m9-card overflow-x-auto">
					<div class="px-4 py-2.5 border-b border-base-200 font-semibold text-xs uppercase opacity-75">Multi-Cluster Live Posture Drift Comparison</div>
					<table class="table table-xs table-zebra">
						<thead><tr><th>Cluster</th><th>Images</th><th>Critical</th><th>High</th><th>Pod Compliance</th></tr></thead>
						<tbody>
							{#each clusterDrift as cd}
								<tr>
									<td class="font-semibold text-xs">{cd.clusterName}</td>
									<td class="tabular-nums">{cd.images}</td>
									<td><SeverityBadge severity="CRITICAL" count={Number(cd.critical ?? 0)} /></td>
									<td><SeverityBadge severity="HIGH" count={Number(cd.major ?? 0)} /></td>
									<td class="font-mono text-xs">{cd.compliantPods}/{cd.totalPods}</td>
								</tr>
							{/each}
						</tbody>
					</table>
				</div>
			{/if}
		</div>
	{:else if reportRows.length === 0}
		<div class="m9-card p-8 text-center text-sm opacity-70">
			No report rows recorded for this cluster yet. Run an image scan or historical snapshot to populate data.
		</div>
	{:else}
		<div class="m9-card overflow-x-auto">
			<table class="table table-sm table-zebra">
				<thead>
					<tr>
						{#if activeReport === 'vulnerability-export'}
							<th>Image</th><th>CVE</th><th>Severity</th><th>Package</th><th>Installed → Fixed</th>
						{:else if activeReport === 'historical-vulnerabilities' || activeReport === 'vulnerability-difference-over-time'}
							<th>Date</th><th>Critical</th><th>High</th><th>Medium</th><th>Low</th>
						{:else}
							<th>Image</th><th>Critical</th><th>High</th><th>Medium</th><th>Low</th>
						{/if}
					</tr>
				</thead>
				<tbody>
					{#each reportRows as row}
						<tr>
							{#if activeReport === 'vulnerability-export'}
								<td class="font-mono text-xs">{row.image}</td>
								<td class="font-mono text-xs font-semibold">{row.cve}</td>
								<td><SeverityBadge severity={String(row.severity ?? 'LOW')} /></td>
								<td class="text-xs">{row.packageName}</td>
								<td class="font-mono text-xs">{row.installedVersion} → {row.fixedVersion || 'unfixed'}</td>
							{:else if activeReport === 'historical-vulnerabilities' || activeReport === 'vulnerability-difference-over-time'}
								<td class="font-mono text-xs">{row.date}</td>
								<td><SeverityBadge severity="CRITICAL" count={Number(row.critical ?? 0)} /></td>
								<td><SeverityBadge severity="HIGH" count={Number(row.major ?? 0)} /></td>
								<td><SeverityBadge severity="MEDIUM" count={Number(row.medium ?? 0)} /></td>
								<td><SeverityBadge severity="LOW" count={Number(row.low ?? 0)} /></td>
							{:else}
								<td class="font-mono text-xs">{row.image}</td>
								<td><SeverityBadge severity="CRITICAL" count={Number(row.critical ?? 0)} /></td>
								<td><SeverityBadge severity="HIGH" count={Number(row.major ?? 0)} /></td>
								<td><SeverityBadge severity="MEDIUM" count={Number(row.medium ?? 0)} /></td>
								<td><SeverityBadge severity="LOW" count={Number(row.low ?? 0)} /></td>
							{/if}
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	{/if}
</div>
