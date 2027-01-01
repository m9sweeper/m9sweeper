<script lang="ts">
	import { api } from '../lib/api/client';
	import { auth } from '../lib/stores/auth.svelte';
	import { router } from '../lib/router.svelte';
	import { toast } from '../lib/stores/toast.svelte';
	import Modal from '../lib/components/Modal.svelte';
	import RoleGate from '../lib/components/RoleGate.svelte';

	export type OrgSection =
		| 'policies'
		| 'exceptions'
		| 'docker-registries'
		| 'falco'
		| 'users'
		| 'single-sign-on'
		| 'api-key'
		| 'audit-logs'
		| 'settings';

	interface Props {
		section: OrgSection;
	}

	let { section }: Props = $props();

	let rows = $state<Array<Record<string, unknown>>>([]);
	let loading = $state(false);
	let modalOpen = $state(false);
	let revealedApiKey = $state<string | null>(null);

	// Shared form fields
	let formName = $state('');
	let formDesc = $state('');
	let formExtra1 = $state('');
	let formExtra2 = $state('');
	let formType = $state('policy');
	let formAltSeverity = $state('LOW');
	let formBool1 = $state(true);
	let formBool2 = $state(false);

	const TABS: Array<{ id: OrgSection; label: string; roles: string[] }> = [
		{ id: 'policies', label: 'Policies', roles: ['SUPER_ADMIN', 'ADMIN', 'READ_ONLY'] },
		{ id: 'exceptions', label: 'Exceptions', roles: ['SUPER_ADMIN', 'ADMIN', 'READ_ONLY'] },
		{ id: 'docker-registries', label: 'Registries', roles: ['SUPER_ADMIN', 'ADMIN', 'READ_ONLY'] },
		{ id: 'falco', label: 'Falco Rules', roles: ['SUPER_ADMIN', 'ADMIN', 'READ_ONLY'] },
		{ id: 'users', label: 'Users', roles: ['SUPER_ADMIN', 'ADMIN'] },
		{ id: 'single-sign-on', label: 'SSO / LDAP', roles: ['SUPER_ADMIN'] },
		{ id: 'api-key', label: 'API Keys', roles: ['SUPER_ADMIN'] },
		{ id: 'audit-logs', label: 'Audit Logs', roles: ['SUPER_ADMIN'] },
		{ id: 'settings', label: 'Settings', roles: ['SUPER_ADMIN'] }
	];

	async function loadSection(sec: OrgSection) {
		loading = true;
		rows = [];
		try {
			const urlMap: Record<OrgSection, string> = {
				policies: '/api/policies',
				exceptions: '/api/exceptions',
				'docker-registries': '/api/docker-registries',
				falco: '/api/falco/rules',
				users: '/api/users',
				'single-sign-on': '/auth/sign-on-method/providers',
				'api-key': '/api/api-key',
				'audit-logs': '/api/audit-logs',
				settings: '/api/settings/site'
			};
			rows = await api.get<Array<Record<string, unknown>>>(urlMap[sec]);
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Failed to load data');
		} finally {
			loading = false;
		}
	}

	$effect(() => {
		void loadSection(section);
	});

	function openCreateModal() {
		formName = '';
		formDesc = '';
		formExtra1 = '';
		formExtra2 = '';
		formType = section === 'single-sign-on' ? 'OAUTH2' : section === 'docker-registries' ? 'NONE' : 'policy';
		formBool1 = true;
		formBool2 = false;
		modalOpen = true;
	}

	async function submitCreate(e: Event) {
		e.preventDefault();
		try {
			if (section === 'policies') {
				await api.post('/api/policies', {
					name: formName,
					description: formDesc,
					enabled: formBool1,
					enforcement: formBool2,
					tempExceptionEnabled: true,
					tempExceptionDays: 14,
					scanners: [{ name: 'Trivy Default', scannerType: 'TRIVY', enabled: true, required: true }]
				});
			} else if (section === 'exceptions') {
				await api.post('/api/exceptions/create', {
					title: formName,
					reason: formDesc,
					exceptionType: formType,
					status: auth.isAdminOrAbove ? 'active' : 'review',
					issueIdentifier: formExtra1,
					imageMatch: formExtra2,
					altSeverity: formType === 'override' ? formAltSeverity : null,
					startDate: new Date().toISOString().slice(0, 10)
				});
			} else if (section === 'docker-registries') {
				await api.post('/api/docker-registries', {
					name: formName,
					hostname: formExtra1,
					authType: formType,
					loginRequired: formType !== 'NONE',
					username: formDesc || null,
					password: formExtra2 || null
				});
			} else if (section === 'falco') {
				await api.post('/api/falco/rules', {
					action: formType || 'silence',
					falcoRule: formName,
					image: formExtra1,
					allClusters: true,
					allNamespaces: true
				});
			} else if (section === 'users') {
				await api.post('/api/users', {
					firstName: formName,
					lastName: formDesc,
					email: formExtra1,
					password: formExtra2 || null,
					authorities: [3]
				});
			} else if (section === 'single-sign-on') {
				await api.post('/auth/sign-on-method/providers', {
					authName: formName,
					authType: formType,
					providerType: formExtra1 || formType,
					isActive: formBool1,
					isRedirectable: formType !== 'LDAP',
					authConfig: formType === 'LDAP'
						? { url: formExtra2, userSearchBase: formDesc, usernameAttribute: 'uid', defaultUserAuthority: 'READ_ONLY' }
						: { clientId: formExtra2, authorizationUri: formDesc, accessScopes: 'openid email profile' }
				});
			} else if (section === 'api-key') {
				const res = await api.post<{ apiKey?: string }>('/api/api-key', {
					name: formName,
					isActive: true
				});
				if (res.apiKey) revealedApiKey = res.apiKey;
			} else if (section === 'settings') {
				await api.put('/api/settings/site', [{ name: formName, value: formDesc }]);
			}
			modalOpen = false;
			toast.push('success', 'Saved successfully');
			await loadSection(section);
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Save failed');
		}
	}

	async function deleteRow(id: unknown) {
		const numId = Number(id);
		if (!numId) return;
		const deleteUrl: Partial<Record<OrgSection, string>> = {
			policies: `/api/policies/${numId}`,
			exceptions: `/api/exceptions/${numId}`,
			'docker-registries': `/api/docker-registries/${numId}`,
			falco: `/api/falco/rules/${numId}`,
			'single-sign-on': `/auth/sign-on-method/providers/${numId}`,
			'api-key': `/api/api-key/${numId}`
		};
		const url = deleteUrl[section];
		if (!url) return;
		try {
			await api.del(url);
			toast.push('success', 'Deleted');
			await loadSection(section);
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Delete failed');
		}
	}
