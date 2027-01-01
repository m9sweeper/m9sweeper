<script lang="ts">
	import { api } from '../lib/api/client';
	import { router } from '../lib/router.svelte';
	import { toast } from '../lib/stores/toast.svelte';

	interface Props {
		mode: 'reset-request' | 'reset-confirm' | 'activate';
		token?: string;
	}

	let { mode, token = '' }: Props = $props();
	let email = $state('');
	let password = $state('');
	let confirm = $state('');
	let busy = $state(false);
	let done = $state(false);

	async function submit(e: Event) {
		e.preventDefault();
		busy = true;
		try {
			if (mode === 'reset-request') {
				await api.post('/auth/account/reset-password', { email });
				done = true;
				toast.push('success', 'If an active local account exists, a reset link has been sent.');
			} else {
				if (password.length < 12) {
					toast.push('error', 'Password must be at least 12 characters.');
					return;
				}
				if (password !== confirm) {
					toast.push('error', 'Passwords do not match.');
					return;
				}
				const endpoint =
					mode === 'activate' ? '/auth/account/activate-user' : '/auth/account/reset-password/post';
				await api.post(endpoint, { token, password });
				toast.push('success', 'Password saved. You can now sign in.');
				router.navigate('/public/login', true);
			}
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Request failed');
		} finally {
			busy = false;
		}
	}
</script>

<div class="min-h-screen flex items-center justify-center bg-base-200 p-4">
	<div class="card bg-base-100 shadow-xl w-full max-w-md border border-base-300">
		<div class="card-body">
			<h1 class="text-xl font-bold">
				{#if mode === 'reset-request'}
					Reset Password
				{:else if mode === 'activate'}
					Activate Account
				{:else}
					Choose New Password
				{/if}
			</h1>

			{#if done}
				<div class="alert alert-success text-sm my-3">
					Check your email for password reset instructions.
				</div>
			{:else}
				<form class="space-y-3 mt-2" onsubmit={submit}>
					{#if mode === 'reset-request'}
						<label class="form-control">
							<span class="label-text text-xs">Email Address</span>
							<input type="email" class="input input-bordered" required bind:value={email} />
						</label>
					{:else}
						<label class="form-control">
							<span class="label-text text-xs">New Password (min 12 chars)</span>
							<input type="password" class="input input-bordered" required minlength="12" bind:value={password} />
						</label>
						<label class="form-control">
							<span class="label-text text-xs">Confirm Password</span>
							<input type="password" class="input input-bordered" required minlength="12" bind:value={confirm} />
						</label>
					{/if}
					<button type="submit" class="btn btn-primary w-full" disabled={busy}>
						{#if busy}<span class="loading loading-spinner loading-xs"></span>{/if}
						Continue
					</button>
				</form>
			{/if}

			<div class="mt-3 text-center">
				<button type="button" class="link text-xs" onclick={() => router.navigate('/public/login')}>
					Back to Sign In
				</button>
			</div>
		</div>
	</div>
</div>
