<!--
  Project Falco Runtime Security tab: filterable runtime alerts table, CSV export, per-cluster
  email notification & throttle settings, Falcosidekick webhook snippet, and related-anomaly modal.
-->
<script lang="ts">
	import { api } from '../../lib/api/client';
	import { toast } from '../../lib/stores/toast.svelte';
	import RoleGate from '../../lib/components/RoleGate.svelte';
	import SeverityBadge from '../../lib/components/SeverityBadge.svelte';
	import Modal from '../../lib/components/Modal.svelte';
	import Icon from '../../lib/components/Icon.svelte';
	import { formatDate } from '../../lib/utils/format';

	interface Props {
		clusterId: number;
	}

	const FALCO_SEVERITIES = ['Emergency', 'Alert', 'Critical', 'Error', 'Warning', 'Notice'];

	let { clusterId }: Props = $props();

	let falcoEvents = $state<Array<Record<string, unknown>>>([]);
	let falcoSettings = $state<Record<string, unknown> | null>(null);
	let falcoPriorityFilter = $state('');
	let selectedFalcoEvent = $state<Record<string, unknown> | null>(null);
	let relatedFalcoEvents = $state<Array<Record<string, unknown>>>([]);

	let filteredFalco = $derived(
		falcoEvents.filter((ev) => {
			if (falcoPriorityFilter && String(ev.priority ?? '').toLowerCase() !== falcoPriorityFilter.toLowerCase()) {
				return false;
			}
			return true;
		})
	);

	async function load(cid: number) {
		try {
			falcoEvents = await api.get<Array<Record<string, unknown>>>(`/api/falco?clusterId=${cid}`);
			api.get<Record<string, unknown>>(`/api/falco/${cid}/findsetting`)
				.then((s) => (falcoSettings = s))
				.catch(() => {});
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Failed to load Falco events');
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

	async function openFalcoDetail(ev: Record<string, unknown>) {
		selectedFalcoEvent = ev;
		relatedFalcoEvents = [];
		const sig = String(ev.anomalySignature ?? '');
		if (sig) {
			relatedFalcoEvents = await api
				.get<Array<Record<string, unknown>>>(`/api/falco?clusterId=${clusterId}&signature=${encodeURIComponent(sig)}`)
				.catch(() => []);
		}
	}

	function toggleFalcoSeverity(sev: string) {
		if (!falcoSettings) return;
		const cur = Array.isArray(falcoSettings.severityLevel) ? [...(falcoSettings.severityLevel as string[])] : [];
		const idx = cur.indexOf(sev);
		if (idx >= 0) cur.splice(idx, 1);
		else cur.push(sev);
		falcoSettings = { ...falcoSettings, severityLevel: cur };
	}

	async function saveFalcoSettings() {
		if (!falcoSettings) return;
		await api.post(`/api/falco/${clusterId}/settings`, falcoSettings);
		toast.push('success', 'Cluster Falco notification settings saved');
	}
</script>

<div class="flex flex-wrap items-center justify-between gap-2">
	<div class="flex items-center gap-2">
		<h2 class="font-bold">Falco Runtime Events ({filteredFalco.length})</h2>
		<select class="select select-bordered select-xs" bind:value={falcoPriorityFilter}>
			<option value="">All Priorities</option>
			<option value="Emergency">Emergency</option>
			<option value="Critical">Critical</option>
			<option value="Warning">Warning</option>
			<option value="Notice">Notice</option>
		</select>
	</div>
	<a href={`/api/falco/download?clusterId=${clusterId}`} class="btn btn-outline btn-xs gap-1.5" data-testid="falco-download-csv">
		<Icon name="download" class="w-3.5 h-3.5" /> Download CSV
	</a>
</div>

<div class="m9-card overflow-x-auto">
	<table class="table table-sm table-zebra">
		<thead><tr><th>Priority</th><th>Rule</th><th>Namespace / Pod</th><th>Message</th><th></th></tr></thead>
		<tbody>
			{#each filteredFalco as ev}
				<tr>
					<td><SeverityBadge severity={String(ev.priority ?? 'WARNING')} /></td>
					<td class="font-semibold text-xs">{ev.rule}</td>
					<td class="font-mono text-xs">{ev.namespace}/{ev.container}</td>
					<td class="text-xs opacity-80">{ev.message}</td>
					<td>
						<button type="button" class="btn btn-ghost btn-xs" onclick={() => openFalcoDetail(ev)}>
							Inspect
						</button>
					</td>
				</tr>
			{/each}
		</tbody>
	</table>
</div>

<div class="grid grid-cols-1 lg:grid-cols-2 gap-4">
	{#if falcoSettings}
		<RoleGate allowed={['SUPER_ADMIN', 'ADMIN']}>
			<div class="m9-card p-5 space-y-3" data-testid="falco-settings-card">
				<h3 class="font-bold text-sm">Cluster Falco Email Notifications</h3>
				<label class="label cursor-pointer justify-start gap-3">
					<input type="checkbox" class="toggle toggle-sm toggle-primary" bind:checked={falcoSettings.sendNotificationAnomaly as boolean} />
					<span class="label-text text-xs">Send email alerts on new Falco anomalies</span>
				</label>
				<div class="grid grid-cols-2 gap-2">
					<label class="form-control">
						<span class="label-text text-xs">Throttle Window (Days)</span>
						<input type="number" min="1" max="90" class="input input-bordered input-xs" bind:value={falcoSettings.anomalyFrequencyDays} />
					</label>
					<label class="form-control">
						<span class="label-text text-xs">Recipients</span>
						<select class="select select-bordered select-xs" bind:value={falcoSettings.whoToNotify}>
							<option value="allAdmin">All Admins</option>
							<option value="custom">Custom Email List</option>
						</select>
					</label>
				</div>
				{#if falcoSettings.whoToNotify === 'custom'}
					<input
						class="input input-bordered input-xs w-full"
						placeholder="secops@example.com, oncall@example.com"
						bind:value={falcoSettings.emailList}
					/>
				{/if}
				<div class="space-y-1">
					<span class="text-xs font-semibold opacity-75">Alert Severities</span>
					<div class="flex flex-wrap gap-1.5">
						{#each FALCO_SEVERITIES as sev}
							<button
								type="button"
								class="btn btn-xs {Array.isArray(falcoSettings.severityLevel) && (falcoSettings.severityLevel as string[]).includes(sev) ? 'btn-primary' : 'btn-outline'}"
								onclick={() => toggleFalcoSeverity(sev)}
							>
								{sev}
							</button>
						{/each}
					</div>
				</div>
				<button type="button" class="btn btn-primary btn-xs" data-testid="falco-save-settings-btn" onclick={saveFalcoSettings}>
					Save Notification Settings
				</button>
			</div>
		</RoleGate>
	{/if}

	<div class="m9-card p-5 space-y-2.5" data-testid="falco-webhook-setup">
		<h3 class="font-bold text-sm">Falcosidekick Webhook Integration</h3>
		<p class="text-xs opacity-70">Point Falcosidekick's <code>webhook.address</code> to this cluster endpoint using a <code>FALCO</code> API key:</p>
		<div class="bg-base-200 p-2.5 rounded-lg font-mono text-[11px] break-all">
			POST {typeof window !== 'undefined' ? window.location.origin : ''}/api/falco/{clusterId}/create?key=&lt;FALCO_API_KEY&gt;
		</div>
		<p class="text-[11px] opacity-60">
			Tip: Enable <code>dash.falco.bulkhead=true</code> in Helm to run isolated <code>SERVER_MODE=falco-only</code> ingestion pods.
		</p>
	</div>
</div>

<!-- Falco JSON & Related Events Detail Modal -->
<Modal open={selectedFalcoEvent !== null} title="Falco Event Details" onclose={() => (selectedFalcoEvent = null)}>
	{#if selectedFalcoEvent}
		<div class="space-y-3 text-xs">
			{#if relatedFalcoEvents.length > 0}
				<div>
					<div class="font-semibold mb-1">Related Occurrences (Same Anomaly Signature: {relatedFalcoEvents.length})</div>
					<div class="max-h-32 overflow-y-auto rounded border border-base-300">
						<table class="table table-xs">
							<thead><tr><th>Time</th><th>Pod</th><th>Priority</th></tr></thead>
							<tbody>
								{#each relatedFalcoEvents.slice(0, 10) as rel}
									<tr>
										<td>{formatDate(String(rel.calendarDate ?? ''))}</td>
										<td class="font-mono">{rel.namespace}/{rel.container}</td>
										<td><SeverityBadge severity={String(rel.priority ?? 'WARNING')} /></td>
									</tr>
								{/each}
							</tbody>
						</table>
					</div>
				</div>
			{/if}
			<pre class="bg-base-200 p-3 rounded text-xs overflow-x-auto max-h-64">{JSON.stringify(selectedFalcoEvent, null, 2)}</pre>
		</div>
	{/if}
</Modal>
