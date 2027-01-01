<script lang="ts">
	interface Props {
		startDate: string;
		endDate: string;
		onchange?: (start: string, end: string) => void;
	}

	let { startDate = $bindable(), endDate = $bindable(), onchange }: Props = $props();

	function applyPreset(days: number) {
		const end = new Date();
		const start = new Date();
		start.setDate(end.getDate() - days);
		startDate = start.toISOString().slice(0, 10);
		endDate = end.toISOString().slice(0, 10);
		onchange?.(startDate, endDate);
	}
</script>

<div class="flex flex-wrap items-center gap-2">
	<input
		type="date"
		class="input input-bordered input-xs"
		bind:value={startDate}
		onchange={() => onchange?.(startDate, endDate)}
	/>
	<span class="text-xs opacity-60">to</span>
	<input
		type="date"
		class="input input-bordered input-xs"
		bind:value={endDate}
		onchange={() => onchange?.(startDate, endDate)}
	/>
	<div class="join">
		<button type="button" class="btn btn-xs join-item" onclick={() => applyPreset(7)}>7d</button>
		<button type="button" class="btn btn-xs join-item" onclick={() => applyPreset(30)}>30d</button>
		<button type="button" class="btn btn-xs join-item" onclick={() => applyPreset(90)}>90d</button>
	</div>
</div>
