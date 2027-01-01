<script lang="ts">
	import type { Snippet } from 'svelte';
	import { auth, type Authority } from '../stores/auth.svelte';

	interface Props {
		allowed: Authority[];
		children: Snippet;
	}

	let { allowed, children }: Props = $props();
</script>

{#if auth.hasAny(allowed)}
	{@render children()}
{/if}
