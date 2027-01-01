<script lang="ts">
	import { auth } from '../lib/stores/auth.svelte';
	import { router } from '../lib/router.svelte';
	import { toasts } from '../lib/stores/toast.svelte';

	let email = $state('');
	let password = $state('');
	let error = $state('');
	let submitting = $state(false);

	async function handleSubmit(e: SubmitEvent) {
		e.preventDefault();
		error = '';
		submitting = true;
		try {
			await auth.loginLocal(email, password);
			toasts.push('success', 'Signed in');
			router.navigate('/private/dashboard', true);
		} catch (err) {
			error = err instanceof Error ? err.message : 'Login failed';
		} finally {
			submitting = false;
		}
	}
</script>

<div class="min-h-screen flex items-center justify-center p-6" data-testid="login-page">
	<div class="card bg-base-100 shadow-xl w-full max-w-md border border-base-300">
		<div class="card-body">
			<h1 class="card-title text-2xl justify-center">m9sweeper</h1>
			<p class="text-center text-sm opacity-70 mb-4">Kubernetes Security Platform</p>

			{#if error}
				<div class="alert alert-error text-sm py-2 mb-3" data-testid="login-error">{error}</div>
			{/if}

			<form class="space-y-3" onsubmit={handleSubmit}>
				<div class="form-control">
					<label class="label py-1" for="login-email"><span class="label-text">Email</span></label>
					<input
						id="login-email"
						type="email"
						required
						class="input input-bordered w-full"
						data-testid="login-email"
						bind:value={email}
						placeholder="super.admin@m9sweeper.io"
					/>
				</div>
				<div class="form-control">
					<label class="label py-1" for="login-password"><span class="label-text">Password</span></label>
					<input
						id="login-password"
						type="password"
						required
						class="input input-bordered w-full"
						data-testid="login-password"
						bind:value={password}
					/>
				</div>
				<button
					type="submit"
					class="btn btn-primary w-full mt-2"
					data-testid="login-submit"
					disabled={submitting}
				>
					{submitting ? 'Signing in...' : 'Sign In'}
				</button>
			</form>
		</div>
	</div>
</div>
