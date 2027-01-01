<script lang="ts">
	import { toasts } from '../stores/toast.svelte';
</script>

<div class="toast toast-end toast-bottom z-50" data-testid="toast-host">
	{#each toasts.items as item (item.id)}
		<div class="alert alert-{item.kind} shadow-lg py-2 px-4 text-sm">
			<span>{item.message}</span>
			<button type="button" class="btn btn-xs btn-ghost" onclick={() => toasts.dismiss(item.id)}>
				✕
			</button>
		</div>
	{/each}
</div>
