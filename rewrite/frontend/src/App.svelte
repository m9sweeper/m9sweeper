<script lang="ts">
	import { onMount } from 'svelte';
	import { auth } from './lib/stores/auth.svelte';
	import { router } from './lib/router.svelte';
	import ToastHost from './lib/components/ToastHost.svelte';
	import RoleGate from './lib/components/RoleGate.svelte';
	import LoginPage from './pages/LoginPage.svelte';
	import PublicAuthFlowPage from './pages/PublicAuthFlowPage.svelte';
	import DashboardPage from './pages/DashboardPage.svelte';
	import ClusterWorkspacePage from './pages/ClusterWorkspacePage.svelte';
	import OrgAdminPage, { type OrgSection } from './pages/OrgAdminPage.svelte';
	import AccountPage from './pages/AccountPage.svelte';

	let theme = $state<'light' | 'dark'>('light');

	function toggleTheme() {
		theme = theme === 'light' ? 'dark' : 'light';
		document.documentElement.setAttribute('data-theme', theme);
	}

	let clusterMatch = $derived.by(() => {
		const m = /^\/private\/clusters\/(\d+)\/([^/]+)/.exec(router.path);
		return m ? { id: Number(m[1]), section: m[2] } : null;
	});

	const ORG_SECTIONS: OrgSection[] = [
		'policies',
		'exceptions',
		'docker-registries',
		'falco',
		'users',
		'single-sign-on',
		'api-key',
		'audit-logs',
		'settings'
	];

	let orgSection = $derived.by((): OrgSection | null => {
		const m = /^\/private\/([^/]+)/.exec(router.path);
		if (m && ORG_SECTIONS.includes(m[1] as OrgSection)) {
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

	onMount(async () => {
		await auth.bootstrap();
		if (auth.isLoggedIn && (router.path === '/' || router.path.startsWith('/public/'))) {
			router.navigate('/private/dashboard', true);
		} else if (!auth.isLoggedIn && !router.path.startsWith('/public/')) {
			router.navigate('/public/login', true);
		}
	});
</script>

<ToastHost />

{#if !auth.initialized}
	<div class="min-h-screen flex items-center justify-center">
		<span class="loading loading-spinner loading-lg"></span>
	</div>
{:else if publicFlow}
	<PublicAuthFlowPage mode={publicFlow.mode} token={publicFlow.token} />
{:else if !auth.isLoggedIn || router.path.startsWith('/public/')}
	<LoginPage />
{:else}
	<div class="min-h-screen flex flex-col">
		<header class="navbar bg-base-100 border-b border-base-300 px-4">
			<div class="flex-1 gap-3">
				<button
					type="button"
					class="btn btn-ghost text-lg font-bold"
					onclick={() => router.navigate('/private/dashboard')}
				>
					m9sweeper
				</button>
				<nav class="hidden md:flex items-center gap-1">
					<button type="button" class="btn btn-ghost btn-sm" onclick={() => router.navigate('/private/dashboard')}>
						Dashboard
					</button>
					<button type="button" class="btn btn-ghost btn-sm" onclick={() => router.navigate('/private/policies')}>
						Policies
					</button>
					<button type="button" class="btn btn-ghost btn-sm" onclick={() => router.navigate('/private/exceptions')}>
						Exceptions
					</button>
					<button type="button" class="btn btn-ghost btn-sm" onclick={() => router.navigate('/private/docker-registries')}>
						Registries
					</button>
					<RoleGate allowed={['SUPER_ADMIN', 'ADMIN']}>
						<button type="button" class="btn btn-ghost btn-sm" onclick={() => router.navigate('/private/users')}>
							Users
						</button>
					</RoleGate>
					<RoleGate allowed={['SUPER_ADMIN']}>
						<button type="button" class="btn btn-ghost btn-sm" onclick={() => router.navigate('/private/audit-logs')}>
							Audit Logs
						</button>
					</RoleGate>
					<a href="/docs/" class="btn btn-ghost btn-sm" target="_blank" rel="noreferrer">Docs</a>
				</nav>
			</div>
			<div class="flex-none gap-2">
				<button type="button" class="btn btn-ghost btn-sm" onclick={() => router.navigate('/private/profile')}>
					Profile
				</button>
				<button type="button" class="btn btn-ghost btn-sm" onclick={() => router.navigate('/private/about')}>
					About
				</button>
				<button
					type="button"
					class="btn btn-ghost btn-sm"
					data-testid="theme-toggle"
					onclick={toggleTheme}
				>
					{theme === 'light' ? 'Dark' : 'Light'}
				</button>
				<button
					type="button"
					class="btn btn-outline btn-sm"
					data-testid="logout-btn"
					onclick={async () => {
						await auth.logout();
						router.navigate('/public/login', true);
					}}
				>
					Sign Out
				</button>
			</div>
		</header>

		<main class="flex-1 max-w-7xl w-full mx-auto p-6">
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
{/if}
