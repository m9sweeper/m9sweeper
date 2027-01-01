<script lang="ts">
	import { onMount } from 'svelte';
	import { api } from './lib/api/client';
	import { auth } from './lib/stores/auth.svelte';
	import { router } from './lib/router.svelte';
	import ToastHost from './lib/components/ToastHost.svelte';
	import CopilotDrawer from './lib/components/CopilotDrawer.svelte';
	import Icon, { type IconName } from './lib/components/Icon.svelte';
	import { copilot } from './lib/stores/copilot.svelte';
	import LoginPage from './pages/LoginPage.svelte';
	import PublicAuthFlowPage from './pages/PublicAuthFlowPage.svelte';
	import DashboardPage from './pages/DashboardPage.svelte';
	import ClusterWorkspacePage from './pages/ClusterWorkspacePage.svelte';
	import OrgAdminPage, { type OrgSection } from './pages/OrgAdminPage.svelte';
	import AccountPage from './pages/AccountPage.svelte';

	interface ClusterStub {
		id: number;
		name: string;
	}

	let theme = $state<'light' | 'dark'>(
		typeof window !== 'undefined' && localStorage.getItem('m9_theme') === 'dark' ? 'dark' : 'light'
	);
	let siteTitle = $state('m9sweeper');
	let clusters = $state<ClusterStub[]>([]);
	let mobileMenuOpen = $state(false);

	function toggleTheme() {
		theme = theme === 'light' ? 'dark' : 'light';
		document.documentElement.setAttribute('data-theme', theme);
		localStorage.setItem('m9_theme', theme);
	}

	let clusterMatch = $derived.by(() => {
		const m = /^\/private\/clusters\/(\d+)\/([^/]+)/.exec(router.path);
		return m ? { id: Number(m[1]), section: m[2] } : null;
	});

	const ORG_NAV: Array<{ id: OrgSection; label: string; icon: IconName; roles: string[] }> = [
		{ id: 'policies', label: 'Policies', icon: 'policy', roles: ['SUPER_ADMIN', 'ADMIN', 'READ_ONLY'] },
		{ id: 'exceptions', label: 'Exceptions', icon: 'exception', roles: ['SUPER_ADMIN', 'ADMIN', 'READ_ONLY'] },
		{ id: 'docker-registries', label: 'Docker Registries', icon: 'registry', roles: ['SUPER_ADMIN', 'ADMIN', 'READ_ONLY'] },
		{ id: 'falco', label: 'Falco Rules', icon: 'falco', roles: ['SUPER_ADMIN', 'ADMIN', 'READ_ONLY'] },
		{ id: 'users', label: 'Users', icon: 'users', roles: ['SUPER_ADMIN', 'ADMIN'] },
		{ id: 'single-sign-on', label: 'SSO / LDAP', icon: 'sso', roles: ['SUPER_ADMIN'] },
		{ id: 'api-key', label: 'API Keys', icon: 'key', roles: ['SUPER_ADMIN'] },
		{ id: 'audit-logs', label: 'Audit Logs', icon: 'audit', roles: ['SUPER_ADMIN'] },
		{ id: 'settings', label: 'Site Settings', icon: 'settings', roles: ['SUPER_ADMIN'] }
	];

	let orgSection = $derived.by((): OrgSection | null => {
		const m = /^\/private\/([^/]+)/.exec(router.path);
		if (m && ORG_NAV.some((n) => n.id === m[1])) {
			return m[1] as OrgSection;
		}
		return null;
	});

	let accountSection = $derived.by((): 'profile' | 'change-password' | 'about' | null => {
		if (router.path === '/private/profile') return 'profile';
		if (router.path === '/private/change-password') return 'change-password';
		if (router.path === '/private/about') return 'about';
		return null;
	});

	let publicFlow = $derived.by(() => {
		if (router.path === '/public/reset-password') return { mode: 'reset-request' as const, token: '' };
		const resetM = /^\/public\/reset-password\/([^/]+)/.exec(router.path);
		if (resetM) return { mode: 'reset-confirm' as const, token: resetM[1] };
		const actM = /^\/public\/account-activation\/([^/]+)/.exec(router.path);
		if (actM) return { mode: 'activate' as const, token: actM[1] };
		return null;
	});

	let userInitials = $derived.by(() => {
		const f = auth.user?.firstName?.[0] ?? '';
		const l = auth.user?.lastName?.[0] ?? '';
		return (f + l || auth.user?.email?.[0] || 'U').toUpperCase();
	});

	function go(path: string) {
		mobileMenuOpen = false;
		router.navigate(path);
	}

	$effect(() => {
		const path = router.path;
		if (clusterMatch) {
			const cName = clusters.find((c) => c.id === clusterMatch.id)?.name ?? `Cluster #${clusterMatch.id}`;
			copilot.setContext({
				path,
				clusterId: clusterMatch.id,
				clusterSection: clusterMatch.section,
				orgSection: null,
				label: `${cName} · ${clusterMatch.section}`
			});
		} else if (orgSection) {
			copilot.setContext({
				path,
				clusterId: null,
				clusterSection: null,
				orgSection,
				label: `Org · ${orgSection}`
			});
		} else {
			copilot.setContext({
				path,
				clusterId: clusters[0]?.id ?? 1,
				clusterSection: null,
				orgSection: null,
				label: 'Dashboard'
			});
		}
	});

	function handleGlobalKeydown(e: KeyboardEvent) {
		if ((e.ctrlKey || e.metaKey) && e.shiftKey && e.key.toLowerCase() === 'i') {
			e.preventDefault();
			copilot.toggleOpen();
		}
	}

	onMount(async () => {
		document.documentElement.setAttribute('data-theme', theme);
		await auth.bootstrap();
		try {
			const t = await api.get<{ title: string }>('/api/settings/site/title');
			if (t?.title) siteTitle = t.title;
		} catch {
			// default title
		}
		if (auth.isLoggedIn) {
			api.get<ClusterStub[]>('/api/clusters').then((c) => (clusters = c)).catch(() => {});
			if (router.path === '/' || router.path.startsWith('/public/')) {
				router.navigate('/private/dashboard', true);
			}
		} else if (!router.path.startsWith('/public/')) {
			router.navigate('/public/login', true);
		}
	});
