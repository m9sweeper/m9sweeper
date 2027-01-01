<!--
  Cluster Summary tab: displays image/CVE/pod KPIs, zero-dep SVG severity & compliance charts,
  Kubernetes RBAC & Pod Security Admission (PSA) posture audit findings, and recent cluster events.
-->
<script lang="ts">
	import { api } from '../../lib/api/client';
	import { toast } from '../../lib/stores/toast.svelte';
	import { copilot } from '../../lib/stores/copilot.svelte';
	import SeverityBadge from '../../lib/components/SeverityBadge.svelte';
	import SvgChart from '../../lib/components/SvgChart.svelte';
	import Icon from '../../lib/components/Icon.svelte';
	import { formatDate } from '../../lib/utils/format';

	interface Props {
		clusterId: number;
	}

	interface PostureAuditData {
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
	}

	let { clusterId }: Props = $props();

	let images = $state<Array<Record<string, unknown>>>([]);
	let events = $state<Array<Record<string, unknown>>>([]);
	let podsSummary = $state({ compliant: 0, nonCompliant: 0, total: 0, compliancePercentage: 100 });
	let postureAudit = $state<PostureAuditData | null>(null);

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

	async function load(cid: number) {
		try {
			const [imgs, ev, ps, pa] = await Promise.all([
				api.get<Array<Record<string, unknown>>>(`/api/clusters/${cid}/images`),
				api.get<Array<Record<string, unknown>>>(`/api/clusters/${cid}/events`),
				api.get<{ compliant: number; nonCompliant: number; total: number; compliancePercentage: number }>(
					`/api/k8s-pods/summary?clusterId=${cid}`
				),
				api.get<PostureAuditData>(`/api/clusters/${cid}/posture-audit`).catch(() => null)
			]);
			images = imgs;
			events = ev;
			podsSummary = ps;
			postureAudit = pa;
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Failed to load cluster summary');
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
</script>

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