</script>

<div class="space-y-4">
	<div class="flex flex-wrap items-center justify-between gap-2">
		<h1 class="text-2xl font-bold">Organization Administration</h1>
		<div class="flex gap-2">
			{#if section === 'audit-logs'}
				<a href="/api/audit-logs/download" class="btn btn-outline btn-sm" data-testid="audit-download-csv">
					Download CSV
				</a>
			{:else}
				<button
					type="button"
					class="btn btn-primary btn-sm"
					data-testid="org-create-btn"
					onclick={openCreateModal}
				>
					+ Add {section === 'exceptions' && !auth.isAdminOrAbove ? 'Exception Request' : 'New'}
				</button>
			{/if}
		</div>
	</div>

	<div role="tablist" class="tabs tabs-bordered flex-wrap">
		{#each TABS as tab}
			{#if auth.hasRole(tab.roles)}
				<button
					type="button"
					role="tab"
					class="tab {section === tab.id ? 'tab-active font-semibold' : ''}"
					data-testid={`org-tab-${tab.id}`}
					onclick={() => router.navigate(`/private/${tab.id}`)}
				>
					{tab.label}
				</button>
			{/if}
		{/each}
	</div>

	{#if loading}
		<div class="py-12 text-center"><span class="loading loading-spinner loading-md"></span></div>
	{:else if rows.length === 0}
		<div class="alert text-sm">No records found for this section yet.</div>
	{:else}
		<div class="overflow-x-auto bg-base-100 rounded-box border border-base-300">
			<table class="table table-sm table-zebra">
				<thead>
					<tr>
						<th>ID / Name</th>
						<th>Details</th>
						<th>Status / Meta</th>
						<th>Actions</th>
					</tr>
				</thead>
				<tbody>
					{#each rows as row}
						<tr>
							<td class="font-medium">
								{row.name ?? row.title ?? row.email ?? row.authName ?? row.falcoRule ?? row.entityType ?? `#${row.id}`}
							</td>
							<td class="text-xs opacity-80">
								{row.description ?? row.reason ?? row.hostname ?? row.keyPrefix ?? row.value ?? row.eventType ?? row.providerType ?? '—'}
							</td>
							<td>
								<span class="badge badge-sm badge-outline">
									{row.status ?? row.authType ?? row.action ?? (row.enabled === false ? 'disabled' : 'active')}
								</span>
							</td>
							<td>
								<RoleGate allowed={['SUPER_ADMIN', 'ADMIN']}>
									{#if section !== 'audit-logs' && section !== 'settings' && section !== 'users'}
										<button type="button" class="btn btn-ghost btn-xs text-error" onclick={() => deleteRow(row.id)}>
											Delete
										</button>
									{/if}
								</RoleGate>
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	{/if}
</div>

<Modal open={modalOpen} title={`Create ${section}`} onclose={() => (modalOpen = false)}>
	<form class="space-y-3" onsubmit={submitCreate}>
		<label class="form-control">
			<span class="label-text text-xs">
				{section === 'users' ? 'First Name' : section === 'exceptions' ? 'Title' : section === 'falco' ? 'Falco Rule Name' : 'Name'}
			</span>
			<input class="input input-bordered input-sm" required bind:value={formName} />
		</label>

		{#if section === 'exceptions'}
			<div class="grid grid-cols-2 gap-2">
				<label class="form-control">
					<span class="label-text text-xs">Exception Type</span>
					<select class="select select-bordered select-sm" bind:value={formType}>
						<option value="policy">Policy</option>
						<option value="override">Override (Severity Downgrade)</option>
						<option value="gatekeeper">Gatekeeper</option>
					</select>
				</label>
				{#if formType === 'override'}
					<label class="form-control">
						<span class="label-text text-xs">Override Severity</span>
						<select class="select select-bordered select-sm" bind:value={formAltSeverity}>
							<option value="LOW">LOW</option>
							<option value="NEGLIGIBLE">NEGLIGIBLE</option>
							<option value="MEDIUM">MEDIUM</option>
							<option value="HIGH">HIGH</option>
						</select>
					</label>
				{/if}
			</div>
			<input class="input input-bordered input-sm w-full" placeholder="CVE ID or Gatekeeper Template" bind:value={formExtra1} />
			<input class="input input-bordered input-sm w-full" placeholder="Image Match Pattern (e.g. docker.io/library/*)" bind:value={formExtra2} />
		{:else if section === 'docker-registries'}
			<input class="input input-bordered input-sm w-full" placeholder="Hostname (e.g. ghcr.io)" required bind:value={formExtra1} />
			<select class="select select-bordered select-sm w-full" bind:value={formType}>
				<option value="NONE">NONE (Public)</option>
				<option value="BASIC">BASIC</option>
				<option value="ACR">AWS ECR (SigV4)</option>
				<option value="GCR">Google GCR/AR</option>
				<option value="AZCR">Azure ACR</option>
			</select>
			<input class="input input-bordered input-sm w-full" placeholder="Username / Access Key (optional)" bind:value={formDesc} />
			<input type="password" class="input input-bordered input-sm w-full" placeholder="Password / Secret (optional)" bind:value={formExtra2} />
		{:else if section === 'single-sign-on'}
			<select class="select select-bordered select-sm w-full" bind:value={formType}>
				<option value="OAUTH2">OAuth2 / OIDC</option>
				<option value="LDAP">LDAP / Active Directory</option>
			</select>
			<input class="input input-bordered input-sm w-full" placeholder="Provider Type (GOOGLE / AZURE / GENERIC / OPENLDAP)" bind:value={formExtra1} />
			<input class="input input-bordered input-sm w-full" placeholder={formType === 'LDAP' ? 'LDAP URL (ldaps://...)' : 'Client ID'} bind:value={formExtra2} />
			<input class="input input-bordered input-sm w-full" placeholder={formType === 'LDAP' ? 'User Search Base (ou=users,dc=example,dc=org)' : 'Authorization URI'} bind:value={formDesc} />
		{:else if section === 'users'}
			<input class="input input-bordered input-sm w-full" placeholder="Last Name" required bind:value={formDesc} />
			<input type="email" class="input input-bordered input-sm w-full" placeholder="Email" required bind:value={formExtra1} />
			<input type="password" class="input input-bordered input-sm w-full" placeholder="Initial Password (leave empty to email activation link)" bind:value={formExtra2} />
		{:else if section === 'falco'}
			<select class="select select-bordered select-sm w-full" bind:value={formType}>
				<option value="silence">Silence (Store, skip email)</option>
				<option value="ignore">Ignore (Drop event)</option>
				<option value="email">Email Alert</option>
			</select>
			<input class="input input-bordered input-sm w-full" placeholder="Image pattern (optional)" bind:value={formExtra1} />
		{:else if section === 'policies'}
			<input class="input input-bordered input-sm w-full" placeholder="Description" bind:value={formDesc} />
			<div class="flex gap-4 text-xs">
				<label class="label cursor-pointer gap-2"><input type="checkbox" class="checkbox checkbox-xs" bind:checked={formBool1} /> Enabled</label>
				<label class="label cursor-pointer gap-2"><input type="checkbox" class="checkbox checkbox-xs" bind:checked={formBool2} /> Enforcing</label>
			</div>
		{:else if section === 'settings'}
			<input class="input input-bordered input-sm w-full" placeholder="Setting Value" required bind:value={formDesc} />
		{/if}

		<div class="flex justify-end gap-2 pt-2">
			<button type="button" class="btn btn-ghost btn-sm" onclick={() => (modalOpen = false)}>Cancel</button>
			<button type="submit" class="btn btn-primary btn-sm">Save</button>
		</div>
	</form>
</Modal>

<Modal open={revealedApiKey !== null} title="API Key Created (Shown Once)" onclose={() => (revealedApiKey = null)}>
	<div class="space-y-3">
		<div class="alert alert-warning text-xs">
			Copy this API key now. For security, it will never be displayed again.
		</div>
		<code class="block p-3 bg-base-200 rounded font-mono text-xs break-all" data-testid="revealed-api-key">
			{revealedApiKey}
		</code>
		<button
			type="button"
			class="btn btn-primary btn-sm"
			onclick={() => {
				if (revealedApiKey) navigator.clipboard?.writeText(revealedApiKey);
				toast.push('success', 'Copied to clipboard');
			}}
		>
			Copy Key
		</button>
	</div>
</Modal>
