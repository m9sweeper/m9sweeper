<script lang="ts">
	import type { Snippet } from 'svelte';

	interface Props {
		open: boolean;
		title: string;
		onclose: () => void;
		children: Snippet;
		actions?: Snippet;
	}

	let { open, title, onclose, children, actions }: Props = $props();
</script>

{#if open}
	<div class="modal modal-open" role="dialog" aria-modal="true" aria-label={title}>
		<div class="modal-box max-w-2xl">
			<div class="flex items-center justify-between mb-3">
				<h3 class="font-bold text-lg">{title}</h3>
				<button type="button" class="btn btn-sm btn-circle btn-ghost" onclick={onclose} aria-label="Close">
					✕
				</button>
			</div>
			<div>
				{@render children()}
			</div>
			{#if actions}
				<div class="modal-action">
					{@render actions()}
				</div>
			{/if}
		</div>
		<button type="button" class="modal-backdrop" onclick={onclose} aria-label="Close backdrop"></button>
	</div>
{/if}
