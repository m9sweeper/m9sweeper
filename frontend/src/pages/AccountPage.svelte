<script lang="ts">
	import { onMount } from 'svelte';
	import { api } from '../lib/api/client';
	import { auth } from '../lib/stores/auth.svelte';
	import { toast } from '../lib/stores/toast.svelte';

	interface Props {
		section: 'profile' | 'change-password' | 'about';
	}

	let { section }: Props = $props();
	let firstName = $state(auth.user?.firstName ?? '');
	let lastName = $state(auth.user?.lastName ?? '');
	let phone = $state('');
	let currentPassword = $state('');
	let newPassword = $state('');
	let confirmPassword = $state('');
	let info = $state<Record<string, string> | null>(null);

	onMount(async () => {
		if (section === 'about') {
			info = await api.get<Record<string, string>>('/api/info');
		}
	});

	async function saveProfile(e: Event) {
		e.preventDefault();
		try {
			await api.put('/api/users/profile/setting', { firstName, lastName, phone });
			toast.push('success', 'Profile updated');
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Update failed');
		}
	}

	async function updatePassword(e: Event) {
		e.preventDefault();
		if (newPassword.length < 12 || newPassword !== confirmPassword) {
			toast.push('error', 'New password must be at least 12 characters and match confirmation.');
			return;
		}
		try {
			await api.post('/auth/account/change-password', { currentPassword, newPassword });
			currentPassword = '';
			newPassword = '';
			confirmPassword = '';
			toast.push('success', 'Password changed');
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Password change failed');
		}
	}
</script>

<div class="max-w-xl space-y-4">
	{#if section === 'profile'}
		<h1 class="text-2xl font-bold">My Profile</h1>
		<form class="card bg-base-100 border border-base-300 p-5 space-y-3" onsubmit={saveProfile}>
			<label class="form-control">
				<span class="label-text text-xs">Email</span>
				<input type="email" class="input input-bordered" value={auth.user?.email ?? ''} disabled />
			</label>
			<div class="grid grid-cols-2 gap-3">
				<label class="form-control">
					<span class="label-text text-xs">First Name</span>
					<input class="input input-bordered" bind:value={firstName} required />
				</label>
				<label class="form-control">
					<span class="label-text text-xs">Last Name</span>
					<input class="input input-bordered" bind:value={lastName} required />
				</label>
			</div>
			<label class="form-control">
				<span class="label-text text-xs">Phone</span>
				<input class="input input-bordered" bind:value={phone} />
			</label>
			<button type="submit" class="btn btn-primary btn-sm">Save Profile</button>
		</form>
	{:else if section === 'change-password'}
		<h1 class="text-2xl font-bold">Change Password</h1>
		<form class="card bg-base-100 border border-base-300 p-5 space-y-3" onsubmit={updatePassword}>
			<label class="form-control">
				<span class="label-text text-xs">Current Password</span>
				<input type="password" class="input input-bordered" bind:value={currentPassword} required />
			</label>
			<label class="form-control">
				<span class="label-text text-xs">New Password (min 12 chars)</span>
				<input type="password" class="input input-bordered" bind:value={newPassword} minlength="12" required />
			</label>
			<label class="form-control">
				<span class="label-text text-xs">Confirm New Password</span>
				<input type="password" class="input input-bordered" bind:value={confirmPassword} minlength="12" required />
			</label>
			<button type="submit" class="btn btn-primary btn-sm">Update Password</button>
		</form>
	{:else}
		<h1 class="text-2xl font-bold">About m9sweeper</h1>
		<div class="card bg-base-100 border border-base-300 p-5 space-y-2 text-sm">
			<p><strong>Application:</strong> {info?.appname ?? 'm9sweeper'}</p>
			<p><strong>Version:</strong> {info?.version ?? '2.0.0-alpha.1'}</p>
			<p><strong>Git SHA:</strong> <code>{info?.gitSha ?? 'dev'}</code></p>
			<p><strong>License:</strong> Apache 2.0</p>
			<p><a href="/docs/" target="_blank" rel="noreferrer" class="link link-primary">Open Embedded Documentation</a></p>
		</div>
	{/if}
</div>
