<script lang="ts">
	export interface ChartDatum {
		label: string;
		value: number;
		color?: string;
	}

	interface Props {
		title: string;
		data: ChartDatum[];
		mode?: 'bar' | 'donut';
	}

	let { title, data, mode = 'bar' }: Props = $props();

	let maxVal = $derived(Math.max(1, ...data.map((d) => d.value)));
	let totalVal = $derived(data.reduce((sum, d) => sum + Math.max(0, d.value), 0));

	const PALETTE = ['#ef4444', '#f59e0b', '#3b82f6', '#64748b', '#10b981'];
	const CIRCUMFERENCE = 2 * Math.PI * 38;

	let bars = $derived(
		data.map((item, idx) => {
			const barW = Math.max(18, Math.floor(280 / Math.max(1, data.length)) - 10);
			const x = 20 + idx * (280 / Math.max(1, data.length));
			const h = Math.round((Math.max(0, item.value) / maxVal) * 95);
			const y = 110 - h;
			return {
				label: item.label,
				value: item.value,
				color: item.color ?? PALETTE[idx % PALETTE.length],
				barW,
				x,
				h,
				y
			};
		})
	);

	let donutPct = $derived(
		totalVal > 0 && data.length > 0 ? Math.min(1, Math.max(0, data[0].value / totalVal)) : 0
	);
</script>

<div class="card bg-base-100 shadow-sm border border-base-300">
	<div class="card-body p-4">
		<h3 class="text-sm font-semibold opacity-80 mb-2">{title}</h3>
		{#if data.length === 0}
			<p class="text-xs opacity-60 py-6 text-center">No data available</p>
		{:else if mode === 'bar'}
			<svg viewBox="0 0 320 140" class="w-full h-36" role="img" aria-label={title}>
				<title>{title}</title>
				{#each bars as bar}
					<rect
						x={bar.x}
						y={bar.y}
						width={bar.barW}
						height={bar.h}
						rx="4"
						fill={bar.color}
					/>
					<text x={bar.x + bar.barW / 2} y="128" text-anchor="middle" class="fill-current text-[10px]">
						{bar.label}
					</text>
					<text x={bar.x + bar.barW / 2} y={Math.max(12, bar.y - 4)} text-anchor="middle" class="fill-current text-[10px] font-semibold">
						{bar.value}
					</text>
				{/each}
			</svg>
		{:else}
			<div class="flex items-center gap-4">
				<svg viewBox="0 0 100 100" class="w-28 h-28 shrink-0" role="img" aria-label={title}>
					<title>{title}</title>
					<circle cx="50" cy="50" r="38" fill="none" stroke="currentColor" stroke-opacity="0.12" stroke-width="14" />
					{#if totalVal > 0}
						<circle
							cx="50"
							cy="50"
							r="38"
							fill="none"
							stroke={data[0].color ?? '#10b981'}
							stroke-width="14"
							stroke-dasharray={`${donutPct * CIRCUMFERENCE} ${CIRCUMFERENCE}`}
							transform="rotate(-90 50 50)"
						/>
						<text x="50" y="54" text-anchor="middle" class="fill-current text-[14px] font-bold">
							{Math.round(donutPct * 100)}%
						</text>
					{:else}
						<text x="50" y="54" text-anchor="middle" class="fill-current text-[12px]">N/A</text>
					{/if}
				</svg>
				<ul class="text-xs space-y-1">
					{#each data as item, idx}
						<li class="flex items-center gap-2">
							<span
								class="inline-block w-2.5 h-2.5 rounded-full"
								style="background:{item.color ?? PALETTE[idx % PALETTE.length]}"
							></span>
							<span>{item.label}: <strong>{item.value}</strong></span>
						</li>
					{/each}
				</ul>
			</div>
		{/if}
	</div>
</div>
