<script lang="ts">
	import { onMount } from 'svelte';
	import { api } from '../lib/api/client';
	import { auth } from '../lib/stores/auth.svelte';
	import { router } from '../lib/router.svelte';
	import { toasts } from '../lib/stores/toast.svelte';
	import Icon from '../lib/components/Icon.svelte';

	interface AuthProvider {
		id: number;
		authName: string;
		authType: string;
		providerType: string;
		isRedirectable: boolean;
	}

	let providers = $state<AuthProvider[]>([]);
	let selectedLdapId = $state<number | null>(null);
	let siteTitle = $state('m9sweeper');
	let email = $state('');
	let password = $state('');
	let showPassword = $state(false);
	let error = $state('');
	let submitting = $state(false);

	let oauthProviders = $derived(providers.filter((p) => p.isRedirectable));
	let ldapProviders = $derived(providers.filter((p) => p.authType.toUpperCase() === 'LDAP'));

	onMount(async () => {
		const params = new URLSearchParams(window.location.search);
		const reason = params.get('reason');
		if (reason) error = `Sign-in failed: ${reason.replace(/_/g, ' ')}`;
		try {
			const [titleRes, provRes] = await Promise.all([
				api.get<{ title: string }>('/api/settings/site/title'),
				api.get<AuthProvider[]>('/auth/available-providers')
			]);
			if (titleRes?.title) siteTitle = titleRes.title;
			providers = provRes ?? [];
		} catch {
			// defaults apply
		}
	});

	async function handleSubmit(e: SubmitEvent) {
		e.preventDefault();
		error = '';
		submitting = true;
		try {
			if (selectedLdapId !== null) {
				await api.post(`/auth/non-redirectable-login/ldap/${selectedLdapId}`, {
					username: email,
					password
				});
				await auth.bootstrap();
			} else {
				await auth.loginLocal(email, password);
			}
			toasts.push('success', 'Signed in');
			router.navigate('/private/dashboard', true);
		} catch (err) {
			error = err instanceof Error ? err.message : 'Login failed';
		} finally {
			submitting = false;
		}
	}
</script>

<div
	class="min-h-screen flex items-center justify-center p-6 bg-gradient-to-br from-base-200 via-base-100 to-base-200"
	data-testid="login-page"
>
	<div class="card bg-base-100 shadow-2xl w-full max-w-md border border-base-300/80">
		<div class="card-body p-8">
			<div class="flex flex-col items-center text-center mb-4">
				<div class="w-14 h-14 rounded-2xl bg-primary/10 text-primary flex items-center justify-center mb-3">
					<Icon name="shield" class="w-8 h-8" />
				</div>
				<h1 class="text-2xl font-extrabold tracking-tight">{siteTitle}</h1>
				<p class="text-xs opacity-65 mt-1">Kubernetes 1.34–1.38 Security Command Center</p>
			</div>

			{#if ldapProviders.length > 0}
				<div role="tablist" class="tabs tabs-boxed tabs-sm mb-3">
					<button
						type="button"
						role="tab"
						class="tab {selectedLdapId === null ? 'tab-active' : ''}"
						onclick={() => (selectedLdapId = null)}
					>
						Local
					</button>
					{#each ldapProviders as lp}
						<button
							type="button"
							role="tab"
							class="tab {selectedLdapId === lp.id ? 'tab-active' : ''}"
							onclick={() => (selectedLdapId = lp.id)}
						>
							{lp.authName}
						</button>
					{/each}
				</div>
			{/if}

			{#if error}
				<div class="alert alert-error text-xs py-2.5 mb-3" data-testid="login-error">{error}</div>
			{/if}

			<form class="space-y-3.5" onsubmit={handleSubmit}>
				<div class="form-control">
					<label class="label py-1" for="login-email">
						<span class="label-text text-xs font-semibold">
							{selectedLdapId !== null ? 'LDAP Username' : 'Email Address'}
						</span>
					</label>
					<input
						id="login-email"
						type={selectedLdapId !== null ? 'text' : 'email'}
						required
						class="input input-bordered w-full"
						data-testid="login-email"
						bind:value={email}
						placeholder={selectedLdapId !== null ? 'jdoe' : 'super.admin@m9sweeper.io'}
					/>
				</div>
				<div class="form-control">
					<div class="flex items-center justify-between py-1">
						<label class="label-text text-xs font-semibold" for="login-password">Password</label>
						{#if selectedLdapId === null}
							<button
								type="button"
								class="link link-primary text-xs"
								onclick={() => router.navigate('/public/reset-password')}
							>
								Forgot password?
							</button>
						{/if}
					</div>
					<div class="join w-full">
						<input
							id="login-password"
							type={showPassword ? 'text' : 'password'}
							required
							class="input input-bordered join-item w-full"
							data-testid="login-password"
							bind:value={password}
						/>
						<button
							type="button"
							class="btn btn-outline border-base-300 join-item text-xs"
							onclick={() => (showPassword = !showPassword)}
						>
							{showPassword ? 'Hide' : 'Show'}
						</button>
					</div>
				</div>
				<button
					type="submit"
					class="btn btn-primary w-full mt-2 font-semibold"
					data-testid="login-submit"
					disabled={submitting}
				>
					{#if submitting}<span class="loading loading-spinner loading-xs"></span>{/if}
					{submitting ? 'Signing in...' : 'Sign In'}
				</button>
			</form>

			{#if oauthProviders.length > 0}
				<div class="divider text-xs opacity-60 my-4">Or continue with SSO</div>
				<div class="space-y-2">
					{#each oauthProviders as op}
						<a
							href={`/auth/redirectable-login/oauth2/${op.id}`}
							class="btn btn-outline btn-sm w-full"
						>
							<Icon name="sso" class="w-4 h-4" />
							Sign in with {op.authName}
						</a>
					{/each}
				</div>
			{/if}

			<div class="mt-5 pt-4 border-t border-base-200 flex items-center justify-between text-xs opacity-60">
				<span>Zero-bloat Rust + Svelte 5</span>
				<a href="/docs/" class="link hover:opacity-100">Documentation</a>
			</div>
		</div>
	</div>
</div>
