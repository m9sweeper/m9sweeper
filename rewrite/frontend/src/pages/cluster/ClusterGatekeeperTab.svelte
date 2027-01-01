<!--
  OPA Gatekeeper v3 tab: live CRD status discovery, deployed ConstraintTemplates management,
  5 embedded Rego v1 (targets[].code) blueprints, and dynamic JSON-schema Constraint deployment.
-->
<script lang="ts">
	import { api } from '../../lib/api/client';
	import { toast } from '../../lib/stores/toast.svelte';
	import RoleGate from '../../lib/components/RoleGate.svelte';
	import JsonSchemaForm from '../../lib/components/JsonSchemaForm.svelte';

	interface Props {
		clusterId: number;
	}

	let { clusterId }: Props = $props();

	let blueprints = $state<Array<{ name: string; yaml: string }>>([]);
	let gkStatus = $state<{ installed: boolean; apiVersion: string | null; templates: Array<{ name: string; kind: string }> }>({
		installed: false,
		apiVersion: null,
		templates: []
	});
	let gkTemplate = $state('k8srequiredlabels');
	let gkConstraintName = $state('');
	let gkEnforcementAction = $state<'dryrun' | 'warn' | 'deny'>('dryrun');
	let gkParams = $state<Record<string, unknown>>({ labels: ['app.kubernetes.io/name'] });

	async function load(cid: number) {
		try {
			const [bps, st] = await Promise.all([
				api.get<Array<{ name: string; yaml: string }>>(
					`/api/clusters/${cid}/gatekeeper/constraint-template-blueprints`
				),
				api
					.get<{ installed: boolean; apiVersion: string | null; templates: Array<{ name: string; kind: string }> }>(
						`/api/clusters/${cid}/gatekeeper`
					)
					.catch(() => ({ installed: false, apiVersion: null, templates: [] }))
			]);
			blueprints = bps;
			gkStatus = st;
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Failed to load Gatekeeper status');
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

	async function deployTemplateBlueprint(bp: { name: string; yaml: string }) {
		try {
			await api.post(`/api/clusters/${clusterId}/gatekeeper/constraint-templates`, { yaml: bp.yaml });
			toast.push('success', `Deployed ConstraintTemplate ${bp.name}`);
			await load(clusterId);
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Template deploy failed');
		}
	}

	async function deleteGatekeeperTemplate(name: string) {
		try {
			await api.del(`/api/clusters/${clusterId}/gatekeeper/constraint-templates/${encodeURIComponent(name)}`);
			toast.push('success', `Deleted ConstraintTemplate ${name}`);
			await load(clusterId);
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Template delete failed');
		}
	}

	async function deployConstraint() {
		try {
			await api.post(
				`/api/clusters/${clusterId}/gatekeeper/constraint-templates/${gkTemplate}/constraints`,
				{
					name: gkConstraintName.trim() || undefined,
					enforcementAction: gkEnforcementAction,
					parameters: gkParams
				}
			);
			toast.push('success', `Constraint submitted for ${gkTemplate}`);
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Constraint deploy failed');
		}
	}
</script>

<div class="m9-card p-4 flex flex-wrap items-center justify-between gap-3">
	<div class="flex items-center gap-2">
		<span class="font-bold text-sm">OPA Gatekeeper Cluster Status:</span>
		<span class="badge badge-sm {gkStatus.installed ? 'badge-success badge-soft' : 'badge-warning badge-soft'}" data-testid="gk-status-badge">
			{gkStatus.installed ? `Installed (${gkStatus.apiVersion})` : 'CRDs Not Installed in Cluster'}
		</span>
	</div>
	<span class="text-xs opacity-65">Active Templates: <strong>{gkStatus.templates.length}</strong></span>
</div>

{#if gkStatus.templates.length > 0}
	<div class="m9-card overflow-x-auto">
		<div class="px-4 py-2.5 border-b border-base-200 font-semibold text-xs uppercase opacity-70">Deployed ConstraintTemplates</div>
		<table class="table table-xs table-zebra">
			<thead><tr><th>Template Name</th><th>CRD Kind</th><th></th></tr></thead>
			<tbody>
				{#each gkStatus.templates as tpl}
					<tr>
						<td class="font-mono text-xs">{tpl.name}</td>
						<td class="text-xs">{tpl.kind}</td>
						<td class="text-right">
							<RoleGate allowed={['SUPER_ADMIN', 'ADMIN']}>
								<button type="button" class="btn btn-ghost btn-xs text-error" onclick={() => deleteGatekeeperTemplate(tpl.name)}>
									Delete
								</button>
							</RoleGate>
						</td>
					</tr>
				{/each}
			</tbody>
		</table>
	</div>
{/if}

<div class="grid grid-cols-1 lg:grid-cols-2 gap-4">
	<div class="m9-card p-5 space-y-3">
		<div class="flex items-center justify-between">
			<h2 class="font-bold">Embedded Rego v1 Blueprints ({blueprints.length})</h2>
			<span class="badge badge-primary badge-soft badge-xs">templates.gatekeeper.sh/v1</span>
		</div>
		{#each blueprints as bp}
			<details class="collapse collapse-arrow bg-base-200/70 rounded-lg">
				<summary class="collapse-title text-sm font-semibold">{bp.name}</summary>
				<div class="collapse-content space-y-2">
					<pre class="text-xs overflow-x-auto bg-base-100 p-3 rounded border border-base-300">{bp.yaml}</pre>
					<RoleGate allowed={['SUPER_ADMIN', 'ADMIN']}>
						<button type="button" class="btn btn-outline btn-primary btn-xs" onclick={() => deployTemplateBlueprint(bp)}>
							Deploy Template to Cluster
						</button>
					</RoleGate>
				</div>
			</details>
		{/each}
	</div>
	<div class="m9-card p-5 space-y-4">
		<h2 class="font-bold">Deploy Constraint</h2>
		<div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
			<label class="form-control">
				<span class="label-text text-xs font-semibold">Constraint Template</span>
				<select class="select select-bordered select-sm" bind:value={gkTemplate}>
					{#each blueprints as bp}
						<option value={bp.name}>{bp.name}</option>
					{/each}
				</select>
			</label>
			<label class="form-control">
				<span class="label-text text-xs font-semibold">Enforcement Action</span>
				<select class="select select-bordered select-sm" data-testid="gk-enforcement-select" bind:value={gkEnforcementAction}>
					<option value="dryrun">dryrun (Audit only)</option>
					<option value="warn">warn (Kubernetes warning)</option>
					<option value="deny">deny (Block admission)</option>
				</select>
			</label>
		</div>
		<label class="form-control">
			<span class="label-text text-xs font-semibold">Constraint Name (optional)</span>
			<input class="input input-bordered input-sm" placeholder={`m9-${gkTemplate}`} bind:value={gkConstraintName} />
		</label>
		<JsonSchemaForm
			schema={{
				type: 'object',
				properties: {
					labels: { type: 'array', items: { type: 'string' }, description: 'Required Kubernetes labels' }
				}
			}}
			bind:value={gkParams}
		/>
		<RoleGate allowed={['SUPER_ADMIN', 'ADMIN']}>
			<button type="button" class="btn btn-primary btn-sm" onclick={deployConstraint}>
				Deploy Constraint
			</button>
		</RoleGate>
	</div>
</div>