</script>

<svelte:window onkeydown={handleGlobalKeydown} />
<ToastHost />

{#if !auth.initialized}
	<div class="min-h-screen flex items-center justify-center bg-base-200">
		<span class="loading loading-spinner loading-lg text-primary"></span>
	</div>
{:else if publicFlow}
	<PublicAuthFlowPage mode={publicFlow.mode} token={publicFlow.token} />
{:else if !auth.isLoggedIn || router.path.startsWith('/public/')}
	<LoginPage />
{:else}
	<div class="min-h-screen flex bg-base-200/60">
		<!-- Left Sidebar (Desktop fixed + Mobile overlay) -->
		<aside
			class="fixed lg:static inset-y-0 left-0 z-40 w-64 bg-base-100 border-r border-base-300/80 flex flex-col transition-transform duration-200 {mobileMenuOpen
				? 'translate-x-0'
				: '-translate-x-full lg:translate-x-0'}"
		>
			<div class="h-14 px-4 flex items-center gap-2.5 border-b border-base-300/80">
				<button
					type="button"
					class="flex items-center gap-2.5 font-extrabold text-base tracking-tight"
					onclick={() => go('/private/dashboard')}
				>
					<span class="w-8 h-8 rounded-lg bg-primary text-primary-content flex items-center justify-center">
						<Icon name="shield" class="w-5 h-5" />
					</span>
					<span>{siteTitle}</span>
					<span class="badge badge-primary badge-soft badge-xs font-mono">v2</span>
				</button>
			</div>

			<div class="flex-1 overflow-y-auto p-3 space-y-5">
				<div>
					<div class="px-3 mb-1.5 text-[11px] font-bold uppercase tracking-wider opacity-50">
						Command Center
					</div>
					<ul class="menu menu-sm p-0 gap-0.5">
						<li>
							<button
								type="button"
								class={router.path === '/private/dashboard' ? 'bg-primary/10 text-primary font-semibold' : ''}
								onclick={() => go('/private/dashboard')}
							>
								<Icon name="dashboard" class="w-4 h-4" />
								Dashboard
							</button>
						</li>
					</ul>
				</div>

				<div>
					<div class="px-3 mb-1.5 text-[11px] font-bold uppercase tracking-wider opacity-50">
						Organization
					</div>
					<ul class="menu menu-sm p-0 gap-0.5">
						{#each ORG_NAV as item}
							{#if auth.hasRole(item.roles)}
								<li>
									<button
										type="button"
										class={orgSection === item.id ? 'bg-primary/10 text-primary font-semibold' : ''}
										onclick={() => go(`/private/${item.id}`)}
									>
										<Icon name={item.icon} class="w-4 h-4" />
										{item.label}
									</button>
								</li>
							{/if}
						{/each}
					</ul>
				</div>

				<div>
					<div class="px-3 mb-1.5 text-[11px] font-bold uppercase tracking-wider opacity-50">
						Resources
					</div>
					<ul class="menu menu-sm p-0 gap-0.5">
						<li>
							<a href="/docs/" target="_blank" rel="noreferrer">
								<Icon name="docs" class="w-4 h-4" />
								Documentation
							</a>
						</li>
						<li>
							<a href="/doc/" target="_blank" rel="noreferrer">
								<Icon name="info" class="w-4 h-4" />
								OpenAPI 3.1
							</a>
						</li>
					</ul>
				</div>
			</div>

			<div class="p-3 border-t border-base-300/80 text-xs opacity-60 flex items-center justify-between">
				<span>K8s 1.31–1.38</span>
				<button type="button" class="link" onclick={() => go('/private/about')}>About</button>
			</div>
		</aside>

		{#if mobileMenuOpen}
			<button
				type="button"
				class="fixed inset-0 bg-black/40 z-30 lg:hidden"
				aria-label="Close navigation"
				onclick={() => (mobileMenuOpen = false)}
			></button>
		{/if}

		<!-- Main Content Column -->
		<div class="flex-1 flex flex-col min-w-0">
			<header class="h-14 bg-base-100 border-b border-base-300/80 px-4 lg:px-6 flex items-center justify-between gap-3 sticky top-0 z-20">
				<div class="flex items-center gap-3">
					<button
						type="button"
						class="btn btn-ghost btn-sm btn-square lg:hidden"
						aria-label="Open menu"
						onclick={() => (mobileMenuOpen = !mobileMenuOpen)}
					>
						<Icon name="pods" class="w-5 h-5" />
					</button>

					{#if clusters.length > 0}
						<div class="flex items-center gap-2">
							<Icon name="cluster" class="w-4 h-4 opacity-60 hidden sm:block" />
							<select
								aria-label="Quick switch cluster"
								class="select select-bordered select-xs sm:select-sm max-w-[200px]"
								value={clusterMatch ? String(clusterMatch.id) : ''}
								onchange={(e) => {
									const val = (e.currentTarget as HTMLSelectElement).value;
									if (val) go(`/private/clusters/${val}/summary`);
								}}
							>
								<option value="" disabled>Jump to cluster...</option>
								{#each clusters as c}
									<option value={String(c.id)}>{c.name}</option>
								{/each}
							</select>
						</div>
					{/if}
				</div>

				<div class="flex items-center gap-2">
					<button
						type="button"
						class="btn btn-sm gap-1.5 {copilot.open ? 'btn-primary' : 'btn-outline btn-primary'}"
						data-testid="copilot-toggle-btn"
						title="Toggle AI Security Copilot (Ctrl+Shift+I)"
						onclick={() => copilot.toggleOpen()}
					>
						<Icon name="sparkle" class="w-4 h-4" />
						<span class="hidden sm:inline">AI Copilot</span>
					</button>

					<button
						type="button"
						class="btn btn-ghost btn-sm btn-square"
						data-testid="theme-toggle"
						title={theme === 'light' ? 'Switch to dark mode' : 'Switch to light mode'}
						onclick={toggleTheme}
					>
						<Icon name={theme === 'light' ? 'moon' : 'sun'} class="w-4 h-4" />
					</button>

					<div class="dropdown dropdown-end">
						<div tabindex="0" role="button" class="btn btn-ghost btn-sm gap-2 px-2">
							<span class="w-7 h-7 rounded-full bg-primary/15 text-primary font-bold text-xs flex items-center justify-center">
								{userInitials}
							</span>
							<span class="hidden sm:inline text-xs font-medium max-w-[140px] truncate">
								{auth.user?.email}
							</span>
						</div>
						<ul class="dropdown-content menu bg-base-100 rounded-box z-30 w-52 p-2 shadow-lg border border-base-300 mt-2">
							<li class="menu-title text-[11px]">{auth.user?.authorities.join(', ')}</li>
							<li>
								<button type="button" onclick={() => go('/private/profile')}>
									<Icon name="user" class="w-4 h-4" /> Profile
								</button>
							</li>
							<li>
								<button type="button" onclick={() => go('/private/change-password')}>
									<Icon name="key" class="w-4 h-4" /> Change Password
								</button>
							</li>
							<li>
								<button type="button" onclick={() => go('/private/about')}>
									<Icon name="info" class="w-4 h-4" /> About
								</button>
							</li>
							<li class="border-t border-base-200 mt-1 pt-1">
								<button
									type="button"
									class="text-error"
									data-testid="logout-btn"
									onclick={async () => {
										await auth.logout();
										router.navigate('/public/login', true);
									}}
								>
									<Icon name="logout" class="w-4 h-4" /> Sign Out
								</button>
							</li>
						</ul>
					</div>
				</div>
			</header>

			<main class="flex-1 max-w-7xl w-full mx-auto p-5 lg:p-7">
				{#if clusterMatch}
					<ClusterWorkspacePage clusterId={clusterMatch.id} section={clusterMatch.section} />
				{:else if orgSection}
					<OrgAdminPage section={orgSection} />
				{:else if accountSection}
					<AccountPage section={accountSection} />
				{:else}
					<DashboardPage />
				{/if}
			</main>
		</div>

		<!-- Right-Docked In-Browser AI Security Copilot -->
		<CopilotDrawer />
	</div>
{/if}
